"""Word-for-word comparison of rand 0.10.5 StdRng::random_range."""

from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_quicksort3_rand_range import blood_check, blood_test, translate
from test_rand_semantic_binding import function_todos, write_probe


SOURCE = r'''
use rand::{RngExt, SeedableRng, rngs::StdRng};

pub fn ranges(seed: u64, low: u32, high: u32) -> u64 {
    let mut rng = StdRng::seed_from_u64(seed);
    let mut draws = 0u32;
    let samples = (0..257)
        .map(|_| rng.random_range(low..{ draws += 1; high }))
        .collect::<Vec<u32>>();
    let mut digest = draws as u64;
    for sample in samples {
        digest = digest.rotate_left(7) ^ (sample as u64);
    }
    digest ^ (rng.random_range(0u32..u32::MAX) as u64)
}

pub fn inclusive(seed: u64) -> u32 {
    let mut rng = StdRng::seed_from_u64(seed);
    rng.random_range(1u32..=7)
}

pub fn other_width(seed: u64) -> u64 {
    let mut rng = StdRng::seed_from_u64(seed);
    rng.random_range(1u64..7)
}

pub fn computed_place(seed: u64) -> u32 {
    let mut list = [StdRng::seed_from_u64(seed)];
    list[0].random_range(1u32..7)
}

pub fn other_generator(seed: u64) -> u32 {
    let mut rng = rand::rngs::SmallRng::seed_from_u64(seed);
    rng.random_range(1u32..7)
}
'''

ORACLE = r'''
fn main() {
    for (seed, low, high) in [
        (0, 0, 128), (2, 9, 10), (42, 91, 2147483740),
        (u64::MAX, 0, u32::MAX), (123, u32::MAX-19, u32::MAX)
    ] {
        println!("{seed} {low} {high} {}", probe::ranges(seed, low, high));
    }
    assert!(std::panic::catch_unwind(|| probe::ranges(0, 7, 7)).is_err());
}
'''


@unittest.skipUnless(shutil.which("blood") and shutil.which("cargo"), "blood/cargo missing")
class StdRngRange(unittest.TestCase):
    def test_seeded_map_advances_only_local_state(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = write_probe(root, "probe", SOURCE)
            port = root / "port"
            report = translate(crate / "Cargo.toml", port)
            todos = function_todos(report)
            self.assertIsNone(todos["ranges"], todos["ranges"])
            for name in ("inclusive", "other_width", "computed_place", "other_generator"):
                self.assertIsNotNone(todos[name], name)
            self.assertEqual(next(f["needs"] for f in report["functions"]
                                  if f["rust"] == "ranges"), [])
            self.assertNotIn("BaRandom", (port / "port.blood").read_text())
            (crate / "src/main.rs").write_text(ORACLE)
            run = subprocess.run(["cargo", "run", "--quiet", "--offline"], cwd=crate,
                                 capture_output=True, text=True, timeout=300)
            self.assertEqual(run.returncode, 0, run.stderr)
            test = port / "ranges_test.blood"
            lines = ['namespace baport', 'test "seeded ranges" {']
            for row in run.stdout.splitlines():
                seed, low, high, digest = row.split()
                lines.append(f"    assert ranges({seed}u64, {low}u32, {high}u32) == {digest}u64")
            test.write_text("\n".join(lines + ["}", ""]))
            trap = port / "empty_test.blood"
            trap.write_text('namespace baport\ntest "empty range" { let _ = ranges(0u64, 7u32, 7u32) }\n')
            self.assertEqual(blood_check(port, root / "check-db")["diagnostics"], [])
            native = blood_test(port, root / "test-db", test.name)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1", native.stdout)
            negative = blood_test(port, root / "trap-db", trap.name)
            self.assertEqual(negative.returncode, 1, negative.stdout + negative.stderr)
            self.assertIn("assertion_failed", negative.stdout + negative.stderr)

    def test_unbiased_is_unsupported(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = write_probe(root, "probe", SOURCE,
                                'rand={ version="=0.10.5", features=["unbiased"] }')
            todos = function_todos(translate(crate / "Cargo.toml", root / "port"))
            self.assertIsNotNone(todos["ranges"])
