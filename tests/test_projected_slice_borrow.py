"""Mutable projected field loans and static trait mappers over borrowed slices."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


LIB = r"""
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};

pub trait Read: Copy {
    type Part: Copy;
    fn pick(s: &[Self::Part]) -> &Self;
}

impl Read for u8 {
    type Part = u8;
    fn pick(s: &[u8]) -> &Self { &s[1] }
}

pub struct Store<P, C> { pub data: C, pub tag: PhantomData<P> }

impl<P: Read, C: Deref<Target = [P::Part]>> Deref for Store<P, C> {
    type Target = [P::Part];
    fn deref(&self) -> &Self::Target { &self.data }
}

impl<P: Read, C: DerefMut<Target = [P::Part]>> DerefMut for Store<P, C> {
    fn deref_mut(&mut self) -> &mut Self::Target { &mut self.data }
}

impl<P: Read, C: Deref<Target = [P::Part]>> Store<P, C> {
    pub fn checked(&self, i: usize) -> Option<&P> {
        self.data.get(i..i+2).map(P::pick)
    }
}

pub fn update(b: &mut Store<u8, Vec<u8>>, i: usize, x: u8) -> Option<u8> {
    b.deref_mut()[i] = x;
    b.checked(0).copied()
}

pub fn patch<P: Read>(b: &mut Store<P, Vec<P::Part>>, i: usize, v: P::Part) {
    b.deref_mut()[i] = v;
}

pub fn read<P: Read, C: Deref<Target = [P::Part]>>(b: &Store<P, C>, i: usize) -> Option<P> {
    b.checked(i).copied()
}

pub fn concrete(b: &Store<u8, Vec<u8>>, i: usize) -> Option<u8> { read(b, i) }

pub fn size(b: &Store<u8, Vec<u8>>) -> usize { b.len() }
pub fn empty(b: &Store<u8, Vec<u8>>) -> bool { b.is_empty() }

pub struct Shift { pub data: Vec<u8>, pub calls: u8 }
impl Deref for Shift {
    type Target = [u8];
    fn deref(&self) -> &Self::Target { &self.data[1..] }
}
impl DerefMut for Shift {
    fn deref_mut(&mut self) -> &mut Self::Target { self.calls += 1; &mut self.data[1..] }
}
pub fn shifted(b: &mut Store<u8, Shift>) { b.deref_mut()[0] = 9; }
pub fn shifted_copy(mut b: Shift) -> Shift {
    (*b)[0..1].copy_from_slice(&[9]);
    b
}
pub fn shifted_len(b: &Shift) -> usize { b.len() }
pub fn shifted_empty(b: &Store<u8, Shift>) -> bool { b.is_empty() }

pub fn unknown<P: Read, C: DerefMut<Target = [P::Part]>>(b: &mut Store<P, C>, v: P::Part) {
    b.deref_mut()[0] = v;
}

pub trait NotCopy {
    type Part: Copy;
    fn view(s: &[Self::Part]) -> &Self;
}
pub fn not_copy<P: NotCopy>(s: &[P::Part]) -> Option<&P> {
    s.get(0..1).map(P::view)
}

pub trait Global: Copy {
    type Part: Copy;
    fn view(s: &[Self::Part]) -> &'static Self;
}
pub fn other_region<P: Global + 'static>(s: &[P::Part]) -> Option<&'static P> {
    s.get(0..1).map(P::view)
}

pub fn effect<P: Read>(s: &[P::Part], calls: &mut u8) -> Option<P> {
    s.get(0..1).map({ *calls += 1; P::pick }).copied()
}
"""

ORACLE = r"""
fn main() {
    let mut b = Store::<u8, _> { data: vec![5, 8, 13], tag: PhantomData };
    b.deref_mut()[1] = 17;
    b.deref_mut()[2] = 19;
    println!("{}", b.checked(0).unwrap());
    println!("{}", read(&b, 1).unwrap());
    println!("{}", concrete(&b, 2).is_some());
    patch(&mut b, 1, 23);
    println!("{}", b.data[1]);
    println!("{}", update(&mut b, 1, 29).unwrap());
    println!("{}", size(&b));
    println!("{}", empty(&b));
    b.data.clear();
    println!("{}", size(&b));
    println!("{}", empty(&b));
}
"""

TEST = """
test "projected generic and specialized loans" {{
    let b = Store<u8, Vec<u8>> {{ data: [5, 8, 13], tag: () }}
    let first = Store_P__C__deref_mut<u8, u8>(mut b)
    first[1] = 17
    let second = Store_P__C__deref_mut__u8_std__vec__Vec_u8_(mut b)
    second[2] = 19
    assert (Store_P__C__checked<u8, u8, Vec<u8>>(b, 0) ?? 0) == {0}
    assert (Store_P__C__checked__u8_std__vec__Vec_u8_(b, 0) ?? 0) == {0}
    assert (read<u8, u8, Vec<u8>>(b, 1) ?? 0) == {1}
    assert (read__u8_std__vec__Vec_u8_(b, 1) ?? 0) == {1}
    assert concrete(b, 2).is_some() == {2}
    assert read<u8, u8, Vec<u8>>(b, 2).is_some() == {2}
    patch<u8, u8>(mut b, 1, move 23u8)
    assert b.data[1] == {3}
    assert (update(mut b, 1, 29) ?? 0) == {4}
    assert b.data[1] == {4}
    assert size(b) == {5}
    assert empty(b) == {6}
    let blank = Store<u8, Vec<u8>> {{ data: [], tag: () }}
    assert size(blank) == {7}
    assert empty(blank) == {8}
}}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ProjectedSliceBorrow(unittest.TestCase):
    def test_projected_loans_and_mapper(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "store.rs"
            source.write_text(LIB)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"] for f in report["functions"] if f["todo"]}
            self.assertEqual(todos, {
                "shifted", "shifted_copy", "shifted_len", "shifted_empty",
                "unknown", "not_copy", "other_region", "effect",
            })

            source.write_text(LIB + ORACLE)
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", source, "-o", root / "oracle"], check=True)
            values = subprocess.check_output([root / "oracle"], text=True).splitlines()
            with (port / "port.blood").open("a") as blood:
                blood.write(TEST.format(*values))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                native.stdout,
            )

            # Keep the generic loan live across a second, specialized borrow.
            conflict = port / "conflict_test.blood"
            conflict.write_text("""namespace baport
test "overlapping projected views" {
    let b = Store<u8, Vec<u8>> { data: [5, 8], tag: () }
    let first = Store_P__C__deref_mut<u8, u8>(mut b)
    let second = Store_P__C__deref_mut__u8_std__vec__Vec_u8_(mut b)
    first[0] = second[1]
}
""")
            negative = subprocess.run(
                ["blood", "test", conflict.name, "--engine", "native", "--db", root / "conflict.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertNotEqual(negative.returncode, 0)
            self.assertIn("live_view", negative.stdout + negative.stderr)
            self.assertIn(
                "listed=0 picked=1 executed=0 passed=0 failed=0 skipped=0 refused=1",
                negative.stdout + negative.stderr,
            )
