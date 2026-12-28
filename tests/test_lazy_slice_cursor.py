"""Delayed construction of effect-free slice cursors."""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

PROBE = r'''
use std::ops::{Deref, DerefMut};

struct Buffer {
    data: Vec<u16>,
}

impl Deref for Buffer {
    type Target = [u16];
    fn deref(&self) -> &[u16] {
        &self.data
    }
}

impl DerefMut for Buffer {
    fn deref_mut(&mut self) -> &mut [u16] {
        &mut self.data
    }
}

fn fill_core(values: &mut [u16], base: u16) {
    let iter = values.iter_mut();
    iter.for_each(|x| {
        *x = base.wrapping_add(*x);
    });
}

fn fill_buffer(buffer: &mut Buffer, base: u16) {
    let iter = buffer.iter_mut();
    iter.for_each(|x| {
        *x = base.wrapping_add(*x);
    });
}

fn sum_core(values: &[u16], start: u16) -> u16 {
    values.iter().fold(start, |acc, x| acc.wrapping_add(*x))
}

pub fn p_fill(seed: u8) -> u16 {
    let mut values = [1u16, 2, 3, 4, 5];
    fill_core(&mut values, seed as u16);
    sum_core(&values, 3)
}

pub fn p_buffer(seed: u8) -> u16 {
    let mut buffer = Buffer { data: vec![1u16, 2, 3, 4] };
    fill_buffer(&mut buffer, seed as u16);
    sum_core(&buffer.data, 0)
}

pub fn p_tail(seed: u8) -> u16 {
    let mut values = [1u16, 2, 3, 4, 5, 6];
    let end = 3 + (seed as usize % 3);
    let iter = values[1..end].iter_mut();
    iter.for_each(|x| {
        *x = x.wrapping_add(seed as u16);
    });
    sum_core(&values, 0)
}
'''

NEGATIVE = r'''
fn touch() {}
pub fn delayed(values: &mut [u16]) {
    let iter = values.iter_mut();
    touch();
    iter.for_each(|x| *x = 1);
}
'''


class LazySliceCursor(unittest.TestCase):
    def test_stored_slice_cursors_match_rust(self):
        with tempfile.TemporaryDirectory() as root:
            source = Path(root, "probe.rs")
            out = Path(root, "out")
            source.write_text(PROBE)
            subprocess.run(
                [sys.executable, "skills/blood-anything/scripts/ba.py", "translate",
                 "--rustc", str(source), str(out), "--verify", "--edges", "--count", "40"],
                cwd=ROOT, check=True, capture_output=True)
            report = json.loads((out / "translation.json").read_text())
            self.assertEqual([f["name"] for f in report["functions"] if f["todo"]], [])
            self.assertEqual(len(report["verified_symbols"]), PROBE.count("pub fn "))

    def test_later_use_stays_negative(self):
        with tempfile.TemporaryDirectory() as root:
            source = Path(root, "negative.rs")
            out = Path(root, "out")
            source.write_text(NEGATIVE)
            subprocess.run(
                [sys.executable, "skills/blood-anything/scripts/ba.py", "translate",
                 "--rustc", str(source), str(out)],
                cwd=ROOT, check=True, capture_output=True)
            report = json.loads((out / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertEqual(todos["delayed"], "machine return type")


if __name__ == "__main__":
    unittest.main()
