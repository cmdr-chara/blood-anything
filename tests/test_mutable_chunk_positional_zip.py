"""Positional iterators zipped with mutable exact chunks."""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

PROBE = r'''
fn sum(v: &[u16]) -> u64 {
    let mut h = 11u64;
    for x in v {
        h = h.wrapping_mul(37).wrapping_add(*x as u64);
    }
    h
}

fn zip_range_core(values: &mut [u16], stride: usize, height: usize) {
    for (row, y) in values.chunks_exact_mut(stride).zip(0..height) {
        row[0] = (y as u16).wrapping_mul(3).wrapping_add(1);
        if row.len() > 1 {
            row[1] = row[0].wrapping_add(7);
        }
    }
}

fn zip_rev_core(values: &mut [u16], stride: usize, height: usize) {
    for (row, y) in values.chunks_exact_mut(stride).zip((0..height).rev()) {
        row[0] = (y as u16).wrapping_add(13);
    }
}

fn zip_skip_core(values: &mut [u16], stride: usize, height: usize) {
    for (row, y) in values.chunks_exact_mut(stride).zip((0..height).skip(1)) {
        row[0] = (y as u16).wrapping_add(17);
    }
}

fn zip_take_core(values: &mut [u16], stride: usize, height: usize) {
    for (row, y) in values.chunks_exact_mut(stride).zip((0..height).take(2)) {
        row[0] = (y as u16).wrapping_add(19);
    }
}

fn zip_step_core(values: &mut [u16], stride: usize, height: usize) {
    for (row, y) in values.chunks_exact_mut(stride).zip((0..height).step_by(2)) {
        row[0] = (y as u16).wrapping_add(23);
    }
}

fn zip_slice_core(values: &mut [u16], stride: usize, ys: &[u16]) {
    for (row, y) in values.chunks_exact_mut(stride).zip(ys.iter()) {
        row[0] = row[0].wrapping_add(*y);
    }
}

fn values(seed: u8) -> [u16; 11] {
    let mut out = [0u16; 11];
    for (i, x) in out.iter_mut().enumerate() {
        *x = (seed as u16).wrapping_mul(29).wrapping_add(i as u16);
    }
    out
}

pub fn p_zip_range(seed: u8) -> u64 {
    let mut v = values(seed);
    zip_range_core(&mut v, 1 + (seed as usize % 4), seed as usize % 7);
    sum(&v)
}

pub fn p_zip_rev(seed: u8) -> u64 {
    let mut v = values(seed);
    zip_rev_core(&mut v, 1 + (seed as usize % 3), seed as usize % 6);
    sum(&v)
}

pub fn p_zip_skip(seed: u8) -> u64 {
    let mut v = values(seed);
    zip_skip_core(&mut v, 1 + (seed as usize % 4), seed as usize % 8);
    sum(&v)
}

pub fn p_zip_take(seed: u8) -> u64 {
    let mut v = values(seed);
    zip_take_core(&mut v, 1 + (seed as usize % 4), seed as usize % 8);
    sum(&v)
}

pub fn p_zip_step(seed: u8) -> u64 {
    let mut v = values(seed);
    zip_step_core(&mut v, 1 + (seed as usize % 4), seed as usize % 9);
    sum(&v)
}

pub fn p_zip_slice(seed: u8) -> u64 {
    let mut v = values(seed);
    let len = seed as usize % 7;
    let ys = [3u16, 5, 8, 13, 21, 34];
    zip_slice_core(&mut v, 1 + (seed as usize % 4), &ys[..len.min(ys.len())]);
    sum(&v)
}
'''

NEGATIVE = r'''
pub fn filtered(values: &mut [u16]) {
    for (row, y) in values
        .chunks_exact_mut(2)
        .zip((0..10usize).filter(|x| x % 2 == 0))
    {
        row[0] = y as u16;
    }
}
'''


class MutableChunkPositionalZip(unittest.TestCase):
    def test_positional_zip_matches_rust(self):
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

    def test_non_positional_right_side_stays_negative(self):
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
            self.assertEqual(todos["filtered"], "chunk zip source")


if __name__ == "__main__":
    unittest.main()
