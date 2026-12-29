"""Bit-exact DefaultHasher witnesses for every fixed-width integer impl."""

import json
import pathlib
import shutil
import subprocess
import tempfile
import unittest

LIB = '''
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

pub fn hash_u8(x: u8) -> u64 { let mut h = DefaultHasher::new(); x.hash(&mut h); h.finish() }
pub fn hash_u16(x: u16) -> u64 { let mut h = DefaultHasher::new(); x.hash(&mut h); h.finish() }
pub fn hash_u32(x: u32) -> u64 { let mut h = DefaultHasher::new(); x.hash(&mut h); h.finish() }
pub fn hash_u64(x: u64) -> u64 { let mut h = DefaultHasher::new(); x.hash(&mut h); h.finish() }
pub fn hash_i8(x: i8) -> u64 { let mut h = DefaultHasher::new(); x.hash(&mut h); h.finish() }
pub fn hash_i16(x: i16) -> u64 { let mut h = DefaultHasher::new(); x.hash(&mut h); h.finish() }
pub fn hash_i32(x: i32) -> u64 { let mut h = DefaultHasher::new(); x.hash(&mut h); h.finish() }
pub fn hash_i64(x: i64) -> u64 { let mut h = DefaultHasher::new(); x.hash(&mut h); h.finish() }
'''

ORACLE = '''
include!("../lib.rs");
fn main() {
    for x in [0u8, 1, 127, 128, 255] { println!("u8:{}:{}", x, hash_u8(x)); }
    for x in [0u16, 1, 255, 256, 32768, 65535] { println!("u16:{}:{}", x, hash_u16(x)); }
    for x in [0u32, 1, 65535, 65536, u32::MAX] { println!("u32:{}:{}", x, hash_u32(x)); }
    for x in [0u64, 1, u32::MAX as u64 + 1, u64::MAX] { println!("u64:{}:{}", x, hash_u64(x)); }
    for x in [0i8, 1, -1, i8::MIN, i8::MAX] { println!("i8:{}:{}", x, hash_i8(x)); }
    for x in [0i16, 1, -1, i16::MIN, i16::MAX] { println!("i16:{}:{}", x, hash_i16(x)); }
    for x in [0i32, 1, -1, i32::MIN, i32::MAX] { println!("i32:{}:{}", x, hash_i32(x)); }
    for x in [0i64, 1, -1, i64::MIN, i64::MAX] { println!("i64:{}:{}", x, hash_i64(x)); }
}
'''


@unittest.skipUnless(shutil.which("blood") and shutil.which("cargo"), "blood and cargo required")
class HashScalarWidths(unittest.TestCase):
    def test_fixed_width_integer_hashes_match_rust(self):
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        crate = tmp / "crate"
        (crate / "src/bin").mkdir(parents=True)
        (crate / "src/lib.rs").write_text(LIB)
        (crate / "src/bin/oracle.rs").write_text(ORACLE)
        (crate / "Cargo.toml").write_text(
            '[package]\nname = "hashscalars"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        oracle = subprocess.run(
            ["cargo", "run", "--quiet", "--release", "--bin", "oracle"],
            cwd=crate, capture_output=True, text=True,
        )
        self.assertEqual(oracle.returncode, 0, oracle.stderr[-500:])

        out = tmp / "out"
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        translated = subprocess.run(
            ["python3", "ba.py", "translate", str(crate / "Cargo.toml"), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True,
        )
        self.assertEqual(translated.returncode, 0, translated.stderr[-500:])
        report = json.loads((out / "translation.json").read_text())
        items = {item["rust"]: item for item in report["functions"]}
        for width in ("u8", "u16", "u32", "u64", "i8", "i16", "i32", "i64"):
            self.assertIsNone(items[f"hash_{width}"]["todo"])

        text = (out / "port.blood").read_text()
        for width in ("u8", "u16", "u32", "u64", "i8", "i16", "i32", "i64"):
            self.assertIn(f"impl BaTrait_std_hash_Hash for {width}", text)

        assertions = []
        for row in oracle.stdout.strip().splitlines():
            width, value, expected = row.split(":")
            assertions.append(f"    assert hash_{width}({value}{width}) == {expected}u64")
        work = tmp / "work"
        work.mkdir()
        shutil.copy(out / "package.blood", work / "package.blood")
        (work / "port.blood").write_text(
            text + '\ntest "scalar hashes" {\n' + "\n".join(assertions) + "\n}\n"
        )
        env = dict(__import__("os").environ)
        env["BLOOD_NO_VERDICT_CACHE"] = "1"
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", str(work / "db"), "port.blood"],
            cwd=work, capture_output=True, text=True, env=env,
        )
        self.assertIn("executed=1 passed=1", run.stdout, (run.stdout + run.stderr)[-600:])


if __name__ == "__main__":
    unittest.main()
