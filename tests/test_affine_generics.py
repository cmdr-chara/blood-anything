import json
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
class AffineGenerics(unittest.TestCase):
    def test_noncopy_borrow_mut_move_and_generic_fields(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "affine.rs"
            port = Path(temporary) / "port"
            source.write_text(r"""
#[derive(Clone)]
pub struct Owned { pub xs: Vec<u8> }
pub struct Holder<T> { pub value: T }
pub fn identity<T>(x: T) -> T { x }
pub fn read_it<T>(x: &T) -> u64 { 0 }
pub fn forward_read<T>(x: &T) -> u64 { read_it(x) }
pub fn replace_it<T>(x: &mut T, y: T) { *x = y; }
pub fn make_holder<T>(x: T) -> Holder<T> { Holder { value: x } }
pub fn replace_holder<T>(x: &mut Holder<T>, y: T) { x.value = y; }
pub fn unwrap_holder<T>(x: Holder<T>) -> T { x.value }
pub fn use_owned(n: u8) -> u8 { let a = Owned { xs: vec![n, 2] }; let b = identity(a); b.xs[0] }
pub fn use_replace(n: u8) -> u8 { let mut a = Owned { xs: vec![n] }; replace_it(&mut a, Owned { xs: vec![7] }); a.xs[0] }
pub fn use_read(n: u8) -> u64 { let a = Owned { xs: vec![n] }; forward_read(&a) + a.xs.len() as u64 }
pub fn use_holder(n: u8) -> u8 { let h = make_holder(Owned { xs: vec![n] }); unwrap_holder(h).xs[0] }
pub fn use_holder_replace(n: u8) -> u8 { let mut h = make_holder(Owned { xs: vec![n] }); replace_holder(&mut h, Owned { xs: vec![9] }); h.value.xs[0] }
""")
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "30"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["blocked"], 0)
            self.assertEqual(
                report["verified_symbols"],
                ["use_owned", "use_replace", "use_read", "use_holder", "use_holder_replace"],
            )
            self.assertEqual(report["verified_samples"], 150)
            blood = (port / "module.blood").read_text()
            for signature in [
                "pub fn identity<T>(move x: T) -> T",
                "pub fn read_it<T>(x: T) -> u64",
                "pub fn replace_it<T>(mut x: T, move y: T)",
                "pub fn make_holder<T>(move x: T) -> Holder<T>",
                "pub fn replace_holder<T>(mut x: Holder<T>, move y: T)",
                "pub fn unwrap_holder<T>(move x: Holder<T>) -> T",
            ]:
                self.assertIn(signature, blood)
            self.assertNotIn("pub fn identity<T: Copy>", blood)

    def test_swap_and_push_move_values(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "swap.rs"
            port = Path(temporary) / "port"
            source.write_text(r"""
pub fn generic_swap<T>(a: &mut T, b: &mut T) { std::mem::swap(a, b) }
pub fn push<T>(v: &mut Vec<T>, x: T) { v.push(x); }
pub fn use_swap(n: u8) -> u8 {
    let mut a = vec![n];
    let mut b = vec![9, 1];
    std::mem::swap(&mut a, &mut b);
    a[0] ^ b[0] ^ a.len() as u8
}
pub fn use_push(n: u8) -> u8 {
    let mut v: Vec<Vec<u8>> = Vec::new();
    push(&mut v, vec![n]);
    push(&mut v, vec![3, 4]);
    v[0][0] ^ v[1][1]
}
""")
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "30"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            blood = (port / "module.blood").read_text()
            self.assertIn("pub fn generic_swap<T: Copy>(mut a: T, mut b: T)", blood)
            self.assertEqual(report["verified_symbols"], ["use_swap", "use_push"])

    def test_borrowed_interior_mutation_stays_todo(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "negative.rs"
            port = Path(temporary) / "port"
            source.write_text(r"""
use std::cell::Cell;
pub struct BorrowedCell<'a> { pub x: &'a Cell<u8> }
pub fn wrap_cell<'a>(x: &'a Cell<u8>) -> BorrowedCell<'a> { BorrowedCell { x } }
pub fn use_cell(n: u8) -> u8 { let c = Cell::new(n); wrap_cell(&c).x.get() }
""")
            result = subprocess.run(
                [*CLI, source, port], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            self.assertEqual(todos["wrap_cell"], "unsupported item BorrowedCell")
            self.assertEqual(todos["use_cell"], "blocked by wrap_cell")

    def test_borrowed_generic_snapshot_is_not_affine(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "snapshot.rs"
            port = Path(temporary) / "port"
            source.write_text(r"""
pub struct Borrowed<'a, T: ?Sized> { pub x: &'a T }
pub fn wrap<'a, T: ?Sized>(x: &'a T) -> Borrowed<'a, T> { Borrowed { x } }
pub fn use_wrap(n: u8) -> u8 { let xs = [n, 2]; wrap(&xs).x[0] }
""")
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "10"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_symbols"], ["use_wrap"])
            blood = (port / "module.blood").read_text()
            self.assertIn("pub fn wrap<T: Copy>(x: T) -> Borrowed<T>", blood)
            self.assertNotIn("pub fn wrap<T>(x: T) -> Borrowed<T>", blood)
