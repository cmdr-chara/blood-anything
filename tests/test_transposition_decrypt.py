"""Direct differential tests for real transposition decrypt and string remove."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "/tmp/ba-clones/Rust"))
REAL_SOURCE = CHECKOUT / "src/ciphers/transposition.rs"

EXTRA = r'''
pub fn remove_value(text: &mut String, at: usize) -> char {
    text.remove(at)
}

fn marked(log: &mut Vec<u8>, value: u8) -> usize {
    log.push(value);
    1usize
}

pub fn remove_effect(text: &mut String, log: &mut Vec<u8>) -> char {
    text.remove(marked(log, 7))
}

pub fn sort_windows(data: &mut [u64], at: usize) {
    let (left, right) = data.split_at_mut(at);
    left.sort_unstable();
    right.sort_unstable();
}

#[derive(Clone)]
pub struct ReverseKey(pub u64);
impl PartialEq for ReverseKey {
    fn eq(&self, other: &Self) -> bool { self.0 == other.0 }
}
impl Eq for ReverseKey {}
impl PartialOrd for ReverseKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for ReverseKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other.0.cmp(&self.0)
    }
}

pub fn sort_custom_windows(data: &mut [ReverseKey], at: usize) {
    let (left, _right) = data.split_at_mut(at);
    left.sort_unstable();
}
'''

ORACLE = r'''
fn u64s(values: &[u64]) -> String {
    values.iter().map(|value| format!("{value}u64")).collect::<Vec<_>>().join(", ")
}
fn usizes(values: &[usize]) -> String {
    values.iter().map(|value| format!("{value}u64")).collect::<Vec<_>>().join(", ")
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}transposition decrypt and string remove\u{22} {{");
    for (case, msg, key) in [
        (0usize, "ABCDEFG", vec![2usize, 0, 1]),
        (1, "ABCDEFGHI", vec![1, 0, 2]),
        (2, "ABC", vec![0]),
        (3, "ABCDEFGHIJK", vec![3, 1, 0, 2]),
        (4, "", vec![2usize, 0, 1]),
    ] {
        let out = decrypt(msg.to_string(), key.clone());
        println!("    assert decrypt({msg:?}, [{}]) == {out:?}", usizes(&key));
    }
    for (case, input, at) in [
        (0usize, String::from("abc"), 0usize),
        (1, String::from("abc"), 2),
        (2, String::from("aé😀z"), 1),
        (3, String::from("aé😀z"), 3),
    ] {
        let mut actual = input.clone();
        let scalar = remove_value(&mut actual, at);
        println!("    let remove{case}: str = {input:?}");
        println!("    assert remove_value(mut remove{case}, {at}u64) == {}u32", scalar as u32);
        println!("    assert remove{case} == {actual:?}");
    }
    let mut effect_text = String::from("abcd");
    let mut effect_log = Vec::new();
    let scalar = remove_effect(&mut effect_text, &mut effect_log);
    println!("    let effecttext: str = {:?}", "abcd");
    println!("    let effectlog: Vec<u8> = []");
    println!("    assert remove_effect(mut effecttext, mut effectlog) == {}u32", scalar as u32);
    println!("    assert effecttext == {effect_text:?}");
    println!("    assert effectlog[0u64] == {}u8", effect_log[0]);
    for (case, input, at) in [
        (0usize, vec![5u64, 1, 4, 2, 6, 3], 2usize),
        (1, vec![3u64, 2, 1], 0),
        (2, vec![3u64, 2, 1], 3),
    ] {
        let mut actual = input.clone();
        sort_windows(&mut actual, at);
        println!("    let sort{case}: Vec<u64> = [{}]", u64s(&input));
        println!("    sort_windows(mut sort{case}[..], {at}u64)");
        for (index, value) in actual.iter().enumerate() {
            println!("    assert sort{case}[{index}] == {value}u64");
        }
    }
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
@unittest.skipUnless(REAL_SOURCE.is_file(), "requires the Rust checkout")
class TranspositionDecrypt(unittest.TestCase):
    def test_real_decrypt_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            real = REAL_SOURCE.read_text()
            real = "\n".join(
                "//" + line[2:] if line.startswith("//!") else line
                for line in real.splitlines()
            )
            source = real + EXTRA
            fixture = root / "transposition_fixture.rs"
            fixture.write_text(source)
            port = root / "port"
            translated = subprocess.run([*CLI, fixture, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for name in ["decrypt", "remove_value", "remove_effect", "sort_windows"]:
                self.assertIsNone(functions[name]["todo"], (name, functions[name]["todo"]))
            self.assertIsNotNone(functions["sort_custom_windows"]["todo"])

            oracle_source = root / "oracle.rs"
            oracle_source.write_text(source + ORACLE)
            binary = root / "oracle-bin"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True, text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            oracle = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            (port / "decrypt_test.blood").write_text(oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check.db"), "check", "--json", "--all-errors"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "native.db"), "test", "decrypt_test.blood", "--engine", "native"],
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
