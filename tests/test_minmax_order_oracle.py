"""Comparator call order and count oracle for fused minmax consumption.

A non-capturing closure is not pure in principle: it can panic, call
effectful free functions or observe global state. The order and count of
comparator calls are therefore observable and must match rustc exactly.
Two probing devices, both non-capturing and droppable-free:

1. selective-panic comparators: the comparator panics only when a exact
   ordered pair of values is compared in that order. Inputs are crafted
   so that any deviation in evaluation order or count changes whether
   the panicking pair is hit — the cargo oracle discovers the true
   behavior through catch_unwind and the blood run must match bitwise:
   same panics, same values.

2. a read-counting iterator: its next() panics when pulled beyond a
   parameterized threshold, so the exact number of pulls is pinned by
   which thresholds complete and which panic.

Variants whose comparator or iterator panics are verified as failing
blood runs; completing variants assert values bitwise.
"""
import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent

LIB = '''
use itertools::Itertools;

fn encode(m: itertools::MinMaxResult<u64>) -> i64 {
    match m {
        itertools::MinMaxResult::NoElements => -1,
        itertools::MinMaxResult::OneElement(i) => 2000 + i as i64,
        itertools::MinMaxResult::MinMax(a, b) => (a * 10000 + b) as i64,
    }
}

// Ordered-pair selective panic: panics only when the exact values x=71
// y=23 are compared in this orientation.
pub fn mmb_pair(values: &[u64]) -> i64 {
    encode(values.iter().copied().minmax_by(|x, y| {
        if *x == 71 && *y == 23 { panic!("ordered pair hit") }
        x.cmp(y)
    }))
}

// Reverse-orientation pair.
pub fn mmb_pair_rev(values: &[u64]) -> i64 {
    encode(values.iter().copied().minmax_by(|x, y| {
        if *x == 23 && *y == 71 { panic!("reverse pair hit") }
        x.cmp(y)
    }))
}

// Read-counting iterator: next() panics once the pull count reaches the
// threshold. A correct fused consumption of len elements pulls exactly
// len + 1 times (the final None included).
pub struct Counting { pub pos: u64, pub len: u64, pub limit: u64 }
impl Iterator for Counting {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.pos >= self.limit { panic!("over-pulled") }
        self.pos += 1;
        if self.pos <= self.len {
            Some((self.pos * 37) % 101)
        } else {
            None
        }
    }
}

pub fn mmb_counted(len: u64, limit: u64) -> i64 {
    encode(Counting { pos: 0, len, limit }.minmax_by(|x, y| x.cmp(y)))
}

pub fn drive_pair_a() -> i64 { mmb_pair(&[71, 5, 23, 9, 50]) }
pub fn drive_pair_b() -> i64 { mmb_pair(&[5, 9, 71, 50, 23]) }
pub fn drive_pair_c() -> i64 { mmb_pair(&[23, 71]) }
pub fn drive_pair_d() -> i64 { mmb_pair(&[71, 23]) }
pub fn drive_pair_e() -> i64 { mmb_pair(&[71, 71, 23, 23]) }
pub fn drive_rev_a() -> i64 { mmb_pair_rev(&[71, 5, 23, 9, 50]) }
pub fn drive_rev_b() -> i64 { mmb_pair_rev(&[23, 71]) }
pub fn drive_count_3exact() -> i64 { mmb_counted(3, 4) }
pub fn drive_count_3tight() -> i64 { mmb_counted(3, 3) }
pub fn drive_count_5exact() -> i64 { mmb_counted(5, 6) }
pub fn drive_count_5loose() -> i64 { mmb_counted(5, 8) }
pub fn drive_count_0() -> i64 { mmb_counted(0, 1) }
'''

ORACLE_BIN = '''
use probe::*;
use std::panic;

fn report(name: &str, f: fn() -> i64) {
    panic::set_hook(Box::new(|_| {}));
    match panic::catch_unwind(f) {
        Ok(v) => println!("{name} value {v}"),
        Err(_) => println!("{name} panic"),
    }
}

fn main() {
    report("pair_a", drive_pair_a);
    report("pair_b", drive_pair_b);
    report("pair_c", drive_pair_c);
    report("pair_d", drive_pair_d);
    report("pair_e", drive_pair_e);
    report("rev_a", drive_rev_a);
    report("rev_b", drive_rev_b);
    report("count_3exact", drive_count_3exact);
    report("count_3tight", drive_count_3tight);
    report("count_5exact", drive_count_5exact);
    report("count_5loose", drive_count_5loose);
    report("count_0", drive_count_0);
}
'''


def toolchain():
    return "nightly-2026-10-01"


