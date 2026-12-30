"""Sequential refinement of standard mutable-slice parallel for_each."""

import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, installed

PROBE = r'''
use rayon::iter::{IntoParallelRefMutIterator, ParallelIterator};

pub fn fill_core(values: &mut [u16], base: u16) {
    let iter = values.par_iter_mut();
    iter.for_each(|x| {
        *x = base.wrapping_add(*x);
    });
}

pub fn scale_core(values: &mut [u16], factor: u16) {
    values.par_iter_mut().for_each(|x| {
        *x = x.wrapping_mul(factor);
    });
}

pub fn p_fill(seed: u8) -> u16 {
    let mut values = [1u16, 2, 3, 4, 5];
    fill_core(&mut values, seed as u16);
    values.iter().fold(0u16, |acc, x| acc.wrapping_add(*x))
}

pub fn p_scale(seed: u8) -> u16 {
    let mut values = [1u16, 2, 3, 4, 5, 6];
    scale_core(&mut values[1..5], seed as u16 | 1);
    values.iter().fold(0u16, |acc, x| acc.wrapping_add(*x))
}
'''

NEGATIVE = r'''
use rayon::iter::{IntoParallelIterator, IntoParallelRefMutIterator, ParallelIterator};
use std::ops::{Add, Deref, DerefMut};
use std::sync::atomic::{AtomicUsize, Ordering};

pub fn atomic_order(values: &mut [u16], hits: &AtomicUsize) {
    values.par_iter_mut().for_each(|x| {
        hits.fetch_add(1, Ordering::SeqCst);
        *x = x.wrapping_add(1);
    });
}

pub fn checked_overflow(values: &mut [u16]) {
    values.par_iter_mut().for_each(|x| *x = *x + 1);
}

static HITS: AtomicUsize = AtomicUsize::new(0);
static mut MUTABLE_HITS: u16 = 0;

pub fn mutable_static(values: &mut [u16]) {
    values.par_iter_mut().for_each(|x| unsafe {
        MUTABLE_HITS = MUTABLE_HITS.wrapping_add(*x);
        *x = x.wrapping_add(1);
    });
}

pub fn atomic_static(values: &mut [u16]) {
    values.par_iter_mut().for_each(|x| {
        HITS.store(*x as usize, Ordering::SeqCst);
        *x = x.wrapping_add(1);
    });
}

fn double(x: u16) -> u16 {
    x * 2
}

pub fn opaque_call(values: &mut [u16]) {
    values.par_iter_mut().for_each(|x| {
        *x = double(*x);
    });
}

struct EffectfulOwner {
    data: Vec<u16>,
}

impl Deref for EffectfulOwner {
    type Target = [u16];
    fn deref(&self) -> &[u16] {
        &self.data
    }
}

impl DerefMut for EffectfulOwner {
    fn deref_mut(&mut self) -> &mut [u16] {
        &mut self.data
    }
}

impl EffectfulOwner {
    fn par_iter_mut(&mut self) -> rayon::slice::IterMut<'_, u16> {
        self.data.push(0);
        self.data.as_mut_slice().par_iter_mut()
    }
}

pub fn effectful_same_shape(owner: &mut EffectfulOwner) {
    owner.par_iter_mut().for_each(|x| *x = 1);
}

struct TraitEffectfulOwner {
    data: Vec<u16>,
}

impl Deref for TraitEffectfulOwner {
    type Target = [u16];
    fn deref(&self) -> &[u16] {
        &self.data
    }
}

impl DerefMut for TraitEffectfulOwner {
    fn deref_mut(&mut self) -> &mut [u16] {
        &mut self.data
    }
}

impl<'a> IntoParallelIterator for &'a mut TraitEffectfulOwner {
    type Item = &'a mut u16;
    type Iter = rayon::slice::IterMut<'a, u16>;

    fn into_par_iter(self) -> Self::Iter {
        self.data.push(0);
        self.data.as_mut_slice().par_iter_mut()
    }
}

pub fn effectful_trait_conversion(owner: &mut TraitEffectfulOwner) {
    owner.par_iter_mut().for_each(|x| *x = 1);
}

#[derive(Clone, Copy)]
struct Twice(u16);

impl Add for Twice {
    type Output = Twice;
    fn add(self, other: Twice) -> Twice {
        Twice(self.0.wrapping_add(other.0))
    }
}

pub fn overloaded_add(values: &mut [Twice]) {
    values.par_iter_mut().for_each(|x| {
        *x = *x + Twice(1);
    });
}

struct Inner {
    value: u16,
}

struct Smart(Inner);

impl Deref for Smart {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl DerefMut for Smart {
    fn deref_mut(&mut self) -> &mut Inner {
        &mut self.0
    }
}

pub fn overloaded_deref(values: &mut [Smart]) {
    values.par_iter_mut().for_each(|x| {
        x.value = x.value.wrapping_add(1);
    });
}

#[repr(transparent)]
struct Dropping(u16);

impl Drop for Dropping {
    fn drop(&mut self) {
        unsafe {
            MUTABLE_HITS = MUTABLE_HITS.wrapping_add(1);
        }
    }
}


pub fn raw_pointer_capture(values: &mut [u16], shared: usize) {
    values.par_iter_mut().for_each(|x| unsafe {
        let shared = shared as *mut u16;
        *shared = (*shared).wrapping_add(1);
        *x = x.wrapping_add(1);
    });
}

pub fn custom_drop(values: &mut [u16]) {
    values.par_iter_mut().for_each(|x| {
        let guard = Dropping(*x);
        *x = guard.0.wrapping_add(1);
    });
}
'''

