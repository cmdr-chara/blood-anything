"""Exact logical-entropy coverage for SliceRandom::shuffle.

rand's shuffle packs increasing Fisher-Yates indices through
IncreasingUniform. The Blood entropy service exposes logical uniform draws,
so the scripted test checks both the final permutation and the exact chunk
boundary. A custom non-thread RNG must remain outside the entropy-service
lowering. The random-forest callers are compared end-to-end with the real
Rust crate on a separable data set whose prediction is stable despite random
resampling.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_quicksort3_rand_range import (
    ALGORITHMS,
    blood_check,
    blood_env,
    blood_test,
    translate,
    TESTRNG,
)

PROBE = r'''
use rand::seq::SliceRandom;

pub fn shuffled5() -> Vec<usize> {
    let mut values = vec![0usize, 1, 2, 3, 4];
    let mut rng = rand::rng();
    values.shuffle(&mut rng);
    values
}

pub fn shuffled8() -> Vec<usize> {
    let mut values = vec![0usize, 1, 2, 3, 4, 5, 6, 7];
    let mut rng = rand::rng();
    values.shuffle(&mut rng);
    values
}

pub fn shuffled20() -> Vec<usize> {
    let mut values: Vec<usize> = (0usize..20).collect();
    let mut rng = rand::rng();
    values.shuffle(&mut rng);
    values
}

pub fn shuffled40() -> Vec<usize> {
    let mut values: Vec<usize> = (0usize..40).collect();
    let mut rng = rand::rng();
    values.shuffle(&mut rng);
    values
}

pub fn shuffle_singleton() -> Vec<usize> {
    let mut values = vec![9usize];
    let mut rng = rand::rng();
    values.shuffle(&mut rng);
    values
}

struct Counting(u64);

impl rand::TryRng for Counting {
    type Error = core::convert::Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
        self.0 = self.0.wrapping_add(1);
        Ok(self.0 as u32)
    }

    fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
        self.0 = self.0.wrapping_add(1);
        Ok(self.0)
    }

    fn try_fill_bytes(&mut self, dst: &mut [u8]) -> Result<(), Self::Error> {
        dst.fill(0);
        Ok(())
    }
}

pub fn custom_shuffle() -> Vec<usize> {
    let mut values = vec![0usize, 1, 2];
    let mut rng = Counting(0);
    values.shuffle(&mut rng);
    values
}
'''


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("cargo") and (ALGORITHMS / "Cargo.toml").exists(),
    "blood/cargo/pinned TheAlgorithms clone missing",
)
class RandShuffleForest(unittest.TestCase):
    def test_increasing_uniform_chunk_and_custom_rng_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "probe"
            (probe / "src").mkdir(parents=True)
            (probe / "Cargo.toml").write_text(
                '[package]\nname="shufprobe"\nversion="0.1.0"\nedition="2021"\n'
                '[lib]\npath="src/lib.rs"\n[dependencies]\nrand="=0.10.5"\n'
            )
            (probe / "src/lib.rs").write_text(PROBE)
            out = root / "probe-port"
            report = translate(probe / "Cargo.toml", out)
            todos = {item["rust"]: item.get("todo") for item in report["functions"]}
            for name in ["shuffled5", "shuffled8", "shuffled20", "shuffled40", "shuffle_singleton"]:
                self.assertIsNone(todos[name], todos[name])
            self.assertEqual(
                todos["custom_shuffle"], "method rand::prelude::SliceRandom::shuffle"
            )

            test = out / "shuffle_test.blood"
            test.write_text('''namespace baport

service RandAudit { fn draws() -> u64; }

layer LcgShuffle: BaRandom, RandAudit {
    let state: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(987654321u64)
    let count: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn next_u32() -> u32 {
        let s = state.load(.Acquire)
        state.store((s * 1103515245u64 + 12345u64) % 4294967296u64, .Release)
        count.fetch_add(1u64, .AcqRel)
        s.to_u32()
    }
    fn draws() -> u64 { count.load(.Acquire) }
}

test "pinned rand increasing-uniform shuffles" {
    provide { LcgShuffle } {
        assert shuffled5() == [0u64, 2, 4, 1, 3]
        assert RandAudit.draws() == 1u64
    }
    provide { LcgShuffle } {
        assert shuffled8() == [6u64, 5, 4, 1, 3, 2, 0, 7]
        assert RandAudit.draws() == 1u64
    }
    provide { LcgShuffle } {
        assert shuffled20() == [6u64, 14, 17, 13, 19, 15, 12, 7, 16, 1, 3, 4, 0, 9, 18, 2, 10, 11, 5, 8]
        assert RandAudit.draws() == 3u64
    }
    provide { LcgShuffle } {
        assert shuffled40() == [6u64, 38, 28, 37, 33, 27, 30, 31, 16, 1, 3, 4, 26, 9, 18, 23, 36, 11, 22, 39, 0, 24, 5, 2, 35, 32, 20, 15, 17, 25, 34, 7, 13, 21, 12, 19, 10, 29, 14, 8]
        assert RandAudit.draws() == 6u64
    }
    provide { LcgShuffle } {
        assert shuffle_singleton() == [9u64]
        assert RandAudit.draws() == 0u64
    }
}
''')
            self.assertEqual(blood_check(out, root / "check-db")["diagnostics"], [])
            run = blood_test(out, root / "test-db", test.name)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("executed=1 passed=1", run.stdout)

    def test_random_forest_matches_rust_on_stable_inputs(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            out = root / "algorithms-port"
            report = translate(ALGORITHMS / "Cargo.toml", out)
            todos = {item["rust"]: item.get("todo") for item in report["functions"]}
            for name in [
                "machine_learning::random_forest::train_tree",
                "machine_learning::random_forest::RandomForest::fit",
                "machine_learning::random_forest::random_forest",
            ]:
                self.assertIsNone(todos[name], todos[name])

            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                '[package]\nname="rforacle"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nthe_algorithms_rust={{path="{ALGORITHMS.as_posix()}"}}\n'
            )
            (oracle / "src/main.rs").write_text(
                'use the_algorithms_rust::machine_learning::random_forest;\n'
                'fn main() {\n'
                '    let training = vec![\n'
                '        (vec![1.0, 1.0], 0.0), (vec![2.0, 2.0], 0.0), (vec![3.0, 3.0], 0.0),\n'
                '        (vec![5.0, 5.0], 1.0), (vec![6.0, 6.0], 1.0), (vec![7.0, 7.0], 1.0),\n'
                '    ];\n'
                '    println!("low={:?}", random_forest(training.clone(), vec![1.5, 1.5], 5, 4, 2, Some(2)));\n'
                '    println!("high={:?}", random_forest(training, vec![5.5, 5.5], 5, 4, 2, Some(2)));\n'
                '}\n'
            )
            built = subprocess.run(
                ["cargo", "build", "--offline", "--quiet"],
                cwd=oracle,
                capture_output=True,
                text=True,
                env=dict(os.environ, CARGO_NET_OFFLINE="true"),
                timeout=600,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = {}
            binary = oracle / "target/debug/rforacle"
            for line in subprocess.check_output([binary], text=True).splitlines():
                key, value = line.split("=", 1)
                rows[key] = value
            self.assertEqual(rows, {"low": "Some(0.0)", "high": "Some(1.0)"})

            exact = root / "exact-oracle"
            (exact / "src/machine_learning").mkdir(parents=True)
            (exact / "Cargo.toml").write_text(
                '[package]\nname="forestexact"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\nrand="=0.10.5"\n'
            )
            (exact / "src/lib.rs").write_text("pub mod machine_learning;\npub mod testrng;\n")
            (exact / "src/machine_learning/mod.rs").write_text("pub mod decision_tree;\npub mod random_forest;\n")
            (exact / "src/machine_learning/decision_tree.rs").write_text(
                (ALGORITHMS / "src/machine_learning/decision_tree.rs").read_text()
            )
            (exact / "src/machine_learning/random_forest.rs").write_text(
                (ALGORITHMS / "src/machine_learning/random_forest.rs")
                .read_text()
                .replace("rand::rng()", "crate::testrng::rng()")
            )
            (exact / "src/testrng.rs").write_text(TESTRNG)
            (exact / "src/main.rs").write_text(r'''
use forestexact::machine_learning::random_forest::random_forest;
use forestexact::testrng;

fn training() -> Vec<(Vec<f64>, f64)> {
    vec![
        (vec![1.0, 1.0], 0.0), (vec![2.0, 2.0], 0.0), (vec![3.0, 3.0], 0.0),
        (vec![5.0, 5.0], 1.0), (vec![6.0, 6.0], 1.0), (vec![7.0, 7.0], 1.0),
    ]
}
fn main() {
    testrng::reset(987654321);
    let low = random_forest(training(), vec![1.5, 1.5], 5, 4, 2, Some(2));
    println!("low={low:?} draws={} state={}", testrng::count(), testrng::state());
    let high = random_forest(training(), vec![5.5, 5.5], 5, 4, 2, Some(2));
    println!("high={high:?} draws={} state={}", testrng::count(), testrng::state());
}
''')
            exact_run = subprocess.run(
                ["cargo", "run", "--offline", "--quiet"], cwd=exact, capture_output=True,
                text=True, env=dict(os.environ, CARGO_NET_OFFLINE="true"), timeout=300,
            )
            self.assertEqual(exact_run.returncode, 0, exact_run.stdout + exact_run.stderr)
            self.assertIn("low=Some(0.0) draws=35 state=1899985252", exact_run.stdout)
            self.assertIn("high=Some(1.0) draws=71 state=4206390832", exact_run.stdout)

            test = out / "random_forest_test.blood"
            test.write_text('''namespace baport

service RandAuditForest { fn draws() -> u64; }

layer VariedRandom: BaRandom, RandAuditForest {
    let state: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(987654321u64)
    let count: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn next_u32() -> u32 {
        let s = state.load(.Acquire)
        state.store((s * 1103515245u64 + 12345u64) % 4294967296u64, .Release)
        count.fetch_add(1u64, .AcqRel)
        s.to_u32()
    }
    fn draws() -> u64 { count.load(.Acquire) }
}

test "random forest separable" {
    provide { VariedRandom } {
        provide { BaFfi } {
            let training: Vec<(Vec<f64>, f64)> = [
                ([1.0, 1.0], 0.0),
                ([2.0, 2.0], 0.0),
                ([3.0, 3.0], 0.0),
                ([5.0, 5.0], 1.0),
                ([6.0, 6.0], 1.0),
                ([7.0, 7.0], 1.0)
            ]
            let low = random_forest(move training, [1.5, 1.5], 5u64, 4u64, 2u64, Option<u64>.Some(2u64))
            assert low == Option<f64>.Some(0.0)
            assert RandAuditForest.draws() == 35u64
            let training2: Vec<(Vec<f64>, f64)> = [
                ([1.0, 1.0], 0.0),
                ([2.0, 2.0], 0.0),
                ([3.0, 3.0], 0.0),
                ([5.0, 5.0], 1.0),
                ([6.0, 6.0], 1.0),
                ([7.0, 7.0], 1.0)
            ]
            let high = random_forest(move training2, [5.5, 5.5], 5u64, 4u64, 2u64, Option<u64>.Some(2u64))
            assert high == Option<f64>.Some(1.0)
            assert RandAuditForest.draws() == 71u64
        }
    }
}
''')
            self.assertEqual(blood_check(out, root / "forest-check-db")["diagnostics"], [])
            run = blood_test(out, root / "forest-test-db", test.name)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("executed=1 passed=1", run.stdout)


if __name__ == "__main__":
    unittest.main()