def blood_binary():
    blood = shutil.which("blood")
    if blood:
        return blood
    candidate = pathlib.Path("/home/ubuntu/.local/ba-tools-023/blood")
    return str(candidate) if candidate.exists() else None


class MinMaxOrderOracleTest(unittest.TestCase):
    def test_order_and_count_bitwise(self):
        blood = blood_binary()
        if not blood:
            raise unittest.SkipTest("requires blood")
        holder = tempfile.TemporaryDirectory(prefix="ba-mmo-")
        self.addCleanup(holder.cleanup)
        work = pathlib.Path(holder.name) / "crate"
        (work / "src" / "bin").mkdir(parents=True)
        checkout = None
        for candidate in (
            pathlib.Path(os.environ["BA_ITERTOOLS_CHECKOUT"]) if os.environ.get("BA_ITERTOOLS_CHECKOUT") else None,
            REPO.parent / "clones" / "itertools",
            pathlib.Path.home() / "repos" / "clones" / "itertools",
        ):
            if candidate and candidate.exists():
                checkout = candidate
                break
        if checkout is None:
            self.fail("pinned itertools checkout missing")
        itcopy = pathlib.Path(holder.name) / "itertools"
        shutil.copytree(checkout, itcopy, ignore=shutil.ignore_patterns("target"))
        (work / "Cargo.toml").write_text(
            '[package]\nname = "probe"\nversion = "0.1.0"\nedition = "2021"\n\n'
            '[dependencies]\nitertools = { path = "../itertools" }\n\n[workspace]\n'
        )
        (work / "src" / "lib.rs").write_text(LIB)
        (work / "src" / "bin" / "oracle.rs").write_text(ORACLE_BIN)

        oracle_run = subprocess.run(
            ["rustup", "run", toolchain(), "cargo", "run", "--quiet", "--bin", "oracle"],
            cwd=work, capture_output=True, text=True,
        )
        if oracle_run.returncode != 0:
            raise AssertionError(f"oracle build failed: {oracle_run.stderr[-400:]}")
        oracle = {}
        for line in oracle_run.stdout.strip().splitlines():
            parts = line.split()
            oracle[parts[0]] = ("panic", None) if parts[1] == "panic" else ("value", int(parts[2]))
        self.assertEqual(len(oracle), 12)
        # The oracle itself must show discrimination: at least one panic and
        # one value across the selective-pair variants, otherwise the probe
        # sequences are vacuous.
        kinds = {k: v[0] for k, v in oracle.items()}
        self.assertIn("panic", kinds.values())
        self.assertIn("value", kinds.values())

        (work / "src" / "bin" / "oracle.rs").unlink()
        target = pathlib.Path(holder.name) / "out"
        result = subprocess.run(
            ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"),
             "translate", "--rustc", str(work / "Cargo.toml"), str(target)],
            cwd=REPO, capture_output=True, text=True,
        )
        if result.returncode != 0:
            raise AssertionError(f"translation failed: {result.stderr[-400:]}")
        port = (target / "port.blood").read_text()
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        env["PATH"] = "/home/ubuntu/.local/ba-tools-023:" + env.get("PATH", "")

        # Every variant drives: compare behavior class bitwise.
        for variant, (kind, value) in sorted(oracle.items()):
            fn = f"drive_{variant}"
            if f"TODO {fn}" in port or f"TODO {variant}" in port:
                continue  # unproven-effect variants may stay honest TODOs
            test_file = target / f"probe_{variant}.blood"
            if kind == "value":
                sign = "" if value >= 0 else "-"
                test_file.write_text(
                    f'test "probe {variant}" {{\n    assert baport.{fn}() == {sign}{abs(value)}i64\n}}\n'
                )
                run = subprocess.run(
                    [blood, "test", "--engine", "native", test_file.name],
                    capture_output=True, text=True, cwd=target, env=env,
                )
                self.assertEqual(run.returncode, 0, f"{variant}: {run.stdout}{run.stderr}")
            else:
                test_file.write_text(
                    f'test "probe {variant}" {{\n    assert baport.{fn}() == 0i64\n}}\n'
                )
                run = subprocess.run(
                    [blood, "test", "--engine", "native", test_file.name],
                    capture_output=True, text=True, cwd=target, env=env,
                )
                self.assertNotEqual(run.returncode, 0, f"{variant}: expected panic, run succeeded")
        # At least the read-counting variants must be exercised in blood:
        # they carry no unproven effect. If every counting variant is TODO
        # the test proves nothing about counts.
        counted = [v for v in oracle if v.startswith("count") and f"TODO drive_{v}" not in port]
        self.assertTrue(len(counted) >= 3, f"counting variants untranslated: {counted}")


if __name__ == "__main__":
    unittest.main()
