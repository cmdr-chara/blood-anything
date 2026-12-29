"""Entropy provider for the rand crate, verified bit-exact with scripted draws.

rand::rng() and random_range over exclusive u64/usize ranges lower to the
BaRandom service; the thread-rng handle type bridges to a stateless token
because every handle shares the one entropy source. Rust panics on empty
or inverted ranges — the explicit width guard traps in exactly the same
executions. Verification consumes an identical scripted sequence on both
sides through the stateful layer (atomics in layers carry the draw index),
exercising the retry path of affine_generate_key: the first draw pair is
non-coprime, the second succeeds."""
import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REAL = pathlib.Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "clones/Rust"))
TOOLCHAIN = "nightly-2026-10-01"

SCRIPTED = '''
namespace baport
layer Scripted: BaRandom {
    let draw: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0)
    fn next_below_u64(bound: u64) -> u64 {
        let n = draw.load(.Acquire)
        draw.store(n + 1u64, .Release)
        if n == 0u64 { return 3u64 }
        if n == 1u64 { return 0u64 }
        6u64
    }
}
test "affine scripted draws" {
    provide { Scripted } {
        assert affine_generate_key() == EXPECTEDu64
    }
}
'''

# the scripted sequence, consumed in draw order key_a then key_b:
# iter1: key_a = 2+3 = 5, key_b = 1+0 = 1, gcd(5, 95) = 5 -> retry
# iter2: key_a = 2+6 = 8, key_b = 1+6 = 7, gcd(8, 95) = 1 -> 8*95+7 = 767
ORACLE = '''
fn gcd(mut a: usize, mut b: usize) -> usize {
    while b != 0 { let t = b; b = a % b; a = t; }
    a
}
fn scripted_key() -> usize {
    let symbols_len = 95usize;
    let draws = [3usize, 0, 6, 6, 6, 6];
    let mut n = 0;
    loop {
        let key_a = 2 + draws[n]; n += 1;
        let key_b = 1 + draws[n]; n += 1;
        if gcd(key_a, symbols_len) == 1 {
            return key_a * symbols_len + key_b;
        }
    }
}
fn main() {
    println!("{}", scripted_key());
}
'''


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("cargo") and REAL.exists(),
    "blood/cargo/pinned clone missing",
)
class RandEntropyProvider(unittest.TestCase):
    def test_affine_key_bit_exact_scripted(self):
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        out = tmp / "out"
        subprocess.run(
            ["python3", "ba.py", "translate", str(REAL / "Cargo.toml"), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True,
        )
        rep = json.loads((out / "translation.json").read_text())
        todos = {f["name"]: f.get("todo") for f in rep["functions"]}
        self.assertIsNone(
            todos.get("affine_generate_key"), str(todos.get("affine_generate_key"))[:200]
        )
        oracle = tmp / "oracle.rs"
        oracle.write_text(ORACLE)
        exe = tmp / "oracle"
        subprocess.run(
            ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle, "-o", exe],
            check=True, capture_output=True,
        )
        expected = subprocess.check_output([exe], text=True).strip()
        # tests live in their own file beside the port, as in the
        # thread-local suites: blood test scans the package directory
        shutil.copytree(out, work := tmp / "work")
        (work / "rand_test.blood").write_text(SCRIPTED.replace("EXPECTED", expected))
        env = dict(os.environ)
        env["BLOOD_NO_VERDICT_CACHE"] = "1"
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", str(work / "db")],
            cwd=work, capture_output=True, text=True, env=env,
        )
        self.assertIn(
            "executed=1 passed=1", run.stdout, (run.stdout + run.stderr)[-500:]
        )


if __name__ == "__main__":
    unittest.main()
