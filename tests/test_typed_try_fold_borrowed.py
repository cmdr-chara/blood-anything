import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, TOOLCHAIN, installed

SERDE_JSON = Path(os.environ.get(
    "BLOOD_ANYTHING_SERDE_JSON", Path(__file__).resolve().parents[2] / "clones" / "json"
))


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedTryFoldBorrowed(unittest.TestCase):
    def test_borrowed_accumulator_snapshots_and_stops(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "borrowed.rs"
            source.write_text("""
#[derive(PartialEq)]
pub struct Cell(pub u64);
pub fn scan<'a>(values: &'a [Cell; 4], steps: &[usize], stop: &Cell) -> Option<&'a Cell> {
    steps.iter().try_fold(&values[0], |target, next| {
        if target == stop { None } else { values.get(*next) }
    })
}
pub fn generic_scan<'a, T: PartialEq>(values: &'a [T; 4], steps: &[usize], stop: &T) -> Option<&'a T> {
    steps.iter().try_fold(&values[0], |target, next| {
        if target == stop { None } else { values.get(*next) }
    })
}
pub fn scan_call() -> u64 {
    generic_scan(&[1u64, 7, 3, 4], &[2, 0], &7).copied().unwrap_or(99)
}
pub fn direct() -> u64 {
    let values = [Cell(1), Cell(7), Cell(3), Cell(4)];
    scan(&values, &[2, 1, 3], &Cell(7)).map(|cell| cell.0).unwrap_or(99)
}
""")
            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + """
fn main() {
    let values = [Cell(1), Cell(7), Cell(3), Cell(4)];
    assert_eq!(scan(&values, &[2, 0], &Cell(7)).map(|cell| cell.0), Some(1));
    assert_eq!(scan(&values, &[1, 3], &Cell(7)).map(|cell| cell.0), None);
    assert_eq!(scan(&values, &[2, 3], &Cell(99)).map(|cell| cell.0), Some(4));
    assert_eq!(generic_scan(&[1u64, 7, 3, 4], &[2, 0], &7).copied(), Some(1));
    assert_eq!(scan_call(), 1);
    assert_eq!(direct(), 99);
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition", "2024", oracle, "-o", binary], check=True)
            subprocess.run([binary], check=True)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(todos["scan"])
            self.assertIsNone(todos["generic_scan"])
            self.assertIsNone(todos["direct"])
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "checkdb"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            (port / "borrowed_test.blood").write_text("""namespace baport
test "borrowed try_fold accumulator stops at first failure" {
    let values: [Cell; 4] = [Cell { field0: 1 }, Cell { field0: 7 }, Cell { field0: 3 }, Cell { field0: 4 }]
    let hit = scan(values, [2u64, 0u64], Cell { field0: 7 })
    assert match hit { .Some(cell) => cell.field0 == 1, .None => false }
    assert match scan(values, [1u64, 3u64], Cell { field0: 7 }) { .Some(_) => false, .None => true }
    let miss = scan(values, [2u64, 3u64], Cell { field0: 99 })
    assert match miss { .Some(cell) => cell.field0 == 4, .None => false }
    let generic = generic_scan<u64>([1u64, 7u64, 3u64, 4u64], [2u64, 0u64], 7u64)
    assert match generic { .Some(value) => value == 1, .None => false }
    let specialized = generic_scan__u64([1u64, 7u64, 3u64, 4u64], [2u64, 0u64], 7u64)
    assert match specialized { .Some(value) => value == 1, .None => false }
    assert scan_call() == 1u64
    assert direct() == 99
}
""")
            subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "nativedb"],
                cwd=port, check=True, env=env,
            )

    @unittest.skipUnless((SERDE_JSON / "Cargo.toml").is_file(), "requires the pinned serde_json checkout")
    def test_serde_value_pointer(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            serde_json = SERDE_JSON
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(f"""[package]
name = "pointer-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
serde_json = {{ path = "{serde_json.as_posix()}" }}
""")
            (oracle / "src/main.rs").write_text(r"""use serde_json::json;
fn main() {
    let data = json!({"/": "slash", "~": "tilde", "x": {"y": ["a", "zz"]}});
    assert_eq!(data.pointer("/x/y/1").and_then(|v| v.as_str()), Some("zz"));
    assert_eq!(data.pointer("/x/y/01"), None);
    assert_eq!(data.pointer("x/y"), None);
    assert_eq!(data.pointer("/~1").and_then(|v| v.as_str()), Some("slash"));
    assert_eq!(data.pointer("/~0").and_then(|v| v.as_str()), Some("tilde"));
    assert_eq!(data.pointer("").and_then(|v| v.pointer("/x/y/1")).and_then(|v| v.as_str()), Some("zz"));
}
""")
            subprocess.run(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet", "--offline", "--manifest-path", oracle / "Cargo.toml"],
                check=True,
            )
            port = root / "port"
            subprocess.run([*CLI, serde_json / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(todos["value__Value_pointer"])
            (port / "pointer_test.blood").write_text("""namespace baport
test "serde JSON pointer navigation" {
    let leaf = Value.String { field0: "zz" }
    let array = Value.Array { field0: [Value.String { field0: "a" }, leaf] }
    let innerpairs: std.Vec<(str, Value)> = [("y", array)]
    let inner = Value.Object { field0: Map { map: innerpairs } }
    let rootpairs: std.Vec<(str, Value)> = [("/", Value.String { field0: "slash" }), ("x", inner), ("~", Value.String { field0: "tilde" })]
    let root = Value.Object { field0: Map { map: rootpairs } }
    let hit = value__Value_pointer(root, "/x/y/1")
    assert match hit { .Some(v) => value__Value_as_str(v).unwrap_or("missing") == "zz", .None => false }
    assert match value__Value_pointer(root, "/x/y/01") { .Some(_) => false, .None => true }
    assert match value__Value_pointer(root, "x/y") { .Some(_) => false, .None => true }
    let escaped = value__Value_pointer(root, "/~1")
    assert match escaped { .Some(v) => value__Value_as_str(v).unwrap_or("missing") == "slash", .None => false }
    let tilde = value__Value_pointer(root, "/~0")
    assert match tilde { .Some(v) => value__Value_as_str(v).unwrap_or("missing") == "tilde", .None => false }
    let whole = value__Value_pointer(root, "")
    assert match whole { .Some(v) => match value__Value_pointer(v, "/x/y/1") { .Some(_) => true, .None => false }, .None => false }
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "nativedb"],
                cwd=port, check=True, env=env,
            )
