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
IMAGEPROC = Path(os.environ.get("BA_IMAGEPROC_CHECKOUT", ROOT.parent / "clones/imageproc"))

WITNESSES = r'''
priv struct BitsSource { start: u64, end: u64 }
priv struct BitsCursor { current: u64, end: u64 }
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
    for (case, start) in [(0u64, 0u64), (1, 1), (2, 2)] {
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
    for end in [0, 63, 65] {
        assert!(std::panic::catch_unwind(|| Bits64::new(BitsSource { start: 0, end })).is_err());
    }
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
        bits = (checkout / "src/image_hash/bits.rs").read_text().split("#[cfg(test)]", 1)[0]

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
                "pub fn image_hash__bits__Bits64_new<BaImpl0_IntoIter: BaTrait_std_iter_Iterator<bool> + std.Storable, BaImpl0: BaTrait_std_iter_IntoIterator<bool, BaImpl0_IntoIter>>",
                generated,
            )

            oracle_crate = root / "oracle"
            (oracle_crate / "src").mkdir(parents=True)
            (oracle_crate / "Cargo.toml").write_text(
                '[package]\nname="bitsoracle"\nversion="0.1.0"\nedition="2021"\n'
            )
            (oracle_crate / "src/main.rs").write_text(bits.replace("pub(super) struct", "struct") + "\n" + ORACLE_RS)
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=oracle_crate,
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            (port / "bits64_test.blood").write_text("namespace baport\n" + WITNESSES + oracle.stdout.split("namespace baport\n", 1)[1])
            (port / "bits64_negative.blood").write_text("namespace baport\n" + "".join(
                f"""
test "reject {end} bits" {{
    let bits = image_hash__bits__Bits64_new<BitsCursor, BitsSource>(BitsSource {{ start: 0, end: {end} }})
    assert bits.field0 == bits.field0
}}
""" for end in (0, 63, 65)))

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertTrue(json.loads(check.stdout)["ok"])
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
            negative = subprocess.run(
                ["blood", "test", "bits64_negative.blood", "--engine", "native", "--db", root / "negative.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            traps = negative.stdout + negative.stderr
            self.assertEqual(negative.returncode, 1, traps)
            self.assertIn("picked=3 executed=3 passed=0 failed=3 skipped=0 refused=0", traps)
            for end, method in ((0, "new"), (63, "new"), (65, "set_bit_at")):
                self.assertRegex(
                    traps,
                    rf"reject {end} bits[^\n]*\n[^\n]*assertion_failed in \S*image_hash__bits__Bits64_{method}\b",
                )


if __name__ == "__main__":
    unittest.main()
