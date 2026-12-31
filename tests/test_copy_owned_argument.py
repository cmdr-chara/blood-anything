import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


LIB_RS = r"""
pub struct CopyCustom(pub u8);
impl Copy for CopyCustom {}
impl Clone for CopyCustom {
    fn clone(&self) -> Self {
        Self(self.0 + 100)
    }
}

fn pass<T: Copy>(x: T) -> T {
    x
}

pub fn round<T: Copy>(x: T) -> T {
    let mut acc = x;
    acc = pass(acc);
    acc
}

pub trait Payload: Copy { fn payload(self) -> u8; }
impl Payload for CopyCustom { fn payload(self) -> u8 { self.0 } }

pub fn zipped<T: Payload>(dst: &mut [T], src: &[T]) -> u8 {
    let mut total = 0;
    for (slot, value) in dst.iter_mut().zip(src) {
        *slot = pass(*slot);
        total += value.payload();
    }
    total
}

pub fn caller(x: CopyCustom) -> CopyCustom {
    round(x)
}
"""

ORACLE = r"""
fn main() {
    assert_eq!(copyarg::round(copyarg::CopyCustom(3)).0, 3);
    assert_eq!(copyarg::caller(copyarg::CopyCustom(3)).0, 3);
    let mut dst = [copyarg::CopyCustom(4), copyarg::CopyCustom(5)];
    let src = [copyarg::CopyCustom(6), copyarg::CopyCustom(7)];
    assert_eq!(copyarg::zipped(&mut dst, &src), 13);
    assert_eq!((dst[0].0, dst[1].0), (4, 5));
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class CopyOwnedArgument(unittest.TestCase):
    def test_reassigned_copy_argument_does_not_move_or_dispatch_custom_clone(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text("""[package]
name = "copyarg"
version = "0.1.0"
edition = "2021"
""")
            (crate / "src/lib.rs").write_text(LIB_RS)
            (crate / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=crate, capture_output=True, text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            subprocess.run([*CLI, crate / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["pass", "round", "caller", "zipped"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            blood = (port / "port.blood").read_text()
            self.assertIn("acc = pass<T>(move BaTrait_std_marker_Copy.copy_value(acc))", blood)

            (port / "copy_argument_test.blood").write_text('''namespace baport

impl BaTrait_std_marker_Copy for CopyCustom {
    fn copy_value(value: CopyCustom) -> CopyCustom { value }
}

test "copy owned argument" {
    assert round<CopyCustom>(CopyCustom { field0: 3u8 }).field0 == 3u8
    assert round__CopyCustom(CopyCustom { field0: 3u8 }).field0 == 3u8
    assert caller(CopyCustom { field0: 3u8 }).field0 == 3u8
    let dst = [CopyCustom { field0: 4u8 }, CopyCustom { field0: 5u8 }]
    let src = [CopyCustom { field0: 6u8 }, CopyCustom { field0: 7u8 }]
    assert zipped<CopyCustom>(mut dst, src) == 13u8
    assert dst[0].field0 == 4u8
    assert dst[1].field0 == 5u8
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "copy_argument_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output)
            self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
