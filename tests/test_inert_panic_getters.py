"""Panic-format inputs may use MIR-proven pure field getters only."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

LIB = r'''
pub struct Meter { pub width: u32 }
impl Meter {
    pub fn width(&self) -> u32 { self.width }
    pub fn width_plus(&self) -> u32 { self.width + 1 }
}
pub fn literal_slice(xs: &[u32]) {
    assert!(!xs.is_empty(), "empty");
}
pub fn getter_message(meter: &Meter, x: u32) {
    assert!(x < meter.width(), "{} >= {}", x, meter.width());
}
pub fn computed_message_negative(meter: &Meter, x: u32) {
    assert!(x < meter.width_plus(), "{} >= {}", x, meter.width_plus());
}
'''

ORACLE = r'''
fn main() {
    println!("namespace baport");
    println!("test \u{22}inert panic getters\u{22} {{");
    println!("    let xs: Vec<u32> = [1u32]");
    println!("    literal_slice(xs[..])");
    println!("    let meter: Meter = Meter {{ width: 4u32 }}");
    println!("    getter_message(meter, 2u32)");
    println!("}}");
}
'''

MANIFEST = '''[package]
name = "inert-panic-getters"
version = "0.1.0"
edition = "2021"
[workspace]
'''


@unittest.skipUnless(shutil.which("rustc") and shutil.which("blood"), "requires rustc and Blood")
class InertPanicGetters(unittest.TestCase):
    def test_getters_and_literal_messages(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(MANIFEST)
            (root / "src/lib.rs").write_text(LIB)
            port = root / "port"
            translated = subprocess.run([*CLI, root / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["literal_slice", "getter_message"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertIn("panic_fmt", items["computed_message_negative"]["todo"])

            (root / "oracle.rs").write_text(LIB + ORACLE)
            subprocess.run(["rustc", "--edition=2021", "oracle.rs"], cwd=root, check=True)
            oracle = subprocess.run([root / "oracle"], cwd=root, check=True, capture_output=True, text=True)
            (port / "panic_test.blood").write_text(oracle.stdout)
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "panic_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-1800:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
