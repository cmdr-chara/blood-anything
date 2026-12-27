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
use std::cell::Cell;
use std::marker::PhantomData;

pub struct Id<T> {
    raw: u32,
    _marker: PhantomData<fn() -> T>,
}

impl<T> Id<T> {
    pub fn new(raw: u32) -> Self {
        Id { raw, _marker: PhantomData }
    }

    pub fn raw(self) -> u32 {
        self.raw
    }
}

impl<T> Clone for Id<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Id<T> {}

pub struct NoCopy(pub u64);

pub fn repeat_generic<T>() -> [[Option<Id<T>>; 2]; 2] {
    let id = Id::<T>::new(7);
    [[Some(id); 2]; 2]
}

pub fn repeat_u64() -> [[Option<Id<u64>>; 2]; 2] {
    repeat_generic::<u64>()
}

pub fn empty_grid<T>() -> [[Option<Id<T>>; 2]; 2] {
    [[None; 2]; 2]
}

pub fn replace_first<T>() -> u32 {
    let mut grid = repeat_generic::<T>();
    grid[0][0] = Some(Id::<T>::new(9));
    let first = grid[0][0].unwrap().raw();
    let kept = grid[0][1].unwrap().raw();
    first * 10 + kept
}

pub struct BorrowedId<'a, T> {
    raw: &'a Cell<u32>,
    _marker: PhantomData<fn() -> T>,
}

impl<'a, T> Clone for BorrowedId<'a, T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<'a, T> Copy for BorrowedId<'a, T> {}

pub fn repeat_borrowed<'a>(raw: &'a Cell<u32>) -> [[Option<BorrowedId<'a, u64>>; 2]; 2] {
    let id = BorrowedId::<u64> { raw, _marker: PhantomData };
    [[Some(id); 2]; 2]
}
'''

ORACLE = SOURCE + r'''
fn main() {
    let direct = repeat_generic::<u64>();
    for row in direct {
        for cell in row {
            assert_eq!(cell.unwrap().raw(), 7);
        }
    }
    let dropped = repeat_generic::<NoCopy>();
    assert_eq!(dropped[1][1].unwrap().raw(), 7);
    let empty = empty_grid::<NoCopy>();
    assert!(empty.iter().flatten().all(|cell| cell.is_none()));
    assert_eq!(replace_first::<u64>(), 97);
    assert_eq!(replace_first::<NoCopy>(), 97);
    let caller = repeat_u64();
    assert_eq!(caller[0][1].unwrap().raw(), 7);
    let raw = Cell::new(11);
    let borrowed = repeat_borrowed(&raw);
    assert_eq!(borrowed[0][0].unwrap().raw.get(), 11);
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class PhantomDataCopy(unittest.TestCase):
    def test_zero_sized_marker_in_copy_arrays(self):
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
                "repeat_generic",
                "repeat_u64",
                "empty_grid",
                "replace_first",
            ]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIsNotNone(items["repeat_borrowed"]["todo"])
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIsNone(instances["repeat_generic__u64"]["todo"])

            (port / "phantom_test.blood").write_text('''namespace baport
test "phantom data copy arrays" {
    let marker = Id_T__new<NoCopy>(31)
    let copied = Id_T__clone<NoCopy>(marker)
    assert Id_T__raw<NoCopy>(move copied) == 31
    assert Id_T__new__u64(3).raw == 3
    let direct = repeat_generic<u64>()
    assert match direct[0][0] { .Some(id) => id.raw == 7, .None => false }
    assert match direct[0][1] { .Some(id) => id.raw == 7, .None => false }
    assert match direct[1][0] { .Some(id) => id.raw == 7, .None => false }
    assert match direct[1][1] { .Some(id) => id.raw == 7, .None => false }
    let dropped = repeat_generic<NoCopy>()
    assert match dropped[1][1] { .Some(id) => id.raw == 7, .None => false }
    let empty = empty_grid<NoCopy>()
    assert match empty[0][0] { .Some(_) => false, .None => true }
    assert match empty[1][1] { .Some(_) => false, .None => true }
    assert replace_first<u64>() == 97
    assert replace_first<NoCopy>() == 97
    let caller = repeat_u64()
    assert match caller[0][1] { .Some(id) => id.raw == 7, .None => false }
    assert match repeat_generic__u64()[0][0] { .Some(id) => id.raw == 7, .None => false }
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "phantom_test.blood"],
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


if __name__ == "__main__":
    unittest.main()
