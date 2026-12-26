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
class MapCloneFrom(unittest.TestCase):
    def test_clone_from_replaces_and_preserves_source(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""use std::collections::BTreeMap;
pub fn replace(left: &mut BTreeMap<String, u64>, right: &BTreeMap<String, u64>) -> u64 {
    left.clone_from(right);
    left.len() as u64
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub struct Effectful;
impl Clone for Effectful {
    fn clone(&self) -> Self {
        std::hint::black_box(());
        Effectful
    }
}
pub fn replace_effectful(left: &mut BTreeMap<String, Effectful>, right: &BTreeMap<String, Effectful>) {
    left.clone_from(right);
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["replace"]["todo"])
            self.assertEqual(items["replace_effectful"]["todo"], "map clone_from requires inert cloneable data")
            (port / "direct_test.blood").write_text("""namespace baport

test "clone from replaces target and preserves source" {
    let left: Vec<(str, u64)> = [("old", 1u64)]
    let right: Vec<(str, u64)> = [("a", 7u64),("z", 9u64)]
    assert replace(mut left, right) == 2
    assert left.len() == 2
    assert right.len() == 2
    assert left[0] == ("a", 7u64)
    assert left[1] == ("z", 9u64)
    assert right[0] == ("a", 7u64)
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

            oracle = root / "oracle.rs"
            oracle.write_text(r"""use std::collections::BTreeMap;
fn main() {
    let mut left = BTreeMap::from([("old".to_string(), 1u64)]);
    let right = BTreeMap::from([("a".to_string(), 7u64), ("z".to_string(), 9u64)]);
    left.clone_from(&right);
    println!("{} {} {:?}", left.len(), right.len(), left);
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            self.assertEqual(subprocess.check_output([binary], text=True), '2 2 {"a": 7, "z": 9}\n')

    @unittest.skipUnless(SERDE_JSON.exists(), "requires the pinned serde_json clone")
    def test_real_serde_json_clone_from(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", SERDE_JSON, port, "--rustc"],
                check=True,
                stdout=subprocess.DEVNULL,
            )
            report = json.loads((port / "translation.json").read_text())
            name = "map__Map_alloc__string__String__value__Value__clone_from"
            item = {item["name"]: item for item in report["functions"]}[name]
            self.assertIsNone(item["todo"])
            (port / "clone_test.blood").write_text("""namespace baport

test "serde json map clone from" {
    let left = Map<str, Value> { map: [("old", Value.Null)] }
    let right = Map<str, Value> { map: [("a", Value.String { field0: "text" })] }
    map__Map_alloc__string__String__value__Value__clone_from(mut left, right)
    assert left.map.len() == 1
    assert right.map.len() == 1
    assert left.map[0].0 == "a"
    assert match (left.map[0].1).clone() { .String { field0: text } => text == "text", _ => false }
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "json-db"), "test", "--engine", "native", "clone_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)
