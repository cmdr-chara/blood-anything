"""Sequential refinement of standard mutable-slice parallel for_each."""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

PROBE = r'''
use rayon::iter::{IntoParallelRefMutIterator, ParallelIterator};

fn fill_core(values: &mut [u16], base: u16) {
    let iter = values.par_iter_mut();
    iter.for_each(|x| {
        *x = base.wrapping_add(*x);
    });
}

fn scale_core(values: &mut [u16], factor: u16) {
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
use rayon::iter::{IntoParallelRefMutIterator, ParallelIterator};
use std::sync::atomic::{AtomicUsize, Ordering};

pub fn atomic_order(values: &mut [u16], hits: &AtomicUsize) {
    values.par_iter_mut().for_each(|x| {
        hits.fetch_add(1, Ordering::SeqCst);
        *x = x.wrapping_add(1);
    });
}

static HITS: AtomicUsize = AtomicUsize::new(0);

pub fn atomic_static(values: &mut [u16]) {
    values.par_iter_mut().for_each(|x| {
        HITS.store(*x as usize, Ordering::SeqCst);
        *x = x.wrapping_add(1);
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


class ParallelSliceForEach(unittest.TestCase):
    def translate(self, root, source):
        root = Path(root)
        (root / "Cargo.toml").write_text(MANIFEST)
        (root / "probe.rs").write_text(source)
        out = root / "out"
        command = [sys.executable, "skills/blood-anything/scripts/ba.py", "translate",
                   "--rustc", str(root / "Cargo.toml"), str(out)]
        result = subprocess.run(command, cwd=ROOT, capture_output=True, text=True)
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
use parallel_slice_probe::{p_fill, p_scale};

fn main() {
    println!("namespace baport");
    println!("test \u{22}parallel slice for_each\u{22} {{");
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
            self.assertEqual(todos["atomic_order"], "parallel for_each callback capture")
            self.assertEqual(todos["atomic_static"], "parallel for_each callback capture")


if __name__ == "__main__":
    unittest.main()
