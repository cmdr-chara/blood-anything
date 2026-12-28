"""Direct Rust/Blood comparison for imageproc Bits64::new."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
IMAGEPROC = Path(os.environ.get("BA_IMAGEPROC_CHECKOUT", Path.home() / "repos/clones/imageproc"))

BITS64_SOURCE = '''#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Bits64(u64);

impl Bits64 {
    const N: usize = 64;

    pub fn new(v: impl IntoIterator<Item = bool>) -> Self {
        let mut bits = Self::zeros();
        let mut n = 0;
        for bit in v {
            if bit {
                bits.set_bit_at(n);
            } else {
                bits.unset_bit_at(n);
            };
            n += 1;
        }
        assert_eq!(n, Self::N);
        bits
    }
    pub fn zeros() -> Self {
        Self(0)
    }
    #[allow(dead_code)]
    pub fn to_bitarray(self) -> [bool; Self::N] {
        let mut bits = [false; Self::N];
        for (n, bit) in bits.iter_mut().enumerate() {
            *bit = self.bit_at(n)
        }
        bits
    }
    pub fn hamming_distance(self, other: Bits64) -> u32 {
        self.xor(other).0.count_ones()
    }
    fn xor(self, other: Self) -> Self {
        Self(self.0 ^ other.0)
    }
    fn bit_at(self, n: usize) -> bool {
        assert!(n < Self::N);
        let bit = self.0 & (1 << n);
        bit != 0
    }
    fn set_bit_at(&mut self, n: usize) {
        assert!(n < Self::N);
        self.0 |= 1 << n;
    }
    fn unset_bit_at(&mut self, n: usize) {
        assert!(n < Self::N);
        self.0 &= !(1 << n);
    }
}'''

WITNESSES = r'''
struct BitsSource { start: u64, end: u64 }
struct BitsCursor { current: u64, end: u64 }
impl BaTrait_std_iter_Iterator<bool> for BitsCursor {}
impl BaTrait_std_iter_IntoIterator<bool, BitsCursor> for BitsSource {
    fn into_iter(move arg0: Self) -> BitsCursor {
        BitsCursor { current: arg0.start, end: arg0.end }
    }
    fn into_iter_next(mut arg0: BitsCursor) -> Option<bool> {
        if arg0.current >= arg0.end { return .None }
        let n = arg0.current
        arg0.current += 1
        .Some((n % 3) != 0)
    }
}
'''

ORACLE_RS = r'''
struct BitsSource { start: u64, end: u64 }
struct BitsCursor { current: u64, end: u64 }
impl IntoIterator for BitsSource {
    type Item = bool;
    type IntoIter = BitsCursor;
    fn into_iter(self) -> BitsCursor {
        BitsCursor { current: self.start, end: self.end }
    }
}
impl Iterator for BitsCursor {
    type Item = bool;
    fn next(&mut self) -> Option<bool> {
        if self.current >= self.end { return None; }
        let n = self.current;
        self.current += 1;
        Some(n % 3 != 0)
    }
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}imageproc bits64 new\u{22} {{");
    for (case, start) in [(0u64, 0u64), (1, 1), (2, 3)] {
        let end = start + 64;
        let bits = Bits64::new(BitsSource { start, end });
        println!("    let bits{case} = image_hash__bits__Bits64_new<BitsCursor, BitsSource>(BitsSource {{ start: {start}u64, end: {end}u64 }})");
        println!("    assert bits{case}.field0 == {}u64", bits.0);
        for index in 0..64u64 {
            println!(
                "    assert image_hash__bits__Bits64_bit_at(bits{case}, {index}u64) == {}",
                bits.bit_at(index as usize)
            );
        }
    }
    println!("}}");
}
'''


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
        and (IMAGEPROC / "Cargo.toml").is_file()
    )


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and imageproc checkout")
class ImageprocBits64New(unittest.TestCase):
    def test_bits64_new_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        bits = (checkout / "src/image_hash/bits.rs").read_text()
        self.assertIn(BITS64_SOURCE, bits)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["image_hash__bits__Bits64_new"]["todo"], items["image_hash__bits__Bits64_new"]["todo"])
            generated = (port / "port.blood").read_text()
            self.assertIn(
                "pub fn image_hash__bits__Bits64_new<BaImpl0_IntoIter: BaTrait_std_iter_Iterator<bool>, BaImpl0: BaTrait_std_iter_IntoIterator<bool, BaImpl0_IntoIter>>",
                generated,
            )

            oracle_crate = root / "oracle"
            (oracle_crate / "src").mkdir(parents=True)
            (oracle_crate / "Cargo.toml").write_text(
                '[package]\nname="bitsoracle"\nversion="0.1.0"\nedition="2021"\n'
            )
            (oracle_crate / "src/main.rs").write_text(BITS64_SOURCE.replace("pub(super) struct", "struct") + "\n" + ORACLE_RS)
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=oracle_crate,
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            (port / "bits64_test.blood").write_text("namespace baport\n" + WITNESSES + oracle.stdout.split("namespace baport\n", 1)[1])

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "bits64_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
