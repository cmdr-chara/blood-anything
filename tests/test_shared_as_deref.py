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


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


SOURCE = r'''
use std::rc::Rc;
use std::sync::Arc;

pub struct Font {
    pub name: String,
    pub widths: Vec<u32>,
}

pub struct Manager {
    current: Option<Rc<Font>>,
    backup: Option<Arc<Font>>,
    missing: Option<Rc<Font>>,
}

pub fn make_manager() -> Manager {
    Manager {
        current: Some(Rc::new(Font { name: "main".into(), widths: vec![3, 5] })),
        backup: Some(Arc::new(Font { name: "backup".into(), widths: vec![7] })),
        missing: None,
    }
}

impl Manager {
    pub fn font(&self) -> Option<&Font> {
        self.current.as_deref()
    }

    pub fn backup_font(&self) -> Option<&Font> {
        self.backup.as_deref()
    }

    pub fn missing_font(&self) -> Option<&Font> {
        self.missing.as_deref()
    }

    pub fn fallback_font(&self, backup: bool) -> Option<&Font> {
        if backup {
            self.backup.as_deref().or(self.font())
        } else {
            self.missing.as_deref().or(self.font())
        }
    }
}

pub fn font_caller(manager: &Manager) -> Option<&Font> {
    manager.font()
}
'''

ORACLE = SOURCE + r'''
fn main() {
    let manager = make_manager();
    let font = manager.font().unwrap();
    assert_eq!(font.name, "main");
    assert_eq!(font.widths, vec![3, 5]);
    let backup = manager.backup_font().unwrap();
    assert_eq!(backup.name, "backup");
    assert_eq!(backup.widths, vec![7]);
    assert!(manager.missing_font().is_none());
    assert_eq!(manager.fallback_font(true).unwrap().name, "backup");
    assert_eq!(manager.fallback_font(false).unwrap().name, "main");
    assert_eq!(font_caller(&manager).unwrap().name, "main");
}
'''

NEGATIVE = r'''
use std::cell::Cell;
use std::rc::Rc;

pub struct CellFont {
    pub cell: Cell<u32>,
}

pub fn cell_input(input: &Option<Rc<CellFont>>) -> Option<&CellFont> {
    input.as_deref()
}

pub struct ManualClone {
    pub value: u32,
}

impl Clone for ManualClone {
    fn clone(&self) -> Self {
        ManualClone { value: self.value + 1 }
    }
}

pub fn manual_input(input: &Option<Rc<ManualClone>>) -> Option<&ManualClone> {
    input.as_deref()
}

pub struct DropFont {
    pub value: u32,
}
impl Drop for DropFont {
    fn drop(&mut self) {}
}

pub fn drop_input(input: &Option<Rc<DropFont>>) -> Option<&DropFont> {
    input.as_deref()
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class SharedAsDeref(unittest.TestCase):
    def test_rc_arc_deref_of_inert_records(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", root / "oracle-bin"],
                check=True,
            )
            subprocess.run([root / "oracle-bin"], check=True)

            input_rs = root / "input.rs"
            input_rs.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, input_rs, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "make_manager",
                "Manager_font",
                "Manager_backup_font",
                "Manager_missing_font",
                "Manager_fallback_font",
                "font_caller",
            ]:
                self.assertIsNone(items[name]["todo"], name)

            (port / "shared_as_deref_test.blood").write_text('''namespace baport
test "as deref shared records" {
    let manager = make_manager()
    let font = match Manager_font(manager) { .Some(f) => f, .None => { assert false } }
    assert font.name == "main"
    assert font.widths == [3u32, 5u32]
    let backup = match Manager_backup_font(manager) { .Some(f) => f, .None => { assert false } }
    assert backup.name == "backup"
    assert backup.widths == [7u32]
    assert match Manager_missing_font(manager) { .Some(_) => false, .None => true }
    let fallback_backup = match Manager_fallback_font(manager, true) { .Some(f) => f, .None => { assert false } }
    assert fallback_backup.name == "backup"
    let fallback_main = match Manager_fallback_font(manager, false) { .Some(f) => f, .None => { assert false } }
    assert fallback_main.name == "main"
    let called = match font_caller(manager) { .Some(f) => f, .None => { assert false } }
    assert called.name == "main"
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "shared_as_deref_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)

            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    def test_observable_payloads_stay_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            input_rs = root / "negative.rs"
            input_rs.write_text(NEGATIVE)
            port = root / "negative-port"
            subprocess.run([*CLI, input_rs, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["cell_input", "manual_input", "drop_input"]:
                self.assertIsNotNone(items[name]["todo"], name)


if __name__ == "__main__":
    unittest.main()
