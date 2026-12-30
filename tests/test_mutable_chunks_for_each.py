"""Write-through mutable chunks in enumerate().for_each terminals."""

import json
import subprocess
import os
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, TOOLCHAIN, installed

PROBE = r'''
fn sum(v: &[u16]) -> u64 {
    let mut h = 7u64;
    for x in v {
        h = h.wrapping_mul(31).wrapping_add(*x as u64);
    }
    h
}

fn chunks_core(values: &mut [u16], width: usize, base: u16) {
    values.chunks_mut(width).enumerate().for_each(|(i, row)| {
        row[0] = base.wrapping_add(i as u16);
        if row.len() > 1 {
            row[1] = row[0].wrapping_add(2);
        }
    });
}

fn chunks_tail(values: &mut [u16], width: usize, end: usize, base: u16) {
    values[1..end].chunks_mut(width).enumerate().for_each(|(i, row)| {
        row[0] = base.wrapping_add(i as u16);
        if row.len() > 1 {
            row[1] = row[0].wrapping_add(3);
        }
    });
}

fn enum_core(values: &mut [u16], base: u16) {
    values.iter_mut().enumerate().for_each(|(i, x)| {
        *x = base.wrapping_add(i as u16);
    });
}

fn chunks_stored(values: &mut [u16], width: usize) {
    let write_row = |(i, row): (usize, &mut [u16])| {
        row[0] = i as u16;
        if row.len() > 1 {
            row[1] = row[0].wrapping_add(5);
        }
    };
    values.chunks_mut(width).enumerate().for_each(write_row);
}

fn chunks_capture(values: &mut [u16], width: usize) -> u16 {
    let mut extra = 1u16;
    values.chunks_mut(width).enumerate().for_each(|(i, row)| {
        row[0] = extra;
        extra = extra.wrapping_add((i + 1) as u16);
    });
    extra
}

pub fn p_chunks(seed: u8) -> u64 {
    let mut values = [1u16, 2, 3, 4, 5, 6, 7];
    let width = 1 + (seed as usize % 4);
    chunks_core(&mut values, width, seed as u16);
    sum(&values)
}

pub fn p_chunks_wide(seed: u8) -> u64 {
    let mut values = [1u16, 2, 3];
    chunks_core(&mut values, 20, seed as u16);
    sum(&values)
}

pub fn p_chunks_tail(seed: u8) -> u64 {
    let mut values = [1u16, 2, 3, 4, 5, 6, 7];
    let width = 1 + (seed as usize % 3);
    let end = 4 + (seed as usize % 3);
    chunks_tail(&mut values, width, end, seed as u16);
    sum(&values)
}

pub fn p_enum(seed: u8) -> u64 {
    let mut values = [1u16, 2, 3, 4];
    enum_core(&mut values, seed as u16);
    sum(&values)
}

pub fn p_chunks_stored(seed: u8) -> u64 {
    let mut values = [1u16, 2, 3, 4, 5, 6];
    let width = 1 + (seed as usize % 4);
    chunks_stored(&mut values, width);
    sum(&values)
}

pub fn p_chunks_capture(seed: u8) -> u64 {
    let mut values = [1u16, 2, 3, 4, 5, 6];
    let width = 1 + (seed as usize % 4);
    let extra = chunks_capture(&mut values, width);
    sum(&values) + extra as u64 * 1000
}

pub fn p_chunks_inclusive(seed: u8) -> u64 {
    let mut values = [1u16, 2, 3, 4, 5, 6, 7];
    let width = 1 + (seed as usize % 3);
    let end = 2 + (seed as usize % 4);
    values[1..=end].chunks_mut(width).enumerate().for_each(|(i, row)| {
        row[0] = (seed as u16).wrapping_add(i as u16);
        if row.len() > 1 {
            row[1] = row[0].wrapping_add(4);
        }
    });
    sum(&values)
}
'''

NEGATIVE = r'''
pub fn stored_capture(values: &mut [u16]) {
    let mut extra = 1u16;
    let write_row = |(i, row): (usize, &mut [u16])| {
        row[0] = extra;
        extra = extra.wrapping_add(i as u16);
    };
    values.chunks_mut(2).enumerate().for_each(write_row);
}
pub fn strings(values: &mut [String]) {
    values.chunks_mut(2).enumerate().for_each(|(_i, row)| {
        row[0].push('x');
    });
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class MutableChunksForEach(unittest.TestCase):
    def test_write_through_chunks_match_rust(self):
        with tempfile.TemporaryDirectory() as root:
            source = Path(root, "probe.rs")
            out = Path(root, "out")
            source.write_text(PROBE)
            subprocess.run(
                [*CLI, source, out, "--verify", "--edges", "--count", "40"],
                check=True, capture_output=True, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"))
            report = json.loads((out / "translation.json").read_text())
            self.assertEqual([f["name"] for f in report["functions"] if f["todo"]], [])
            self.assertEqual(len(report["verified_symbols"]), PROBE.count("pub fn "))

    def test_zero_width_panics_before_visiting_empty_slice(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "zero.rs"
            source.write_text("""
pub fn zero(values: &mut [u16], width: usize) {
    values.chunks_mut(width).enumerate().for_each(|(i, row)| row[0] = i as u16);
}
""")
            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + """
fn main() {
    assert!(std::panic::catch_unwind(|| zero(&mut [], 0)).is_err());
}
""")
            subprocess.run(["rustc", f"+{TOOLCHAIN}", oracle, "-o", root / "oracle"], check=True)
            subprocess.run([root / "oracle"], check=True, capture_output=True)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            (port / "zero_test.blood").write_text("""
namespace baport
test "zero chunk width" {
    let items: Vec<u16> = []
    zero(mut items[..], 0)
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            checked = subprocess.check_output(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port, env=env, text=True,
            )
            result = json.loads(checked)
            self.assertTrue(result["ok"])
            self.assertEqual(result["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, text=True, capture_output=True,
            )
            output = native.stdout + native.stderr
            self.assertNotEqual(native.returncode, 0, output)
            self.assertIn("blood trap: assertion_failed in baport:baport.zero", output)
            self.assertIn("picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", output)

    def test_unsupported_payloads_and_captures_stay_negative(self):
        with tempfile.TemporaryDirectory() as root:
            source = Path(root, "negative.rs")
            out = Path(root, "out")
            source.write_text(NEGATIVE)
            subprocess.run(
                [*CLI, source, out],
                check=True, capture_output=True, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"))
            report = json.loads((out / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertEqual(todos["stored_capture"], "escaping closure")
            self.assertEqual(todos["strings"], "iterator source std::slice::ChunksMut<'_, std::string::String>")


if __name__ == "__main__":
    unittest.main()
