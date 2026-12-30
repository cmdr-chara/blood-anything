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
    def test_shared_trait_forwarding_requires_transparent_impl(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "forward.rs"
            port = Path(temporary) / "port"
            source.write_text(r"""
pub trait Read { fn read(&self) -> u64; }
impl<T: Read> Read for &T { fn read(&self) -> u64 { (**self).read() } }
pub fn observe<T: Read>(x: T) -> u64 { x.read() }
pub fn twice<T: Read>(x: &T) -> u64 { observe(x) + x.read() }
pub struct Data { pub xs: Vec<u8> }
impl Read for Data { fn read(&self) -> u64 { self.xs.len() as u64 } }
pub fn concrete(x: Data) -> u64 { twice(&x) + observe(x) }
pub fn store(dst: &mut Vec<Data>, src: Option<Data>) {
    dst.push(match src { Some(v) => v, None => return });
}

pub trait Different { fn get(&self) -> u64; }
impl<T: Different> Different for &T { fn get(&self) -> u64 { (**self).get() + 1 } }
pub fn take<T: Different>(x: T) -> u64 { x.get() }
pub fn reject<T: Different>(x: &T) -> u64 { take(x) }
pub fn consume<T: Read>(x: T) -> u64 { let a = x.read(); drop(x); a }
pub fn reject_drop<T: Read>(x: &T) -> u64 { consume(x) }

use std::sync::atomic::{AtomicUsize, Ordering};
static DROPS: AtomicUsize = AtomicUsize::new(0);
struct Guard;
impl Drop for Guard {
    fn drop(&mut self) { DROPS.fetch_add(1, Ordering::Relaxed); }
}
pub trait Guarded { fn inspect(&self) -> u64; }
impl<T: Guarded> Guarded for &T {
    fn inspect(&self) -> u64 { let _guard = Guard; (**self).inspect() }
}
pub fn guarded<T: Guarded>(x: T) -> u64 { x.inspect() }
pub fn reject_guard<T: Guarded>(x: &T) -> u64 { guarded(x) }
""")
            subprocess.run([*CLI, source, port], capture_output=True, text=True, check=True)
            blood = (port / "port.blood").read_text()
            self.assertIn("pub fn observe<T: BaTrait_Read>(move x: T)", blood)
            self.assertIn("pub fn twice<T: BaTrait_Read>(x: T)", blood)
            for name in ["reject", "reject_drop", "reject_guard"]:
                self.assertRegex(blood, rf"// TODO {name} .*generic argument that moves")
            (port / "direct_test.blood").write_text("""namespace baport

test "borrowed forwarding preserves reuse" {
    let xs: Vec<u8> = Vec.new()
    xs.push(2)
    let data = Data { xs: move xs }
    assert twice<Data>(data) == 2
    assert data.xs[0] == 2
    assert observe<Data>(move data) == 1
    let dst: Vec<Data> = Vec.new()
    let item: Option<Data> = .Some(Data { xs: Vec.new() })
    store(mut dst, move item)
    assert dst.len() == 1
}
""")
            subprocess.run(
                ["blood", "test", "--engine", "native", "--db", Path(temporary) / "db"],
                cwd=port,
                check=True,
            )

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
            self.assertIn("pub fn generic_swap<T: Copy + std.Storable>(mut a: T, mut b: T)", blood)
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
            self.assertIn("pub fn wrap<T: Copy + std.Storable>(x: T) -> Borrowed<T>", blood)
            self.assertNotIn("pub fn wrap<T>(x: T) -> Borrowed<T>", blood)
