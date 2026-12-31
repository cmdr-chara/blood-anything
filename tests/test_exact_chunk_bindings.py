"""A named slice cursor is constructed before its adapters and consumed once."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI


SOURCE = r"""
fn visit(dst: &mut [u8], width: usize, first: usize, count: usize, lo: u32, hi: u32) -> usize {
    let mut trace = 0usize;
    let rows = dst.chunks_exact_mut({ trace = trace * 10 + 1; width });
    trace = trace * 10 + rows.len();
    let n = rows.len();
    for (i, row) in rows.skip({ trace = trace * 10 + 2; first })
                         .take({ trace = trace * 10 + 3; count }).enumerate() {
        if i == 1 { continue; }
        let chunks = row.chunks_exact_mut(2);
        for (x, chunk) in (lo..hi).zip(chunks) {
            if x == 6 { break; }
            chunk[0] = (i + n) as u8;
            chunk[1] = x as u8;
        }
    }
    trace
}

pub fn probe(seed: u8) -> u64 {
    let mut data = [71u8; 39];
    let trace = visit(&mut data[1..38], 4 + seed as usize % 5,
                      seed as usize % 11, seed as usize % 7,
                      seed as u32 % 7, seed as u32 % 10);
    let mut h = trace as u64;
    for v in data { h = h.wrapping_mul(31).wrapping_add(v as u64); }
    h
}
"""

UNSUPPORTED = r"""
pub fn observed_cursor(dst: &mut [u8], trace: &mut usize) {
    let mut rows = dst.chunks_exact_mut(2);
    *trace = rows.next().unwrap().len();
    for (i, row) in rows.skip(0).take(4).enumerate() {
        row[0] = i as u8;
    }
}

pub fn filtered_cursor(dst: &mut [u8]) {
    let rows = dst.chunks_exact_mut(2);
    for (i, row) in rows.filter(|r| r[0] > 4).skip(1).take(3).enumerate() {
        row[0] = i as u8;
    }
}
"""


class ExactChunkBindings(unittest.TestCase):
    def test_consumption(self):
        with tempfile.TemporaryDirectory() as tmp:
            src = Path(tmp, "cursor.rs")
            port = Path(tmp, "port")
            src.write_text(SOURCE + UNSUPPORTED)
            subprocess.run([*CLI, src, port, "--verify", "--count", "64", "--edges"],
                           check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(items["visit"])
            self.assertIsNone(items["probe"])
            self.assertTrue(items["observed_cursor"])
            self.assertTrue(items["filtered_cursor"])
            self.assertEqual(report["verified_symbols"], ["probe"])

            # Even an empty receiver and a zero take count must evaluate
            # chunks_exact_mut and reject its zero width.
            test = port / "zero_width_test.blood"
            test.write_text("""namespace baport

test "zero width before traversal" {
    let dst: Vec<u8> = []
    let unused = visit(mut dst[..], 0u64, 0u64, 0u64, 0u32, 0u32)
}
""")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", Path(tmp, "db"), test.name],
                cwd=port, text=True, capture_output=True,
                env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            )
            self.assertIn("executed=1 passed=0 failed=1 skipped=0 refused=0",
                          result.stdout + result.stderr)
