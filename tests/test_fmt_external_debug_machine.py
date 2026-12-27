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

DEP = r'''
pub struct Banner;

impl core::fmt::Debug for Banner {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut effect = 0u8;
        write!(f, "<")?;
        write!(f, "{}", { effect += 1; effect })?;
        let mut index = 0u8;
        while index < 2 {
            write!(f, "{}", index)?;
            index += 1;
        }
        write!(f, "{}", { effect += 1; effect })?;
        write!(f, ":")?;
        write!(f, "{:02x}", 10u8)?;
        write!(f, ">")
    }
}

pub struct Pair<T>(pub T);

impl<T: core::fmt::Display> core::fmt::Debug for Pair<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "[")?;
        write!(f, "{}", self.0)?;
        write!(f, "|")?;
        write!(f, "{}", self.0)?;
        write!(f, "]")
    }
}

pub struct SliceBacked<'a>(pub &'a [u8]);

impl<'a> core::fmt::Debug for SliceBacked<'a> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}", self.0.len())
    }
}

pub struct CellSlice<'a>(pub &'a [core::cell::Cell<u8>]);

impl<'a> core::fmt::Debug for CellSlice<'a> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}", self.0.len())
    }
}

pub struct SpacePadded;

impl core::fmt::Debug for SpacePadded {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{:3x}", 10u8)
    }
}

pub struct DynamicWidth;

impl core::fmt::Debug for DynamicWidth {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{:width$}", 7u8, width = 3)
    }
}
'''

APP = r'''
use depdbg::{Banner, CellSlice, DynamicWidth, Pair, SliceBacked, SpacePadded};

pub fn banner() -> String { format!("{:?}", Banner) }
pub fn pair<T: core::fmt::Display>(x: T) -> String { format!("{:?}", Pair(x)) }
pub fn pair_u32(x: u32) -> String { pair(x) }
pub fn slice_backed(x: &[u8]) -> String { format!("{:?}", SliceBacked(x)) }
pub fn cell_slice(x: &[core::cell::Cell<u8>]) -> String { format!("{:?}", CellSlice(x)) }
pub fn space_padded() -> String { format!("{:?}", SpacePadded) }
pub fn dynamic_width() -> String { format!("{:?}", DynamicWidth) }
'''

MAIN = r'''
use app::{banner, pair_u32, slice_backed};
fn main() {
    println!("{}", banner());
    println!("{}", pair_u32(42));
    println!("{}", pair_u32(7));
    println!("{}", slice_backed(b"A\xff\n"));
}
'''


def blood_string(text: str) -> str:
    return '"' + text.replace("\\", "\\\\").replace('"', '\\"') + '"'


def installed():
    return shutil.which("rustc") and shutil.which("blood") and shutil.which("cargo")


@unittest.skipUnless(installed(), "requires rustc, cargo and Blood")
class FormatExternalDebugMachine(unittest.TestCase):
    def test_external_debug_state_machine_matches_rust(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dep = root / "dep"
            app = root / "app"
            (dep / "src").mkdir(parents=True)
            (app / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text('[package]\nname="depdbg"\nversion="0.1.0"\nedition="2021"\n')
            (dep / "src/lib.rs").write_text(DEP)
            (app / "Cargo.toml").write_text('[package]\nname="app"\nversion="0.1.0"\nedition="2021"\n[dependencies]\ndepdbg={path="../dep"}\n')
            (app / "src/lib.rs").write_text(APP)
            (app / "src/main.rs").write_text(MAIN)
            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {f["rust"]: f for f in report["functions"]}
            self.assertIsNone(items["banner"]["todo"])
            self.assertIsNone(items["pair_u32"]["todo"])
            self.assertIsNotNone(items["pair"]["todo"])
            self.assertIsNone(items["slice_backed"]["todo"])
            self.assertIsNotNone(items["cell_slice"]["todo"])
            self.assertIsNotNone(items["space_padded"]["todo"])
            self.assertIsNotNone(items["dynamic_width"]["todo"])

            subprocess.run(
                ["cargo", "build", "--quiet", "--manifest-path", app / "Cargo.toml"],
                check=True,
            )
            oracle = subprocess.check_output([app / "target/debug/app"], text=True).splitlines()
            self.assertEqual(len(oracle), 4)

            (port / "behavior.blood").write_text("\n".join([
                "namespace baport",
                "",
                'test "external debug machine" {',
                f"    assert banner() == {blood_string(oracle[0])}",
                f"    assert pair__u32(42u32) == {blood_string(oracle[1])}",
                f"    assert pair_u32(42u32) == {blood_string(oracle[1])}",
                f"    assert pair__u32(7u32) == {blood_string(oracle[2])}",
                f"    assert pair_u32(7u32) == {blood_string(oracle[2])}",
                f"    assert slice_backed([65u8, 255u8, 10u8]) == {blood_string(oracle[3])}",
                "}",
                "",
            ]))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            self.assertTrue(json.loads(checked.stdout)["ok"])
            tested = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(tested.returncode, 0, tested.stdout + tested.stderr)
            self.assertIn("executed=1 passed=1", tested.stdout)


if __name__ == "__main__":
    unittest.main()
