"""Native-endian integer hash writes on a big-endian rustc target."""

import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

TARGET = "powerpc64-unknown-linux-gnu"

LIB = '''
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

pub fn hash_u16(x: u16) -> u64 { let mut h = DefaultHasher::new(); x.hash(&mut h); h.finish() }
pub fn hash_u32(x: u32) -> u64 { let mut h = DefaultHasher::new(); x.hash(&mut h); h.finish() }
pub fn hash_u64(x: u64) -> u64 { let mut h = DefaultHasher::new(); x.hash(&mut h); h.finish() }
'''

ORACLE = '''
use std::collections::hash_map::DefaultHasher;
use std::hash::Hasher;
fn main() {
    for x in [0u16, 1, 0x1234, u16::MAX] {
        let mut h = DefaultHasher::new();
        h.write(&x.to_be_bytes());
        println!("u16:{}:{}", x, h.finish());
    }
    for x in [0u32, 1, 0x12345678, u32::MAX] {
        let mut h = DefaultHasher::new();
        h.write(&x.to_be_bytes());
        println!("u32:{}:{}", x, h.finish());
    }
    for x in [0u64, 1, 0x123456789abcdef0, u64::MAX] {
        let mut h = DefaultHasher::new();
        h.write(&x.to_be_bytes());
        println!("u64:{}:{}", x, h.finish());
    }
}
'''


def target_installed():
    if not shutil.which("rustup"):
        return False
    out = subprocess.run(
        ["rustup", "target", "list", "--toolchain", "nightly-2026-10-01", "--installed"],
        capture_output=True, text=True,
    )
    return TARGET in out.stdout.splitlines()


@unittest.skipUnless(shutil.which("blood") and shutil.which("cargo"), "blood and cargo required")
@unittest.skipUnless(target_installed(), f"rustc target {TARGET} required")
class HashBigEndianTarget(unittest.TestCase):
    def test_default_hasher_integer_writes_match_big_endian_rust(self):
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        crate = tmp / "crate"
        (crate / "src").mkdir(parents=True)
        (crate / "src/lib.rs").write_text(LIB)
        (crate / "Cargo.toml").write_text(
            '[package]\nname = "behash"\nversion = "0.1.0"\nedition = "2024"\n'
        )
        oracle_src = tmp / "oracle.rs"
        oracle_src.write_text(ORACLE)
        oracle_bin = tmp / "oracle"
        built = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "rustc", "--edition=2024", str(oracle_src), "-O", "-o", str(oracle_bin)],
            capture_output=True, text=True,
        )
        self.assertEqual(built.returncode, 0, built.stderr[-500:])
        oracle = subprocess.run([str(oracle_bin)], capture_output=True, text=True)
        self.assertEqual(oracle.returncode, 0, oracle.stderr[-500:])

        out = tmp / "out"
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        env = dict(os.environ, CARGO_BUILD_TARGET=TARGET)
        translated = subprocess.run(
            ["python3", "ba.py", "translate", str(crate / "Cargo.toml"), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True, env=env,
        )
        self.assertEqual(translated.returncode, 0, translated.stderr[-500:])
        report = json.loads((out / "translation.json").read_text())
        self.assertEqual(report["blocked"], 0)
        text = (out / "port.blood").read_text()
        self.assertIn("priv fn baSipNativeBigEndian() -> bool { true }", text)

        assertions = []
        for row in oracle.stdout.strip().splitlines():
            width, value, expected = row.split(":")
            assertions.append(f"    assert hash_{width}({value}{width}) == {expected}u64")
        work = tmp / "work"
        work.mkdir()
        shutil.copy(out / "package.blood", work / "package.blood")
        (work / "port.blood").write_text(
            text + '\ntest "big endian hashes" {\n' + "\n".join(assertions) + "\n}\n"
        )
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", str(work / "db"), "port.blood"],
            cwd=work, capture_output=True, text=True, env=env,
        )
        self.assertIn("executed=1 passed=1", run.stdout, (run.stdout + run.stderr)[-600:])


if __name__ == "__main__":
    unittest.main()
