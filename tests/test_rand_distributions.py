"""Differential checks for pinned rand distributions and thread-seeded StdRng."""

from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_quicksort3_rand_range import TESTRNG, blood_check, blood_test, translate
from test_rand_free_random_range import LCG_LAYER
from test_rand_semantic_binding import function_todos, write_probe


DRAWS = r'''
use rand::{SeedableRng, rngs::StdRng};
use rand_distr::{Distribution, Normal, Uniform};

pub fn uniforms(seed: Option<u64>, low: u32, high: u32) -> u64 {
    let mut rng = if let Some(s) = seed {
        StdRng::seed_from_u64(s)
    } else {
        rand::make_rng()
    };
    let dist = Uniform::new(low, high).unwrap();
    let mut digest = 0u64;
    for _ in 0..2048 {
        digest = digest.rotate_left(7) ^ (dist.sample(&mut rng) as u64);
    }
    digest
}

pub fn normals(mean: f32, sigma: f32) -> u64 {
    let dist = Normal::new(mean, sigma).unwrap();
    let mut rng = rand::rng();
    let mut digest = 0u64;
    for _ in 0..32768 {
        let v = dist.sample(&mut rng);
        digest = digest.rotate_left(7) ^ (v.to_bits() as u64);
        digest = digest.wrapping_add(v as u32 as u64);
    }
    digest
}
'''

UNSUPPORTED = r'''
pub fn alternate_generator() {
    let _: rand::rngs::SmallRng = rand::make_rng();
}

pub fn inclusive(seed: u64) -> u32 {
    let mut rng = StdRng::seed_from_u64(seed);
    let dist = Uniform::new_inclusive(0u32, u32::MAX).unwrap();
    dist.sample(&mut rng)
}

pub fn alternate_precision(seed: u64) -> u64 {
    let mut rng = StdRng::seed_from_u64(seed);
    let dist = Uniform::new(0u64, u64::MAX).unwrap();
    dist.sample(&mut rng)
}
'''

# Replace just the thread source with a reproducible u32 stream. rand's
# thread_rng configuration calls R::from_rng(&mut rng()) in make_rng.
ORACLE = "mod scripted {\n" + TESTRNG + "}\n" + DRAWS.replace(
    "rand::rng()", "scripted::rng()"
).replace("rand::make_rng()", "StdRng::from_rng(&mut scripted::rng())") + r'''
fn main() {
    scripted::reset(3900000000);
    // More than 49% of the possible words are rejected by this range.
    let a = uniforms(Some(u64::MAX), 91, 2147483740);
    let b = uniforms(None, u32::MAX - 1, u32::MAX);
    let c = uniforms(None, 0, u32::MAX);
    let d = normals(16.0, 6.6);
    println!("{a} {b} {c} {d} {}", scripted::count());
}
'''


@unittest.skipUnless(shutil.which("blood") and shutil.which("cargo"), "blood/cargo missing")
class RandDistributions(unittest.TestCase):
    def test_seed_and_sample_match_rust_word_for_word(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = write_probe(root, "streams", DRAWS + UNSUPPORTED,
                                'rand="=0.10.5"\nrand_distr={ version="=0.6.0", features=["std_math"] }')
            port = root / "port"
            report = translate(crate / "Cargo.toml", port)
            todos = function_todos(report)
            for name in ("uniforms", "normals"):
                self.assertIsNone(todos[name], (name, todos[name]))
            for name in ("alternate_generator", "alternate_precision", "inclusive"):
                self.assertIsNotNone(todos[name], name)
            needs = {f["rust"]: set(f["needs"]) for f in report["functions"]}
            self.assertEqual(needs["uniforms"], {"BaRandom"})
            self.assertEqual(needs["normals"], {"BaRandom", "BaFfi"})

            (crate / "src/main.rs").write_text(ORACLE)
            run = subprocess.run(
                ["cargo", "run", "--quiet", "--offline"], cwd=crate,
                text=True, capture_output=True, timeout=300,
            )
            self.assertEqual(run.returncode, 0, run.stderr)
            a, b, c, d, count = map(int, run.stdout.split())
            test = port / "distributions_test.blood"
            test.write_text("namespace baport\n" + LCG_LAYER + f'''
test "uniform rejection and thread normal draws" {{
    provide {{ LcgRandom, BaFfi }} {{
        assert uniforms(Option<u64>.Some(18446744073709551615u64), 91u32, 2147483740u32) == {a}u64
        assert RandAudit.draws() == 0u64
        assert uniforms(Option<u64>.None, 4294967294u32, 4294967295u32) == {b}u64
        assert RandAudit.draws() == 8u64
        assert uniforms(Option<u64>.None, 0u32, 4294967295u32) == {c}u64
        assert RandAudit.draws() == 16u64
        assert normals(16.0f32, 6.6f32) == {d}u64
        assert RandAudit.draws() == {count}u64
    }}
}}
''')
            self.assertEqual(blood_check(port, root / "check-db")["diagnostics"], [])
            native = blood_test(port, root / "test-db", test.name)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1", native.stdout)

    def test_normal_requires_verified_std_math(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = write_probe(root, "libm_normal", DRAWS,
                                'rand="=0.10.5"\nrand_distr="=0.6.0"')
            todos = function_todos(translate(crate / "Cargo.toml", root / "port"))
            self.assertIsNone(todos["uniforms"], todos["uniforms"])
            self.assertIsNotNone(todos["normals"])
