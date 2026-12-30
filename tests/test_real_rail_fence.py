"""Direct differential test for the real rail-fence encryption path."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "/tmp/ba-clones/Rust"))
REAL_SOURCE = CHECKOUT / "src/ciphers/rail_fence.rs"

CALLER = r'''
pub fn encrypt_caller(text: &str, key: usize) -> String {
    rail_fence_encrypt(text, key)
}

pub fn decrypt_caller(text: &str, key: usize) -> String {
    rail_fence_decrypt(text, key)
}

pub struct Custom;
impl Iterator for Custom {
    type Item = u32;
    fn next(&mut self) -> Option<u32> { None }
    fn zip<U: IntoIterator>(self, _: U) -> std::iter::Zip<Self, U::IntoIter> {
        panic!("custom zip")
    }
}

pub fn custom_zip() -> std::iter::Zip<Custom, std::iter::Take<std::ops::Range<u32>>> {
    Custom.zip((0u32..2).take(2))
}

pub fn first_taken(key: usize) -> Option<usize> {
    zigzag(key).take(4).next()
}

pub fn loop_taken(key: usize, limit: usize) -> Vec<usize> {
    let mut out = vec![];
    for x in zigzag(key).take(limit) {
        out.push(x);
    }
    out
}
'''

ORACLE = r'''
fn main() {
    assert!(std::panic::catch_unwind(custom_zip).is_err());
    println!("namespace baport");
    println!("test \u{22}real rail fence encrypt\u{22} {{");
    for (text, key) in [
        ("attack at once", 2usize),
        ("rust is cool", 3usize),
        ("WE ARE DISCOVERED. FLEE AT ONCE.", 3usize),
        ("abcdef", 2usize),
        ("é🙂a\n", 3usize),
        ("", 3usize),
        ("abc", 1usize),
    ] {
        let direct = rail_fence_encrypt(text, key);
        let caller = encrypt_caller(text, key);
        println!("    assert rail_fence_encrypt({text:?}, {key}) == {direct:?}");
        println!("    assert encrypt_caller({text:?}, {key}) == {caller:?}");
    }
    for (text, key) in [
        ("atc toctaka ne", 2usize),
        ("r cuti olsso", 3usize),
        ("WACEEEDSOIFLEAONCEBESDCREUVRIT.", 3usize),
        ("acebdf", 2usize),
        ("", 3usize),
        ("abc", 1usize),
    ] {
        let direct = rail_fence_decrypt(text, key);
        let caller = decrypt_caller(text, key);
        println!("    assert rail_fence_decrypt({text:?}, {key}) == {direct:?}");
        println!("    assert decrypt_caller({text:?}, {key}) == {caller:?}");
    }
    for (plain, key) in [("é🙂a\nzz", 3usize), ("ASCII", 3usize)] {
        let encrypted = rail_fence_encrypt(plain, key);
        let roundtrip = rail_fence_decrypt(&encrypted, key);
        println!("    assert rail_fence_decrypt({encrypted:?}, {key}) == {roundtrip:?}");
    }
    for (key, limit) in [(2usize, 5usize), (3usize, 8usize), (1usize, 4usize)] {
        match first_taken(key) {
            Some(value) => println!("    assert first_taken({key}) == .Some({value})"),
            None => println!("    assert first_taken({key}) == .None"),
        }
        println!("    assert loop_taken({key}, {limit}) == {:?}", loop_taken(key, limit));
    }
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
@unittest.skipUnless(REAL_SOURCE.is_file(), "requires the Rust checkout")
class RealRailFence(unittest.TestCase):
    def test_real_encrypt_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            real = REAL_SOURCE.read_text()
            fixture = root / "rail_fence_fixture.rs"
            fixture.write_text(real + CALLER)
            port = root / "port"
            translated = subprocess.run([*CLI, fixture, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["zigzag"]["todo"], functions["zigzag"]["todo"])
            self.assertIsNone(
                functions["rail_fence_encrypt"]["todo"],
                functions["rail_fence_encrypt"]["todo"],
            )
            self.assertIsNone(functions["rail_fence_decrypt"]["todo"], functions["rail_fence_decrypt"]["todo"])
            self.assertIsNone(functions["encrypt_caller"]["todo"], functions["encrypt_caller"]["todo"])
            self.assertIsNone(functions["decrypt_caller"]["todo"], functions["decrypt_caller"]["todo"])
            self.assertIsNone(functions["first_taken"]["todo"], functions["first_taken"]["todo"])
            self.assertIsNone(functions["loop_taken"]["todo"], functions["loop_taken"]["todo"])
            self.assertIsNotNone(functions["custom_zip"]["todo"])

            oracle_source = root / "oracle.rs"
            oracle_source.write_text(real + CALLER + ORACLE)
            binary = root / "oracle-bin"
            built = subprocess.run(
                [
                    "rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024",
                    "-C", "overflow-checks=on", oracle_source, "-O", "-o", binary,
                ],
                capture_output=True, text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            oracle = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            (port / "rail_fence_test.blood").write_text(oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check.db"), "check", "--json", "--all-errors"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            report = json.loads(check.stdout)
            self.assertTrue(report["ok"])
            self.assertEqual(report["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "native.db"), "test", "rail_fence_test.blood", "--engine", "native"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
