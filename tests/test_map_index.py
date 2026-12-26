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
class MapIndex(unittest.TestCase):
    def test_lookup_present_and_missing_panic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""use std::collections::BTreeMap;
use std::ops::Index;
pub fn lookup(map: &BTreeMap<String, u64>, key: &str) -> u64 {
    *map.index(key)
}
pub fn lookup_or_zero(map: &BTreeMap<String, u64>, key: &str) -> u64 {
    if map.contains_key(key) { *map.index(key) } else { 0 }
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["lookup"]["todo"])
            self.assertIsNone(items["lookup_or_zero"]["todo"])
            (port / "direct_test.blood").write_text("""namespace baport

test "btree map index present" {
    let map: Vec<(str, u64)> = [("a", 7u64),("m", 9u64)]
    assert lookup(map, "a") == 7
    assert lookup_or_zero(map, "m") == 9
    assert lookup_or_zero(map, "z") == 0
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
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)

            (port / "panic_test.blood").write_text("""namespace baport

test "btree map index missing panics" {
    let map: Vec<(str, u64)> = [("a", 7u64)]
    let _ = lookup(map, "z")
}
""")
            panic = subprocess.run(
                ["blood", "--db", str(root / "panic-db"), "test", "--engine", "native", "panic_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertNotEqual(panic.returncode, 0, panic.stdout + panic.stderr)
            self.assertIn("failed=1", panic.stdout + panic.stderr)
            self.assertIn("assertion_failed", panic.stdout + panic.stderr)

            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + r"""
fn main() {
    let map = BTreeMap::from([("a".to_string(), 7u64), ("m".to_string(), 9u64)]);
    println!("{} {}", lookup(&map, "a"), lookup_or_zero(&map, "z"));
    let missing = std::panic::catch_unwind(|| lookup(&map, "z"));
    println!("missing panic={}", missing.is_err());
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            output = subprocess.check_output([binary], text=True, stderr=subprocess.DEVNULL)
            self.assertEqual(output, "7 0\nmissing panic=true\n")

    @unittest.skipUnless(SERDE_JSON.exists(), "requires the pinned serde_json clone")
    def test_real_serde_json_map_index(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", SERDE_JSON, port, "--rustc"],
                check=True,
                stdout=subprocess.DEVNULL,
            )
            report = json.loads((port / "translation.json").read_text())
            name = "map__Map_alloc__string__String__value__Value__index"
            item = {item["name"]: item for item in report["functions"]}[name]
            self.assertIsNone(item["todo"])
            (port / "index_test.blood").write_text("""namespace baport

test "serde json map index" {
    let map = Map<str, Value> { map: [("a", Value.String { field0: "text" }), ("z", Value.Null)] }
    assert match map__Map_alloc__string__String__value__Value__index(map, "a") {
        .String { field0: text } => text == "text",
        _ => false,
    }
    assert match map__Map_alloc__string__String__value__Value__index(map, "z") {
        .Null => true,
        _ => false,
    }
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "json-db"), "test", "--engine", "native", "index_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)
