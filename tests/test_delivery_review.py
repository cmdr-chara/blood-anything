"""Shapes that once translated silently wrong or into rejected Blood."""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

WRAPPER = """
pub struct W<'a> { r: &'a mut u32 }
impl<'a> W<'a> {
    fn add(self, n: u32) { *self.r = self.r.wrapping_add(n); }
    fn bump(&mut self) { *self.r = self.r.wrapping_add(1); }
    fn swap(&mut self, other: &'a mut u32) { self.r = other; }
}
fn keep(w: W) -> u32 { let o = Some(w); if let Some(q) = o { q.add(3) } 1 }
fn keep_field(w: W) -> u32 { let o = Some(w.r); if let Some(q) = o { *q += 3; } 1 }
fn branch(mut w: W, x: u32) { let q = if x > 3 { w.bump(); w } else { w }; q.add(3); }
"""

HASH = """
use std::collections::HashMap;
fn fill(x: u32) -> HashMap<u32, u32> { let mut m = HashMap::new(); m.insert(1, 0); m.insert(x, 3); m }
pub fn taken(x: u32) -> u32 { fill(x).len() as u32 + { let m = fill(x); m.keys().take(1).max().copied().unwrap_or(0) } }
pub fn skipped(x: u32) -> u32 { let m = fill(x); m.keys().skip(1).max().copied().unwrap_or(0) }
pub fn signed(x: u32) -> i32 { let m = fill(x); m.values().map(|v| *v as i32).sum::<i32>() }
pub fn counted(x: u32) -> u32 { let m = fill(x); let mut n = 0; let c = m.values().filter(|v| { n += 1; **v > n }).count() as u32; c + n }
pub fn exact(x: u32) -> u32 { let m = fill(x); m.values().filter(|v| **v > 0).map(|v| *v as u64).sum::<u64>() as u32 }
"""

BOUNDS = """
pub trait Two<S> { fn two(self, s: S) -> u32; }
impl Two<u8> for u32 { fn two(self, s: u8) -> u32 { self.wrapping_add(s as u32) } }
impl Two<u16> for u32 { fn two(self, s: u16) -> u32 { self.wrapping_mul(s as u32) } }
pub fn both<T: Copy + Two<u8> + Two<u16>>(x: T) -> u32 { x.two(3u8).wrapping_add(x.two(5u16)) }
pub fn any_of<S: Copy, T: Copy + Two<S>>(x: T, s: S) -> u32 { x.two(s) }
"""

POINTERS = """
fn sub(a: u32, b: u32) -> u32 { a.wrapping_mul(3).wrapping_sub(b) }
pub fn late(f: fn(u32, u32) -> u32, mut x: u32) -> u32 { f(x, { x += 1; x }).wrapping_mul(10) + x }
pub fn cell(f: fn(&std::cell::Cell<u32>) -> u32, x: u32) -> u32 { let c = std::cell::Cell::new(x); f(&c) + c.get() }
pub fn plain(f: fn(u32, u32) -> u32, x: u32) -> u32 { f(x, 2) }
pub fn run(x: u32) -> u32 { plain(sub, x) }
"""

ORDER = """
use std::cmp::Ordering;
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct R(u32);
impl PartialOrd for R { fn partial_cmp(&self, o: &R) -> Option<Ordering> { Some(self.cmp(o)) } }
impl Ord for R { fn cmp(&self, o: &R) -> Ordering { o.0.cmp(&self.0) } }
fn pick<T: Copy, F: Fn(&T, &T) -> Ordering>(a: T, b: T, f: F) -> T { if f(&a, &b) == Ordering::Less { a } else { b } }
pub fn reversed(x: u32) -> u32 { pick(R(x), R(7), <R as Ord>::cmp).0 }
pub fn natural(x: u32) -> u32 { pick(x, 7, <u32 as Ord>::cmp) }
"""

LOANS = """
fn grow(v: &mut Vec<u32>, x: u32) -> &mut Vec<u32> { v.push(x); v }
fn scalar(x: &mut u32) -> &mut u32 { *x = x.wrapping_add(1); x }
pub fn through(x: u32) -> u32 { let mut v = vec![1]; grow(&mut v, x).push(5); grow(&mut v, x).swap(0, 1); v[0].wrapping_mul(9).wrapping_add(v.len() as u32) }
pub fn assigned(x: u32) -> u32 { let mut v = vec![1]; *grow(&mut v, x) = vec![]; v.len() as u32 }
"""


class DeliveryReview(unittest.TestCase):
    def todos(self, source, *flags):
        with tempfile.TemporaryDirectory() as tmp:
            path, out = Path(tmp) / "probe.rs", Path(tmp) / "port"
            path.write_text(source)
            subprocess.run([*CLI, path, out, *flags], check=True, capture_output=True, text=True)
            subprocess.run(["blood", "check"], cwd=out, check=True, capture_output=True)
            functions = json.loads((out / "translation.json").read_text())["functions"]
            return {item["name"]: item["todo"] for item in functions}

    def test_escaping_wrapper_parameters_stay_todo(self):
        todos = self.todos(WRAPPER)
        for name in ["W__a__swap", "keep", "keep_field", "branch"]:
            self.assertEqual(todos[name], "stored loan wrapper", name)
        self.assertIsNone(todos["W__a__add"])
        self.assertIsNone(todos["W__a__bump"])

    def test_positional_and_impure_hash_chains_stay_todo(self):
        todos = self.todos(HASH, "--verify")
        for name in ["taken", "skipped", "signed", "counted"]:
            self.assertEqual(todos[name], "hash iteration order", name)
        self.assertIsNone(todos["exact"])

    def test_two_instances_of_a_parametric_trait_stay_todo(self):
        todos = self.todos(BOUNDS)
        self.assertEqual(todos["both"], "two instances of one parameterized trait")
        self.assertIsNone(todos["any_of"])

    def test_function_pointer_arguments_keep_their_order(self):
        todos = self.todos(POINTERS)
        self.assertEqual(todos["late"], "fn pointer argument order")
        self.assertEqual(todos["cell"], "fn pointer to shared mutable state")
        self.assertIsNone(todos["run"])

    def test_handwritten_order_is_not_replaced_as_a_callback(self):
        todos = self.todos(ORDER, "--verify")
        self.assertIn("unsupported ordering", todos["reversed"])
        self.assertIsNone(todos["natural"])

    def test_writes_through_returned_loans_reach_the_owner(self):
        todos = self.todos(LOANS, "--verify")
        self.assertIsNone(todos["through"])
        self.assertIsNotNone(todos["assigned"])
        self.assertIsNotNone(todos["scalar"])


if __name__ == "__main__":
    unittest.main()
