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
ENV = {**os.environ, "BLOOD_CC": "/usr/bin/clang-19"}


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


VALIDATION_SOURCE = r'''
use std::collections::HashSet;
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error { Bad }
pub fn validate_lowercase(chars: &HashSet<char>) -> Result<u64, Error> {
    for &c in chars {
        if !c.is_lowercase() {
            return Err(Error::Bad);
        }
    }
    Ok(chars.len() as u64)
}
pub fn lowercase_probe(n: i32) -> i32 {
    let chars: HashSet<char> = if n % 3 == 0 {
        ['a', 'b', 'c'].into_iter().collect()
    } else if n % 3 == 1 {
        ['a', 'B', 'c'].into_iter().collect()
    } else {
        ['A', 'B'].into_iter().collect()
    };
    if validate_lowercase(&chars).is_ok() { chars.len() as i32 } else { -1 }
}
pub fn validate_small(xs: &HashSet<u64>) -> Result<u64, Error> {
    for &x in xs {
        if x > 5 {
            return Err(Error::Bad);
        }
    }
    Ok(xs.len() as u64)
}
pub fn small_probe(n: i32) -> i32 {
    let xs: HashSet<u64> = if n % 3 == 0 {
        [1u64, 2, 3].into_iter().collect()
    } else if n % 3 == 1 {
        [1u64, 9, 3].into_iter().collect()
    } else {
        [7u64, 9].into_iter().collect()
    };
    if validate_small(&xs).is_ok() { xs.len() as i32 } else { -1 }
}
pub fn dependent_error(chars: &HashSet<char>) -> Result<(), char> {
    for &c in chars {
        if !c.is_lowercase() {
            return Err(c);
        }
    }
    Ok(())
}
fn effectful(c: char) -> bool { if c == 'x' { panic!("effect") } else { c.is_lowercase() } }
pub fn effectful_condition(chars: &HashSet<char>) -> Result<u64, Error> {
    for &c in chars {
        if !effectful(c) {
            return Err(Error::Bad);
        }
    }
    Ok(chars.len() as u64)
}
pub fn accumulate(xs: &HashSet<u64>) -> u64 {
    let mut total = 0u64;
    for &x in xs {
        total += x;
    }
    total
}
'''

REAL_LIPOGRAM_SOURCE = r'''
#[path="/home/ubuntu/repos/clones/Rust/src/string/lipogram.rs"]
mod lipogram;
pub use lipogram::is_lipogram;
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class HashValidation(unittest.TestCase):
    def translate(self, text, root, *extra):
        source = root / "input.rs"
        source.write_text(text)
        port = root / "port"
        result = subprocess.run(
            [*CLI, source, port, *extra], capture_output=True, text=True, env=ENV
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return json.loads((port / "translation.json").read_text()), port

    def test_order_free_validation_differential_and_negatives(self):
        with tempfile.TemporaryDirectory() as temporary:
            report, port = self.translate(
                VALIDATION_SOURCE, Path(temporary), "--verify", "--edges"
            )
            self.assertCountEqual(report["verified_symbols"], ["lowercase_probe", "small_probe"])
            self.assertEqual(report["verified_samples"], 64)
            functions = {item["rust"]: item for item in report["functions"]}
            for name in ("validate_lowercase", "validate_small"):
                self.assertIsNone(functions[name]["todo"], functions[name])
            self.assertEqual(functions["dependent_error"]["todo"], "hash iteration order")
            self.assertEqual(functions["effectful_condition"]["todo"], "hash iteration order")
            self.assertEqual(functions["accumulate"]["todo"], "hash iteration order")

            direct = port / "direct_test.blood"
            direct.write_text('''test "hash validation direct" {
    let ok: Set<u32> = [97u32, 98u32]
    let okv = baport.validate_lowercase(ok) catch { _ => 0u64 }
    assert okv == 2u64
    let bad: Set<u32> = [97u32, 66u32]
    let badv = baport.validate_lowercase(bad) catch { _ => 999u64 }
    assert badv == 999u64
    let small: Set<u64> = [1u64, 2u64]
    let smallv = baport.validate_small(small) catch { _ => 0u64 }
    assert smallv == 2u64
    let large: Set<u64> = [7u64, 9u64]
    let largev = baport.validate_small(large) catch { _ => 999u64 }
    assert largev == 999u64
}
''')
            native = subprocess.run(
                [
                    "blood", "test", "--engine", "native",
                    "--db", Path(temporary) / "direct.db", direct,
                ],
                cwd=port,
                capture_output=True,
                text=True,
                env={**ENV, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1", native.stdout)

    def test_real_lipogram_oracle_check_and_native(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            report, port = self.translate(REAL_LIPOGRAM_SOURCE, root)
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["lipogram::compute_missing"]["todo"])
            self.assertIsNone(functions["lipogram::is_lipogram"]["todo"])
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                capture_output=True,
                text=True,
                env=ENV,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

            oracle = root / "oracle.rs"
            oracle.write_text(REAL_LIPOGRAM_SOURCE + r'''
use std::collections::HashSet;
fn main() {
    let empty = HashSet::new();
    println!("{:?}", is_lipogram("The quick brown fox jumps over the lazy dog", &empty));
    println!("{:?}", is_lipogram("The quick brown fox jumped over the lazy dog", &HashSet::from(['s'])));
    println!("{:?}", is_lipogram("abc", &HashSet::from(['S'])));
    println!("{:?}", is_lipogram("abc1", &empty));
}
''')
            binary = root / "oracle-bin"
            build = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(build.returncode, 0, build.stderr)
            rust = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(rust.returncode, 0, rust.stderr)
            self.assertEqual(
                rust.stdout.splitlines(),
                [
                    "Ok(true)",
                    "Ok(true)",
                    "Err(NonLowercaseMissingChar)",
                    "Err(NonAlphabeticCharacter)",
                ],
            )

            direct = port / "lipogram_test.blood"
            direct.write_text('''test "real lipogram validation" {
    let empty: Set<u32> = []
    let perfect = baport.is_lipogram("The quick brown fox jumps over the lazy dog", empty) catch { _ => false }
    assert perfect
    let missing_s: Set<u32> = [115u32]
    let lipogram = baport.is_lipogram("The quick brown fox jumped over the lazy dog", missing_s) catch { _ => false }
    assert lipogram
    let uppercase: Set<u32> = [83u32]
    let upper_error = try { baport.is_lipogram("abc", uppercase)?; false } catch {
        baport.BaError0 { value: .NonLowercaseMissingChar } => true, _ => false
    }
    assert upper_error
    let invalid = try { baport.is_lipogram("abc1", empty)?; false } catch {
        baport.BaError0 { value: .NonAlphabeticCharacter } => true, _ => false
    }
    assert invalid
}
''')
            native = subprocess.run(
                [
                    "blood", "test", "--engine", "native",
                    "--db", root / "lipogram.db", direct,
                ],
                cwd=port,
                capture_output=True,
                text=True,
                env={**ENV, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1", native.stdout)