MANIFEST = '''
[package]
name = "parallel-slice-probe"
version = "0.1.0"
edition = "2021"

[dependencies]
rayon = "1.10"

[lib]
path = "probe.rs"
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ParallelSliceForEach(unittest.TestCase):
    def translate(self, root, source):
        root = Path(root)
        (root / "Cargo.toml").write_text(MANIFEST)
        (root / "probe.rs").write_text(source)
        out = root / "out"
        command = [*CLI, root / "Cargo.toml", out]
        result = subprocess.run(command, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return json.loads((out / "translation.json").read_text()), (out / "port.blood").read_text()

    def test_parallel_slice_for_each_matches_rust(self):
        with tempfile.TemporaryDirectory() as root:
            report, blood = self.translate(root, PROBE)
            self.assertEqual([f["name"] for f in report["functions"] if f["todo"]], [])
            self.assertIn("for baItem", blood)
            self.assertIn("mut values", blood)

            root = Path(root)
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(r'''
use parallel_slice_probe::{fill_core, scale_core, p_fill, p_scale};

fn main() {
    println!("namespace baport");
    println!("test \u{22}parallel slice for_each\u{22} {{");
    let mut values = [65535u16, 2, 40000, 0];
    println!("    let values: [u16; 4] = [65535, 2, 40000, 0]");
    fill_core(&mut values, 2);
    println!("    fill_core(mut values, 2)");
    for (i, value) in values.iter().enumerate() {
        println!("    assert values[{i}u64] == {value}u16");
    }
    scale_core(&mut values, 3);
    println!("    scale_core(mut values, 3)");
    for (i, value) in values.iter().enumerate() {
        println!("    assert values[{i}u64] == {value}u16");
    }
    for seed in [0u8, 1, 2, 17, 255] {
        println!("    assert p_fill({seed}u8) == {}u16", p_fill(seed));
        println!("    assert p_scale({seed}u8) == {}u16", p_scale(seed));
    }
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            port = root / "out"
            (port / "parallel_test.blood").write_text(oracle.stdout)
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--all-errors", "--json", "--db", root / "check.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            result = json.loads(check.stdout)
            self.assertTrue(result["ok"])
            self.assertEqual(result["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "parallel_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2000:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )

    def test_interior_mutable_capture_stays_negative(self):
        with tempfile.TemporaryDirectory() as root:
            report, _ = self.translate(root, NEGATIVE)
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in [
                "atomic_order", "mutable_static", "atomic_static", "opaque_call",
                "overloaded_add", "overloaded_deref", "custom_drop", "raw_pointer_capture",
                "checked_overflow",
            ]:
                self.assertEqual(todos[name], "parallel for_each callback capture", name)
            # Effectful factories are now inspected rather than rejected up
            # front: the side effect inside them is the exact reason they
            # cannot lower, so the message names it.
            self.assertEqual(
                todos["effectful_same_shape"],
                "chunk dependency std::vec::Vec::<T, A>::push",
            )
            self.assertEqual(
                todos["effectful_trait_conversion"],
                "chunk dependency rayon::iter::IntoParallelIterator::into_par_iter",
            )
