"""Mutable slice cursors, split fixed chunks, and nested mutable/shared zips."""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

PROBE = r'''
fn sum(v: &[u16]) -> u64 {
    let mut h = 17u64;
    for x in v { h = h.wrapping_mul(31).wrapping_add(*x as u64); }
    h
}
fn nested_store(fw: &[u16], bw: &[u16], cx: usize) -> u64 {
    let mut store = [0u32; 16];
    let fw0 = &fw[cx..cx + 16];
    let bw0 = &bw[cx..cx + 16];
    for ((dst, f), b) in store.iter_mut().zip(fw0).zip(bw0) {
        *dst = (*f as u32).wrapping_mul(3).wrapping_add(*b as u32);
    }
    let mut h = 0u64;
    for x in store { h = h.wrapping_mul(19).wrapping_add(x as u64); }
    h
}
fn nested_lengths(fw: &[u16], bw: &[u16], cx: usize, short: bool) -> u64 {
    let mut store = [1u32; 16];
    let end = if short { cx + 12 } else { cx + 20 };
    let fw0 = &fw[cx..end];
    let bw0 = &bw[cx..cx + 20];
    for ((dst, f), b) in store.iter_mut().zip(fw0).zip(bw0) {
        *dst = (*f as u32).wrapping_add(*b as u32);
    }
    let mut positional = [0u16; 8];
    for ((dst, i), f) in positional.iter_mut().zip(0..16usize).zip(fw0) {
        *dst = (*f).wrapping_add(i as u16);
    }
    let mut h = 0u64;
    for x in store { h = h.wrapping_mul(19).wrapping_add(x as u64); }
    for x in positional { h = h.wrapping_mul(23).wrapping_add(x as u64); }
    h
}
fn core_cursor(dst_row: &mut [u16], seed: u8) {
    let mut rem = dst_row;
    for c in rem.as_chunks_mut::<32>().0.iter_mut() {
        c[0] = seed as u16;
        c[31] = 3;
    }
    rem = rem.as_chunks_mut::<32>().1;
    for c in rem.as_chunks_mut::<16>().0.iter_mut() {
        c[0] = 5;
        c[15] = 7;
    }
    rem = rem.as_chunks_mut::<16>().1;
    for c in rem.as_chunks_mut::<4>().0.iter_mut() {
        c[0] = 11;
        c[3] = 13;
    }
    rem = rem.as_chunks_mut::<4>().1;
    for x in rem.iter_mut() { *x = 17; }
}
fn copy_rows(buffer: &mut [u16], full_width: usize, rows: usize) {
    let (src_row, rest) = buffer.split_at_mut(full_width);
    for dst in rest.chunks_exact_mut(full_width).take(rows) {
        dst.copy_from_slice(src_row);
    }
}
fn control_cursor(dst: &mut [u16], cond: bool, rounds: usize) {
    let mut rem = dst;
    if cond { rem = rem.as_chunks_mut::<4>().1; }
    { rem = rem.as_chunks_mut::<4>().1; }
    for _ in 0..rounds { rem = rem.as_chunks_mut::<4>().1; }
    for x in rem.iter_mut() { *x = x.wrapping_add(1); }
}
fn partial_rows(buffer: &mut [u16], width: usize) {
    let (_, rest) = buffer.split_at_mut(width);
    for dst in rest.chunks_mut(width) {
        dst.fill(9);
    }
}
fn split_copyout(dst: &mut [u16], store: &[u32; 32]) {
    for chunk in dst.as_chunks_mut::<32>().0.iter_mut() {
        let (left, right) = chunk.split_at_mut(16);
        for (x, d) in store[..16].iter().zip(left.iter_mut()) { *d = *x as u16; }
        for (x, d) in store[16..].iter().zip(right.iter_mut()) { *d = (*x as u16).wrapping_add(1); }
    }
}
pub fn p_cursor(seed: u8) -> u64 {
    let fw: Vec<u16> = (0..80).map(|i| (i as u16).wrapping_mul(5).wrapping_add(seed as u16)).collect();
    let bw: Vec<u16> = (0..80).map(|i| (i as u16).wrapping_mul(7).wrapping_add(3)).collect();
    let mut dst = [0u16; 64];
    core_cursor(&mut dst[3..56], seed);
    let mut store = [0u32; 32];
    for (i, x) in store.iter_mut().enumerate() { *x = (i as u32) * 9 + seed as u32; }
    split_copyout(&mut dst[1..33], &store);
    copy_rows(&mut dst, 8, 2);
    partial_rows(&mut dst, 7);
    control_cursor(&mut dst, seed % 2 == 0, (seed as usize) % 3);
    sum(&dst)
        .wrapping_add(nested_store(&fw, &bw, (seed as usize) % 9))
        .wrapping_add(nested_lengths(&fw, &bw, (seed as usize) % 7, seed % 2 == 0))
}
'''

NEGATIVE = r'''
pub fn double_mutable(a: &mut [u16], b: &mut [u16], c: &[u16]) {
    for ((x, y), z) in a.iter_mut().zip(b.iter_mut()).zip(c) {
        *x = *y + *z;
    }
}
pub fn filtered_shared(a: &mut [u16], b: &[u16], c: &[u16]) {
    for ((x, y), z) in a.iter_mut().zip(b.iter().filter(|v| **v != 0)).zip(c) {
        *x = *y + *z;
    }
}
pub fn non_tail_cursor(dst: &mut [u16], other: &mut [u16]) {
    let mut rem = dst;
    rem = other;
    for c in rem.as_chunks_mut::<4>().0.iter_mut() { c[0] = 1; }
}
'''


class MutableChunkCursor(unittest.TestCase):
    def translate(self, text, out, *extra):
        with tempfile.TemporaryDirectory() as root:
            source = Path(root, "probe.rs")
            source.write_text(text)
            subprocess.run(
                [sys.executable, "skills/blood-anything/scripts/ba.py", "translate",
                 "--rustc", str(source), str(out), *extra],
                cwd=ROOT, check=True, capture_output=True)
            return json.loads((out / "translation.json").read_text())

    def test_cursor_split_and_nested_zip_match_rust(self):
        with tempfile.TemporaryDirectory() as root:
            out = Path(root, "out")
            report = self.translate(PROBE, out, "--verify", "--edges", "--count", "30")
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ["sum", "nested_store", "nested_lengths", "core_cursor", "copy_rows", "partial_rows", "control_cursor", "split_copyout", "p_cursor"]:
                self.assertIsNone(todos[name], (name, todos[name]))
            self.assertEqual(report["verified_symbols"], ["p_cursor"])

    def test_unsupported_reassignments_and_sources_stay_negative(self):
        with tempfile.TemporaryDirectory() as root:
            out = Path(root, "out")
            report = self.translate(NEGATIVE, out)
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNotNone(todos["double_mutable"])
            self.assertIsNotNone(todos["filtered_shared"])
            self.assertIsNotNone(todos["non_tail_cursor"])


if __name__ == "__main__":
    unittest.main()
