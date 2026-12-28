"""Nested fixed-array chunk zips and constant lane scans."""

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
    for x in v { h = h.wrapping_mul(37).wrapping_add(*x as u64); }
    h
}
fn nested_core(dst: &mut [u16], xs: &[u16], ys: &[u16], start: usize) {
    let part = &mut dst[start..];
    let dst_chunks = part.as_chunks_mut::<2>().0.iter_mut();
    let x_chunks = xs.as_chunks::<2>().0.iter();
    let y_chunks = ys.as_chunks::<2>().0.iter();
    for ((d, x), y) in dst_chunks.zip(x_chunks).zip(y_chunks) {
        d[0] = x[0].wrapping_add(y[1]);
        d[1] = x[1].wrapping_add(y[0]);
    }
}
pub fn p_nested(seed: u8) -> u64 {
    let mut dst = [0u16; 9];
    for (i,x) in dst.iter_mut().enumerate() { *x = seed as u16 + i as u16; }
    let xs = [3u16,5,8,13,21,34,55];
    let ys = [1u16,2,4,8,16];
    nested_core(&mut dst, &xs, &ys, seed as usize % 3);
    sum(&dst)
}
pub fn p_replace(seed: u8) -> u64 {
    let mut dst = [0u16; 9];
    let xs = [3u16,5,8,13,21,34,55];
    let ys = [1u16,2,4,8,16];
    let mut start = seed as usize % 5;
    let part = &mut dst[start..];
    let chunks = part.as_chunks_mut::<2>().0.iter_mut();
    start += 2;
    let a = xs.as_chunks::<2>().0.iter();
    let b = ys.as_chunks::<2>().0.iter();
    for ((out, left), right) in chunks.zip(a).zip(b) {
        *out = [left[1], right[0] + start as u16];
    }
    sum(&dst)
}
fn rebind<'a>(dst: &mut [u16], mut xs: &'a [u16], ys: &'a [u16]) {
    let chunks = dst.as_chunks_mut::<2>().0.iter_mut();
    let a = xs.as_chunks::<2>().0.iter();
    let b = ys.as_chunks::<2>().0.iter();
    xs = ys;
    for ((out, left), right) in chunks.zip(a).zip(b) {
        out[0] = left[0];
        out[1] = right[0] + xs[0];
    }
}
pub fn p_rebind(seed: u8) -> u64 {
    let mut dst = [123u16; 7];
    rebind(&mut dst, &[seed as u16, 2, 3, 4], &[7, 8, 9, 10, 11, 12]);
    sum(&dst)
}
fn lanes_cn<const CN: usize>(dst: &mut [u16], xs: &[u16]) {
    let dst_chunks = dst.as_chunks_mut::<CN>().0.iter_mut();
    let x_chunks = xs.as_chunks::<CN>().0.iter();
    for (d, x) in dst_chunks.zip(x_chunks) {
        for c in 0..CN { d[c] = d[c].wrapping_add(x[c]); }
    }
}
pub fn p_lanes(seed: u8) -> u64 {
    let mut dst = [1u16,2,3,4,5,6,7];
    let xs = [9u16,8,7,6,5,4,3];
    lanes_cn::<3>(&mut dst, &xs);
    sum(&dst).wrapping_add(seed as u64)
}
pub fn p_direct(seed: u8) -> u64 {
    let mut dst = [1u16,2,3,4,5];
    for x in dst.as_chunks_mut::<2>().0.iter_mut() {
        x[0] = x[0].wrapping_add(seed as u16);
        x[1] = x[1].wrapping_mul(3);
    }
    sum(&dst)
}
'''

NEGATIVE = r'''
pub fn deferred_offset(dst: &mut [u16], n: &mut usize) {
    let chunks = dst[{ *n += 1; *n }..].as_chunks_mut::<2>().0.iter_mut();
    *n += 2;
    for d in chunks { d[0] = *n as u16; }
}
pub fn changed_offset(dst: &mut [u16], mut start: usize) {
    let chunks = dst[start..].as_chunks_mut::<2>().0.iter_mut();
    start += 2;
    for d in chunks { d[0] = start as u16; }
}
pub fn breaking(dst: &mut [u16], xs: &[u16]) {
    let dst_chunks = dst.as_chunks_mut::<2>().0.iter_mut();
    let x_chunks = xs.as_chunks::<2>().0.iter();
    for (d, x) in dst_chunks.zip(x_chunks) {
        for c in 0..2usize {
            if c == 1 { break; }
            d[c] = x[c];
        }
    }
}
pub fn dynamic_lane(dst: &mut [u16], xs: &[u16], lanes: usize) {
    let dst_chunks = dst.as_chunks_mut::<2>().0.iter_mut();
    let x_chunks = xs.as_chunks::<2>().0.iter();
    for (d, x) in dst_chunks.zip(x_chunks) {
        for c in 0..lanes {
            if c < 2 { d[c] = x[c]; }
        }
    }
}
pub fn computed_shared(dst: &mut [u16], xs: &[u16], ys: &[u16]) {
    let dst_chunks = dst.as_chunks_mut::<2>().0.iter_mut();
    let x_chunks = (&xs[1..]).as_chunks::<2>().0.iter();
    let y_chunks = ys.as_chunks::<2>().0.iter();
    for ((d, x), y) in dst_chunks.zip(x_chunks).zip(y_chunks) {
        d[0] = x[0].wrapping_add(y[0]);
    }
}
'''


class FixedArrayChunkNestedZip(unittest.TestCase):
    def test_nested_zip_and_const_lanes_match_rust(self):
        with tempfile.TemporaryDirectory() as root:
            source = Path(root, "probe.rs")
            out = Path(root, "out")
            source.write_text(PROBE)
            subprocess.run(
                [sys.executable, "skills/blood-anything/scripts/ba.py", "translate",
                 "--rustc", str(source), str(out), "--verify", "--edges", "--count", "30"],
                cwd=ROOT, check=True, capture_output=True)
            report = json.loads((out / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ["sum", "nested_core", "rebind", "p_nested", "p_replace",
                         "p_rebind", "p_lanes", "p_direct"]:
                self.assertIsNone(todos[name], todos[name])
            self.assertEqual(todos["lanes_cn"], "method core::slice::<impl [T]>::iter_mut")
            instances = {f["name"]: f["todo"] for f in report["instances"]}
            self.assertIsNone(instances["lanes_cn__3"], instances["lanes_cn__3"])
            self.assertEqual(report["verified_symbols"],
                             ["p_nested", "p_replace", "p_rebind", "p_lanes", "p_direct"])

    def test_early_exit_lane_scan_stays_negative(self):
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
            self.assertEqual(todos["breaking"], "computed mutable array chunk index")
            self.assertEqual(todos["dynamic_lane"], "computed mutable array chunk index")
            self.assertIsNotNone(todos["computed_shared"])
            self.assertIsNotNone(todos["deferred_offset"])
            self.assertIsNotNone(todos["changed_offset"])


if __name__ == "__main__":
    unittest.main()
