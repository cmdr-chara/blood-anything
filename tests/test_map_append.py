import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
SERDE_JSON_ROOT = Path(os.environ.get("BLOOD_ANYTHING_SERDE_JSON", "/tmp/baclones/json"))
SERDE_JSON = SERDE_JSON_ROOT / "Cargo.toml"


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class MapAppend(unittest.TestCase):
    def test_sorted_merge_and_duplicates(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""use std::collections::BTreeMap;
pub fn append(left: &mut BTreeMap<String, u64>, right: &mut BTreeMap<String, u64>) -> u64 {
    left.append(right);
    left.len() as u64 + right.len() as u64
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            item = {item["name"]: item for item in report["functions"]}["append"]
            self.assertIsNone(item["todo"])
            (port / "direct_test.blood").write_text("""namespace baport

test "append merge duplicate" {
    let left: Vec<(str, u64)> = [("a", 1u64), ("c", 3u64), ("e", 5u64)]
    let right: Vec<(str, u64)> = [("b", 2u64), ("c", 30u64), ("d", 4u64)]
    assert append(mut left, mut right) == 5
    assert left.len() == 5
    assert right.len() == 0
    assert left[0] == ("a", 1u64)
    assert left[1] == ("b", 2u64)
    assert left[2] == ("c", 30u64)
    assert left[3] == ("d", 4u64)
    assert left[4] == ("e", 5u64)
}

test "append empty sides" {
    let empty: Vec<(str, u64)> = []
    let one: Vec<(str, u64)> = [("x", 9u64)]
    assert append(mut empty, mut one) == 1
    assert empty[0] == ("x", 9u64)
    assert one.len() == 0
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "direct_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=2", runtime.stdout + runtime.stderr)
            self.assertIn("passed=2", runtime.stdout + runtime.stderr)

            oracle = root / "oracle.rs"
            oracle.write_text(r"""use std::collections::BTreeMap;
fn main() {
    let mut left = BTreeMap::from([("a".to_string(), 1u64), ("c".to_string(), 3u64), ("e".to_string(), 5u64)]);
    let mut right = BTreeMap::from([("b".to_string(), 2u64), ("c".to_string(), 30u64), ("d".to_string(), 4u64)]);
    left.append(&mut right);
    println!("{} {} {:?}", left.len(), right.len(), left);
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            output = subprocess.check_output([binary], text=True)
            self.assertEqual(
                output,
                '5 0 {"a": 1, "b": 2, "c": 30, "d": 4, "e": 5}\n',
            )

    @unittest.skipUnless(SERDE_JSON.exists(), "requires the pinned serde_json clone")
    def test_real_serde_json_map_append(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", SERDE_JSON, port, "--rustc"],
                check=True,
                stdout=subprocess.DEVNULL,
            )
            report = json.loads((port / "translation.json").read_text())
            name = "map__Map_alloc__string__String__value__Value__append"
            item = {item["name"]: item for item in report["functions"]}[name]
            self.assertIsNone(item["todo"])
            (port / "append_test.blood").write_text("""namespace baport

test "serde json map append" {
    let left = Map<str, Value> { map: [("a", Value.String { field0: "old" }), ("c", Value.Null)] }
    let right = Map<str, Value> { map: [("b", Value.Bool { field0: true }), ("c", Value.String { field0: "new" })] }
    map__Map_alloc__string__String__value__Value__append(mut left, mut right)
    assert left.map.len() == 3
    assert right.map.len() == 0
    assert left.map[0].0 == "a"
    assert left.map[1].0 == "b"
    assert left.map[2].0 == "c"
    assert match (left.map[2].1).clone() { .String { field0: text } => text == "new", _ => false }
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "json-db"), "test", "--engine", "native", "append_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)

            oracle_dir = root / "oracle"
            (oracle_dir / "src").mkdir(parents=True)
            (oracle_dir / "Cargo.toml").write_text(
                '[package]\nname = "oracle"\nversion = "0.0.0"\nedition = "2024"\n\n'
                '[dependencies]\nserde_json = { path = "' + str(SERDE_JSON_ROOT) + '" }\n'
            )
            (oracle_dir / "src/main.rs").write_text(r"""fn main() {
    let mut left = serde_json::Map::new();
    left.insert("a".into(), serde_json::Value::String("old".into()));
    left.insert("c".into(), serde_json::Value::Null);
    let mut right = serde_json::Map::new();
    right.insert("b".into(), serde_json::Value::Bool(true));
    right.insert("c".into(), serde_json::Value::String("new".into()));
    left.append(&mut right);
    println!("{} {} {:?}", left.len(), right.len(), left);
}
""")
            oracle_run = subprocess.run(["cargo", "run", "--quiet", "--offline", "--manifest-path", oracle_dir / "Cargo.toml"], check=True, capture_output=True, text=True)
            self.assertEqual(oracle_run.stdout, '3 0 {"a": String("old"), "b": Bool(true), "c": String("new")}\n')
