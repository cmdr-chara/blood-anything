"""Scripted-entropy coverage for rand::random floats and k_means.

StandardUniform floats are logical uniform fixed-point values over 2^53 or
2^24 equally spaced results. The scripted service therefore fixes exact
inputs to the translated algorithm. Because rand's thread entropy cannot be
seeded, the k-means oracle reproduces the same deterministic arithmetic from
the pinned Rust source with those fixed initial centroids; the random-free
remainder is the same iteration order as the Rust body.
"""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_quicksort3_rand_range import ALGORITHMS, blood_check, blood_test, translate, TESTRNG

PROBE = r'''
use rand::RngExt;

pub fn free_f64() -> f64 {
    rand::random::<f64>()
}

pub fn method_f32() -> f32 {
    let mut rng = rand::rng();
    rng.random::<f32>()
}

pub fn free_u32() -> u32 {
    rand::random::<u32>()
}
'''

POINTS = [
    (0.05, 0.05),
    (0.10, 0.20),
    (0.20, 0.10),
    (0.80, 0.90),
    (0.90, 0.80),
    (0.95, 0.95),
]


def kmeans_oracle(points, n_clusters, max_iter, centroids):
    labels = [0] * len(points)
    for _ in range(max_iter):
        sums = [[0.0, 0.0] for _ in range(n_clusters)]
        counts = [0] * n_clusters
        for index, point in enumerate(points):
            nearest = 0
            for candidate, centroid in enumerate(centroids):
                dx = point[0] - centroid[0]
                dy = point[1] - centroid[1]
                distance = ((dx * dx) + (dy * dy)) ** 0.5
                bx = point[0] - centroids[nearest][0]
                by = point[1] - centroids[nearest][1]
                best = ((bx * bx) + (by * by)) ** 0.5
                if distance < best:
                    nearest = candidate
            labels[index] = nearest
            sums[nearest][0] += point[0]
            sums[nearest][1] += point[1]
            counts[nearest] += 1
        for index in range(len(centroids)):
            if counts[index] != 0:
                centroids[index] = (
                    sums[index][0] / counts[index],
                    sums[index][1] / counts[index],
                )
    return labels


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("cargo") and (ALGORITHMS / "Cargo.toml").exists(),
    "blood/cargo/pinned TheAlgorithms clone missing",
)
class RandomFloatKMeans(unittest.TestCase):
    def test_standard_uniform_floats_bit_exact(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "probe"
            (probe / "src").mkdir(parents=True)
            (probe / "Cargo.toml").write_text(
                '[package]\nname="fprobe"\nversion="0.1.0"\nedition="2021"\n'
                '[lib]\npath="src/lib.rs"\n[dependencies]\nrand="=0.10.5"\n'
            )
            (probe / "src/lib.rs").write_text(PROBE)
            out = root / "probe-port"
            report = translate(probe / "Cargo.toml", out)
            todos = {item["rust"]: item.get("todo") for item in report["functions"]}
            self.assertIsNone(todos["free_f64"], todos["free_f64"])
            self.assertIsNone(todos["method_f32"], todos["method_f32"])
            self.assertEqual(todos["free_u32"], "call to rand::random")

            test = out / "float_test.blood"
            test.write_text('''namespace baport

service RandAudit { fn draws() -> u64; }

layer FloatScript: BaRandom, RandAudit {
    let draw: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0)
    fn next_u32() -> u32 {
        let n = draw.fetch_add(1u64, .AcqRel)
        if n == 0u64 { return 0u32 }
        if n == 1u64 { return 2147483648u32 }
        if n == 2u64 { return 2147483648u32 }
        assert false
    }
    fn draws() -> u64 { draw.load(.Acquire) }
}

test "standard uniform float draws" {
    provide { FloatScript } {
        assert free_f64() == 0.5
        assert method_f32() == 0.5f32
        assert RandAudit.draws() == 3u64
    }
}
''')
            self.assertEqual(blood_check(out, root / "check-db")["diagnostics"], [])
            run = blood_test(out, root / "test-db", test.name)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("executed=1 passed=1", run.stdout)

    def test_kmeans_scripted_entropy_matches_independent_oracle(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            out = root / "algorithms-port"
            report = translate(ALGORITHMS / "Cargo.toml", out)
            todos = {item["rust"]: item.get("todo") for item in report["functions"]}
            self.assertIsNone(todos["machine_learning::k_means::k_means"], todos["machine_learning::k_means::k_means"])
            expected = kmeans_oracle(POINTS, 2, 20, [(0.25, 0.25), (0.75, 0.75)])
            self.assertEqual(expected, [0, 0, 0, 1, 1, 1])

            exact = root / "exact-oracle"
            (exact / "src").mkdir(parents=True)
            (exact / "Cargo.toml").write_text(
                '[package]\nname="kmexact"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\nrand="=0.10.5"\n'
            )
            (exact / "src/lib.rs").write_text("pub mod testrng;\npub mod kmeans;\n")
            (exact / "src/testrng.rs").write_text(TESTRNG)
            (exact / "src/kmeans.rs").write_text(
                (ALGORITHMS / "src/machine_learning/k_means.rs")
                .read_text()
                .replace("use rand::random;", "use rand::RngExt;")
                .replace("random::<f64>()", "crate::testrng::rng().random::<f64>()")
            )
            (exact / "src/main.rs").write_text(r'''
use kmexact::kmeans::k_means;
use kmexact::testrng;
fn main() {
    testrng::reset(123456789);
    let points = vec![
        (0.05, 0.05), (0.10, 0.20), (0.20, 0.10),
        (0.80, 0.90), (0.90, 0.80), (0.95, 0.95),
    ];
    let out = k_means(points, 2, 20);
    println!("out={out:?} draws={} state={}", testrng::count(), testrng::state());
}
''')
            exact_run = subprocess.run(
                ["cargo", "run", "--offline", "--quiet"], cwd=exact, capture_output=True,
                text=True, env=dict(os.environ, CARGO_NET_OFFLINE="true"), timeout=300,
            )
            self.assertEqual(exact_run.returncode, 0, exact_run.stdout + exact_run.stderr)
            self.assertIn("out=Some([0, 0, 0, 1, 1, 1]) draws=8 state=3183053261", exact_run.stdout)

            test = out / "kmeans_test.blood"
            test.write_text('''namespace baport

service RandAudit { fn draws() -> u64; }

layer KMeansRandom: BaRandom, RandAudit {
    let state: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(123456789u64)
    let count: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn next_u32() -> u32 {
        let s = state.load(.Acquire)
        state.store((s * 1103515245u64 + 12345u64) % 4294967296u64, .Release)
        count.fetch_add(1u64, .AcqRel)
        s.to_u32()
    }
    fn draws() -> u64 { count.load(.Acquire) }
}

test "kmeans separates two clusters" {
    provide { KMeansRandom } {
        let points: Vec<(f64, f64)> = [
            (0.05, 0.05),
            (0.10, 0.20),
            (0.20, 0.10),
            (0.80, 0.90),
            (0.90, 0.80),
            (0.95, 0.95)
        ]
        let result = k_means(move points, 2u64, 20)
        assert result == Option<Vec<u32>>.Some([0u32, 0, 0, 1, 1, 1])
        assert RandAudit.draws() == 8u64
    }
}
''')
            self.assertEqual(blood_check(out, root / "check-db")["diagnostics"], [])
            run = blood_test(out, root / "test-db", test.name)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("executed=1 passed=1", run.stdout)


if __name__ == "__main__":
    unittest.main()
