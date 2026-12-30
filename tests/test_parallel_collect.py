"""Sequential refinement of ParallelIterator::collect into Vec."""

import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, installed

PROBE = r'''
use rayon::prelude::*;

pub fn rows_par(height: u32) -> Vec<Vec<u8>> {
    (0..height).into_par_iter().map(|y| {
        vec![(y.wrapping_mul(3)) as u8; (y % 3) as usize + 1]
    }).collect()
}

pub fn scale_par(data: &[u8], factor: u8) -> Vec<u8> {
    data.par_iter().map(|x| x.wrapping_mul(factor)).collect()
}

pub fn captured_par(height: u32, base: u32) -> Vec<u32> {
    let extra = base.wrapping_add(7);
    (0..height).into_par_iter().map(|y| y.wrapping_mul(2).wrapping_add(extra)).collect()
}

pub fn vec_source_par(data: &Vec<u16>) -> Vec<u16> {
    data.par_iter().map(|x| x.wrapping_add(1)).collect()
}

pub fn p_rows(seed: u8) -> u32 {
    let rows = rows_par(seed as u32 % 5);
    let mut total = 0u32;
    for row in rows {
        total = total.wrapping_add(row.len() as u32);
        for v in row { total = total.wrapping_add(v as u32); }
    }
    total
}

pub fn p_scale(seed: u8) -> u32 {
    let data = [3u8, 1, 4, 1, 5, 9, 2, 6];
    scale_par(&data, seed | 1).iter().map(|x| *x as u32).sum()
}

pub fn p_captured(seed: u8) -> u32 {
    captured_par((seed % 4) as u32, seed as u32).iter().sum()
}

pub fn p_vec_source(seed: u8) -> u32 {
    let data = vec![10u16, 20, 30, seed as u16];
    vec_source_par(&data).iter().map(|x| *x as u32).sum()
}
'''

NEGATIVE = r'''
use rayon::prelude::*;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};

pub fn non_vec_collect(data: &[u8]) -> VecDeque<u8> {
    data.par_iter().map(|x| x + 1).collect()
}

pub fn filtered_collect(data: &[u8]) -> Vec<u8> {
    data.par_iter().filter(|x| **x > 2).map(|x| x * 2).collect()
}

pub fn inclusive_range(n: u32) -> Vec<u32> {
    (0..=n).into_par_iter().map(|y| y).collect()
}

pub fn atomic_inside(data: &[u8], hits: &AtomicUsize) -> Vec<u8> {
    data.par_iter().map(|x| {
        hits.fetch_add(1, Ordering::SeqCst);
        x + 1
    }).collect()
}

pub fn noncopy_element(data: &[String]) -> Vec<usize> {
    data.par_iter().map(|x| x.len()).collect()
}

pub fn owned_vec_source(data: Vec<u8>) -> Vec<u8> {
    data.into_par_iter().map(|x| x + 1).collect()
}
'''

MANIFEST = '''
[package]
name = "parallel-collect-probe"
version = "0.1.0"
edition = "2021"

[dependencies]
rayon = "1.10"

[lib]
path = "probe.rs"
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ParallelCollect(unittest.TestCase):
    def translate(self, root, source):
        root = Path(root)
        (root / "Cargo.toml").write_text(MANIFEST)
        (root / "probe.rs").write_text(source)
        out = root / "out"
        result = subprocess.run([*CLI, root / "Cargo.toml", out], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return json.loads((out / "translation.json").read_text()), (out / "port.blood").read_text()

    def test_parallel_collect_matches_rust(self):
        with tempfile.TemporaryDirectory() as root:
            report, blood = self.translate(root, PROBE)
            self.assertEqual([f["name"] for f in report["functions"] if f["todo"]], [])
            self.assertIn("baAcc", blood)

            root = Path(root)
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(r'''
use parallel_collect_probe::{rows_par, scale_par, captured_par, vec_source_par,
    p_rows, p_scale, p_captured, p_vec_source};

fn main() {
    println!("namespace baport");
    println!("test \u{22}parallel collect\u{22} {{");
    let rows = rows_par(4);
    println!("    let rows: Vec<Vec<u8>> = rows_par(4u32)");
    println!("    assert rows.len() == {}u64", rows.len());
    for (i, row) in rows.iter().enumerate() {
        println!("    assert rows[{}u64].len() == {}u64", i, row.len());
        for (j, v) in row.iter().enumerate() {
            println!("    assert rows[{}u64][{}u64] == {}u8", i, j, v);
        }
    }
    let empty = rows_par(0);
    println!("    let empty: Vec<Vec<u8>> = rows_par(0u32)");
    println!("    assert empty.len() == {}u64", empty.len());
    let data = [3u8, 1, 4, 1, 5, 9, 2, 6];
    println!("    let data: [u8; 8] = [3, 1, 4, 1, 5, 9, 2, 6]");
    println!("    let scaled: Vec<u8> = scale_par(data, 3u8)");
    for (i, v) in scale_par(&data, 3).iter().enumerate() {
        println!("    assert scaled[{}u64] == {}u8", i, v);
    }
    println!("    let captured: Vec<u32> = captured_par(3u32, 100u32)");
    for (i, v) in captured_par(3, 100).iter().enumerate() {
        println!("    assert captured[{}u64] == {}u32", i, v);
    }
    for seed in [0u8, 1, 2, 17, 255] {
        println!("    assert p_rows({seed}u8) == {}u32", p_rows(seed));
        println!("    assert p_scale({seed}u8) == {}u32", p_scale(seed));
        println!("    assert p_captured({seed}u8) == {}u32", p_captured(seed));
        println!("    assert p_vec_source({seed}u8) == {}u32", p_vec_source(seed));
    }
    println!("}}");
}
''''')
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
            self.assertTrue(result["ok"], result["diagnostics"])
            self.assertEqual(result["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "parallel_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2000:])
            self.assertIn(
                "executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )

    def test_negative_shapes_stay_todo(self):
        with tempfile.TemporaryDirectory() as root:
            report, _ = self.translate(root, NEGATIVE)
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ["non_vec_collect", "filtered_collect", "inclusive_range",
                         "atomic_inside", "noncopy_element", "owned_vec_source"]:
                self.assertIsNotNone(todos[name], name)
