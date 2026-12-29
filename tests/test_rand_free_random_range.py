"""Differential coverage for free rand::random_range and skip_list::random_value."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_quicksort3_rand_range import ALGORITHMS, blood_check, blood_test, translate

FREE_PROBE = r'''
use rand::random_range;

pub fn free_usize() -> usize {
    random_range(1usize..10usize)
}

pub fn free_u32() -> u32 {
    random_range(10u32..20u32)
}

pub fn free_u64() -> u64 {
    random_range(10u64..20u64)
}

pub fn free_inclusive() -> usize {
    random_range(1usize..=4usize)
}

pub fn free_reused_inclusive() -> usize {
    let range = 1usize..=4;
    random_range(range)
}

pub fn free_signed() -> i32 {
    random_range(0i32..5i32)
}
'''

ORACLE = r'''
use rand::RngExt;
use std::convert::Infallible;

struct Lcg(u64, u64);
impl rand::TryRng for Lcg {
    type Error = Infallible;
    fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
        let s = self.0;
        self.0 = s.wrapping_mul(1103515245).wrapping_add(12345);
        self.1 += 1;
        Ok(s as u32)
    }
    fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
        let lo = u64::from(self.try_next_u32()?);
        let hi = u64::from(self.try_next_u32()?);
        Ok((hi << 32) | lo)
    }
    fn try_fill_bytes(&mut self, dst: &mut [u8]) -> Result<(), Self::Error> {
        for chunk in dst.chunks_mut(4) {
            let bytes = self.try_next_u32()?.to_le_bytes();
            chunk.copy_from_slice(&bytes[..chunk.len()]);
        }
        Ok(())
    }
}

fn random_value(max: usize, rng: &mut Lcg) -> usize {
    let mut v = 1usize;
    loop {
        if rng.random_range(1usize..10usize) > 5 && v < max {
            v += 1;
        } else {
            break;
        }
    }
    v
}

fn main() {
    let mut rng = Lcg(3900000000, 0);
    let a = rng.random_range(1usize..10usize);
    let b = rng.random_range(10u32..20u32);
    let c = rng.random_range(10u64..20u64);
    let d = rng.random_range(1usize..=4usize);
    println!("specialized {a} {b} {c} {d} draws={}", rng.1);

    let mut rng = Lcg(3900000000, 0);
    let v8 = random_value(8, &mut rng);
    println!("value8 {v8} draws={}", rng.1);

    let mut rng = Lcg(3900000000, 0);
    let v3 = random_value(3, &mut rng);
    println!("value3 {v3} draws={}", rng.1);
}
'''

LCG_LAYER = '''
service RandAudit { fn draws() -> u64; }

layer LcgRandom: BaRandom, RandAudit {
    let state: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(3900000000u64)
    let count: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn next_u32() -> u32 {
        let s = state.load(.Acquire)
        state.store((s * 1103515245u64 + 12345u64) % 4294967296u64, .Release)
        count.fetch_add(1u64, .AcqRel)
        s.to_u32()
    }
    fn draws() -> u64 { count.load(.Acquire) }
}
'''


def write_oracle(root):
    crate = root / "oracle"
    (crate / "src").mkdir(parents=True)
    (crate / "Cargo.toml").write_text(
        '[package]\nname="range-oracle"\nversion="0.1.0"\nedition="2021"\n'
        '[dependencies]\nrand="=0.10.5"\n'
    )
    (crate / "src/main.rs").write_text(ORACLE)
    built = subprocess.run(
        ["cargo", "build", "--offline", "--quiet"],
        cwd=crate,
        capture_output=True,
        text=True,
        env=dict(os.environ, CARGO_NET_OFFLINE="true"),
        timeout=300,
    )
    if built.returncode != 0:
        raise AssertionError(built.stdout + built.stderr)
    output = subprocess.check_output([crate / "target/debug/range-oracle"], text=True)
    rows = {}
    for line in output.splitlines():
        parts = line.replace("draws=", "").split()
        rows[parts[0]] = [int(value) for value in parts[1:]]
    return rows


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("cargo") and (ALGORITHMS / "Cargo.toml").exists(),
    "blood/cargo/pinned TheAlgorithms clone missing",
)
class RandFreeRandomRange(unittest.TestCase):
    def test_free_specializations_match_scripted_rust_sampler(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "probe"
            (probe / "src").mkdir(parents=True)
            (probe / "Cargo.toml").write_text(
                '[package]\nname="freeprobe"\nversion="0.1.0"\nedition="2021"\n'
                '[lib]\npath="src/lib.rs"\n[dependencies]\nrand="=0.10.5"\n'
            )
            (probe / "src/lib.rs").write_text(FREE_PROBE)
            out = root / "port"
            report = translate(probe / "Cargo.toml", out)
            todos = {item["rust"]: item.get("todo") for item in report["functions"]}
            for name in ["free_usize", "free_u32", "free_u64", "free_inclusive"]:
                self.assertIsNone(todos[name], todos[name])
            self.assertIsNotNone(todos["free_reused_inclusive"])
            self.assertIsNotNone(todos["free_signed"])

            oracle = write_oracle(root)
            self.assertEqual(oracle["specialized"], [9, 16, 18, 1, 5])
            self.assertEqual(oracle["value8"], [5, 5])
            self.assertEqual(oracle["value3"], [3, 3])

            test = out / "free_range_test.blood"
            test.write_text(f'''namespace baport
{LCG_LAYER}
test "free random_range specializations exact" {{
    provide {{ LcgRandom }} {{
        assert free_usize() == {oracle["specialized"][0]}u64
        assert free_u32() == {oracle["specialized"][1]}u32
        assert free_u64() == {oracle["specialized"][2]}u64
        assert free_inclusive() == {oracle["specialized"][3]}u64
        assert RandAudit.draws() == {oracle["specialized"][4]}u64
    }}
}}
''')
            self.assertEqual(blood_check(out, root / "check-db")["diagnostics"], [])
            run = blood_test(out, root / "test-db", test.name)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("executed=1 passed=1", run.stdout)

    def test_thealgorithms_random_value_exact_draws(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            out = root / "algorithms-port"
            report = translate(ALGORITHMS / "Cargo.toml", out)
            todos = {item["rust"]: item.get("todo") for item in report["functions"]}
            self.assertIsNone(todos["data_structures::skip_list::random_value"], todos["data_structures::skip_list::random_value"])
            oracle = write_oracle(root)

            test = out / "random_value_test.blood"
            test.write_text(f'''namespace baport
{LCG_LAYER}
test "skip list random_value exact stream" {{
    provide {{ LcgRandom }} {{
        assert random_value(8u64) == {oracle["value8"][0]}u64
        assert RandAudit.draws() == {oracle["value8"][1]}u64
    }}
    provide {{ LcgRandom }} {{
        assert random_value(3u64) == {oracle["value3"][0]}u64
        assert RandAudit.draws() == {oracle["value3"][1]}u64
    }}
}}
''')
            self.assertEqual(blood_check(out, root / "check-db")["diagnostics"], [])
            run = blood_test(out, root / "test-db", test.name)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("executed=1 passed=1", run.stdout)


if __name__ == "__main__":
    unittest.main()
