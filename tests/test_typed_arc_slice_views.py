import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
import re

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]
SKILL = ROOT / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


APP = r'''
use std::cell::Cell;
use std::sync::Arc;

pub struct Patterns {
    values: Arc<[String]>,
}
impl Patterns {
    pub fn new(values: Vec<String>) -> Patterns {
        Patterns { values: Arc::from(values) }
    }
}
pub fn patterns(p: &Patterns) -> &[String] {
    &p.values
}
pub fn effect_patterns(p: &Patterns, calls: &mut usize) -> usize {
    patterns({ *calls += 1; p }).len()
}
pub fn shared_clone(p: &Patterns) -> Arc<[String]> {
    p.values.clone()
}
pub fn strong_count(p: &Patterns) -> usize {
    Arc::strong_count(&p.values)
}
pub fn ptr_same(a: &Patterns, b: &Patterns) -> bool {
    Arc::ptr_eq(&a.values, &b.values)
}

pub struct CellPatterns {
    values: Arc<[Cell<bool>]>,
}
pub fn cell_patterns(p: &CellPatterns) -> &[Cell<bool>] {
    &p.values
}

pub struct DropElement(String);
impl Drop for DropElement {
    fn drop(&mut self) {}
}
pub struct DropPatterns {
    values: Arc<[DropElement]>,
}
pub fn drop_patterns(p: &DropPatterns) -> &[DropElement] {
    &p.values
}
'''

ORACLE = r'''
use arcviews::{effect_patterns, patterns, Patterns};

fn main() {
    let values = Patterns::new(vec!["alpha".into(), "beta".into(), "gamma".into()]);
    assert_eq!(patterns(&values), ["alpha", "beta", "gamma"]);
    assert_eq!(patterns(&values)[1], "beta");
    let empty = Patterns::new(Vec::new());
    assert_eq!(patterns(&empty).len(), 0);
    let mut calls = 0usize;
    assert_eq!(effect_patterns(&values, &mut calls), 3);
    assert_eq!(calls, 1);
    assert_eq!(effect_patterns(&empty, &mut calls), 0);
    assert_eq!(calls, 2);
    let shared = arcviews::shared_clone(&values);
    assert_eq!(&*shared, ["alpha", "beta", "gamma"]);
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedArcSliceViews(unittest.TestCase):
    def test_shared_arc_slice_views(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app = root / "app"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "arcviews"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (app / "src/lib.rs").write_text(APP)
            (app / "src/main.rs").write_text(ORACLE)
            subprocess.run(["cargo", "run", "--quiet"], cwd=app, check=True)

            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["patterns"]["todo"])
            self.assertIsNone(items["effect_patterns"]["todo"])
            self.assertIsNone(items["shared_clone"]["todo"])
            self.assertEqual(items["strong_count"]["todo"], "call to std::sync::Arc::<T, A>::strong_count")
            self.assertEqual(items["ptr_same"]["todo"], "call to std::sync::Arc::<T, A>::ptr_eq")
            self.assertEqual(items["cell_patterns"]["todo"], "unsupported item CellPatterns")
            self.assertEqual(items["drop_patterns"]["todo"], "unsupported item DropPatterns")
            blood = (port / "port.blood").read_text()
            self.assertIn("pub struct Patterns { values: Vec<str> }", blood)
            self.assertNotIn("pub struct CellPatterns", blood)
            self.assertNotIn("pub struct DropPatterns", blood)

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            (port / "behavior.blood").write_text('''namespace baport

test "shared arc slice data matches rust oracle" {
    let values = Patterns { values: ["alpha", "beta", "gamma"] }
    assert patterns(values).len() == 3u64
    assert patterns(values)[1] == "beta"
    assert patterns(Patterns { values: [] }).len() == 0u64
}

test "arc slice receiver literals and effects" {
    assert patterns(Patterns { values: ["alpha", "beta"] })[1] == "beta"
    let calls = 0u64
    assert effect_patterns(Patterns { values: ["alpha", "beta", "gamma"] }, mut calls) == 3u64
    assert calls == 1u64
    assert effect_patterns(Patterns { values: [] }, mut calls) == 0u64
    assert calls == 2u64
    let copied = shared_clone(Patterns { values: ["alpha", "beta"] })
    assert copied.len() == 2u64
    assert copied[1] == "beta"
}
''')
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            env["BLOOD_DB"] = str(root / "blood-db")
            if os.environ.get("BLOOD_CC"):
                env["BLOOD_CC"] = os.environ["BLOOD_CC"]
            tested = subprocess.run(
                ["blood", "test", "--engine", "native"],
                cwd=port,
                env=env,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertIn("executed=2 passed=2", tested.stdout)


if __name__ == "__main__":
    unittest.main()
