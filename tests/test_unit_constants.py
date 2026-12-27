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


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class UnitConstants(unittest.TestCase):
    def test_unit_variant_constants_and_unit_parameter(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
pub enum V { Null, S(String), A(Vec<V>) }
static NULL: V = V::Null;

pub fn static_null(n: u32) -> u32 {
    match &NULL { V::Null => n + 1, V::S(_) => 8, V::A(_) => 9 }
}

pub fn const_null(n: u32) -> u32 {
    const DEFAULT: V = V::Null;
    match &DEFAULT { V::Null => n + 2, V::S(_) => 8, V::A(_) => 9 }
}

pub fn unit_pattern((): ()) -> u32 { 3 }

pub fn unit_caller(n: u32) -> u32 {
    if n == 0 { unit_pattern(()) } else { n }
}

pub enum Payload { Empty, N(u32) }
static PAYLOAD: Payload = Payload::N(4);

pub fn payload_static(n: u32) -> u32 {
    match &PAYLOAD { Payload::Empty => n, Payload::N(x) => *x }
}

pub struct MaskField { shift: u32, len: u32, pair: (u32, u32) }
pub struct MaskFields { a: MaskField, b: MaskField }
static MASK_FIELDS: MaskFields = MaskFields {
    a: MaskField { shift: 10, len: 5, pair: (3, 4) },
    b: MaskField { shift: 0, len: 8, pair: (5, 6) },
};

pub fn nested_static(n: u32) -> u32 {
    if n % 2 == 0 {
        MASK_FIELDS.a.shift + MASK_FIELDS.b.len + n
    } else {
        let mask = &MASK_FIELDS;
        mask.a.pair.0 + mask.b.pair.1 + n
    }
}

pub enum Dropping { Empty, S(String) }
impl Drop for Dropping {
    fn drop(&mut self) { panic!("observable destructor"); }
}
static DROPPING: Dropping = Dropping::Empty;
pub fn dropping_static(n: u32) -> u32 {
    match &DROPPING { Dropping::Empty => n, Dropping::S(_) => 1 }
}

pub struct Interior { cell: std::cell::Cell<u32> }
unsafe impl Sync for Interior {}
static INTERIOR: Interior = Interior { cell: std::cell::Cell::new(3) };
pub fn interior_static() -> u32 {
    INTERIOR.cell.get()
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port, "--verify"], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_samples"], 160)
            items = {item["name"]: item for item in report["functions"]}
            for name in ["static_null", "const_null", "unit_caller", "payload_static", "nested_static"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIsNotNone(items["dropping_static"]["todo"])
            self.assertIsNotNone(items["interior_static"]["todo"])

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            (port / "unit_constants_test.blood").write_text("""namespace baport
test "unit constants literals" {
    assert static_null(0) == 1
    assert static_null(4) == 5
    assert const_null(0) == 2
    assert const_null(4) == 6
    assert unit_caller(0) == 3
    assert unit_caller(7) == 7
    assert payload_static(0) == 4
    assert payload_static(9) == 4
    assert nested_static(0) == 18
    assert nested_static(3) == 12
}
""")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "unit_constants_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)


if __name__ == "__main__":
    unittest.main()
