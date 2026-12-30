"""Direct differential tests for primitive slice repetition in mutable zips."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "/tmp/ba-clones/Rust"))
AES_SOURCE = CHECKOUT / "src/ciphers/aes.rs"

SOURCE = r'''
pub fn xor_blocks(data: &mut [u8], round_key: &[u8]) {
    let num_blocks = data.len() / 16;
    data.iter_mut()
        .zip(round_key.repeat(num_blocks))
        .for_each(|(s, k)| *s ^= k);
}

pub fn repeat_values(input: &[u16], n: usize) -> Vec<u16> {
    input.repeat(n)
}

fn source<'a>(log: &mut Vec<u8>, input: &'a [u8]) -> &'a [u8] {
    log.push(1);
    input
}

fn count(log: &mut Vec<u8>) -> usize {
    log.push(2);
    3
}

pub fn repeat_effect(input: &[u8], log: &mut Vec<u8>) -> Vec<u8> {
    source(log, input).repeat(count(log))
}

pub fn zip_owned(data: &mut [u16], values: Vec<u16>) {
    data.iter_mut().zip(values).for_each(|(s, k)| *s += k);
}

#[derive(Clone, Copy)]
pub struct Key(pub u64);

pub fn repeat_keys(input: &[Key], n: usize) -> Vec<Key> {
    input.repeat(n)
}

pub fn zip_keys(data: &mut [u16], values: Vec<Key>) {
    data.iter_mut().zip(values).for_each(|(s, k)| *s += k.0 as u16);
}
'''

ORACLE = r'''
fn u8s(values: &[u8]) -> String {
    values.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}
fn u16s(values: &[u16]) -> String {
    values.iter().map(|value| format!("{value}u16")).collect::<Vec<_>>().join(", ")
}
fn emit_vec_asserts(name: &str, values: &[u16]) {
    println!("    assert {name}.len() == {}u64", values.len());
    for (index, value) in values.iter().enumerate() {
        println!("    assert {name}[{index}u64] == {value}u16");
    }
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}primitive slice repeat and owned vector zip\u{22} {{");
    for (case, input, count) in [
        (0usize, vec![7u16, 9, 513], 3usize),
        (1, vec![11u16], 0),
        (2, vec![], usize::MAX),
        (3, vec![u16::MAX, 0], 2),
    ] {
        let out = repeat_values(&input, count);
        println!("    let repeat{case}: Vec<u16> = repeat_values([{}], {count}u64)", u16s(&input));
        emit_vec_asserts(&format!("repeat{case}"), &out);
    }
    let input = vec![4u8, 5];
    let mut log = Vec::new();
    let out = repeat_effect(&input, &mut log);
    println!("    let effectlog: Vec<u8> = []");
    println!("    let effectout: Vec<u8> = repeat_effect([{}], mut effectlog)", u8s(&input));
    println!("    assert effectlog.len() == {}u64", log.len());
    for (index, value) in log.iter().enumerate() {
        println!("    assert effectlog[{index}u64] == {value}u8");
    }
    println!("    assert effectout.len() == {}u64", out.len());
    for (index, value) in out.iter().enumerate() {
        println!("    assert effectout[{index}u64] == {value}u8");
    }
    for (case, input, values) in [
        (0usize, vec![1u16, 2, 3], vec![10u16, 20]),
        (1, vec![1u16, 2], vec![10u16, 20, 30]),
        (2, vec![], vec![10u16]),
    ] {
        let mut actual = input.clone();
        zip_owned(&mut actual, values.clone());
        println!("    let zip{case}: Vec<u16> = [{}]", u16s(&input));
        println!("    zip_owned(mut zip{case}, [{}])", u16s(&values));
        println!("    assert zip{case}.len() == {}u64", actual.len());
        for (index, value) in actual.iter().enumerate() {
            println!("    assert zip{case}[{index}u64] == {value}u16");
        }
    }
    let key = (0u8..16).collect::<Vec<_>>();
    for (case, size) in [(0usize, 32usize), (1, 20), (2, 15)] {
        let input = (0..size).map(|index| (index * 3 + 1) as u8).collect::<Vec<_>>();
        let mut actual = input.clone();
        xor_blocks(&mut actual, &key);
        println!("    let xor{case}: Vec<u8> = [{}]", u8s(&input));
        println!("    xor_blocks(mut xor{case}, [{}])", u8s(&key));
        println!("    assert xor{case}.len() == {}u64", actual.len());
        for (index, value) in actual.iter().enumerate() {
            println!("    assert xor{case}[{index}u64] == {value}u8");
        }
    }
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class SliceRepeatZip(unittest.TestCase):
    def translate(self, source_text, target):
        source = target.parent / "input.rs"
        source.write_text(source_text)
        result = subprocess.run([*CLI, source, target], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return source

    def check_and_native(self, root, port, test_name):
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            ["blood", "--db", str(root / "check.db"), "check", "--json", "--all-errors"],
            cwd=port, env=env, capture_output=True, text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
        native = subprocess.run(
            ["blood", "--db", str(root / "native.db"), "test", test_name, "--engine", "native"],
            cwd=port, env=env, capture_output=True, text=True,
        )
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)

    def test_repeat_zip_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            source = self.translate(SOURCE, port)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for name in ["xor_blocks", "repeat_values", "repeat_effect", "zip_owned"]:
                self.assertIsNone(functions[name]["todo"], (name, functions[name]["todo"]))
            self.assertEqual(functions["repeat_keys"]["todo"], "slice repeat element")
            self.assertIsNotNone(functions["zip_keys"]["todo"])

            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE)
            binary = root / "oracle-bin"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True, text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            oracle = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            (port / "repeat_zip_test.blood").write_text(oracle.stdout)
            self.check_and_native(root, port, "repeat_zip_test.blood")

    def test_repeat_overflow_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            self.translate(SOURCE, port)
            oracle = root / "overflow.rs"
            oracle.write_text(SOURCE + r"""
fn main() {
    let max = usize::MAX;
    assert!(std::panic::catch_unwind(|| repeat_values(&[1, 2], max)).is_err());
    assert!(std::panic::catch_unwind(|| repeat_values(&[1], max / 2)).is_err());
    println!("{max}");
}
""")
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle, "-o", root / "oracle"],
                check=True,
            )
            result = subprocess.run([root / "oracle"], text=True, capture_output=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            limit = int(result.stdout)
            (port / "overflow_test.blood").write_text(f"""namespace baport
test "element count overflow" {{
    let values = repeat_values([1u16, 2u16], {limit}u64)
}}
test "capacity exceeds isize max bytes" {{
    let values = repeat_values([1u16], {limit // 2}u64)
}}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.check_output(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port, env=env, text=True,
            )
            report = json.loads(check)
            self.assertTrue(report["ok"])
            self.assertEqual(report["diagnostics"], [])
            result = subprocess.run(
                ["blood", "test", "overflow_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, text=True, capture_output=True,
            )
            output = result.stdout + result.stderr
            self.assertNotEqual(result.returncode, 0, output)
            self.assertEqual(output.count("blood trap: assertion_failed in baport:baport.repeat_values"), 2, output)
            self.assertIn("picked=2 executed=2 passed=0 failed=2 skipped=0 refused=0", output)

    @unittest.skipUnless(AES_SOURCE.is_file(), "requires the Rust checkout")
    def test_real_aes_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            result = subprocess.run([*CLI, AES_SOURCE, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for name in ["aes_encrypt", "aes_decrypt", "add_round_key"]:
                self.assertIsNone(functions[name]["todo"], (name, functions[name]["todo"]))

            body = (AES_SOURCE.read_text() + r'''
fn u8s(values: &[u8]) -> String {
    values.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}
fn emit_vec_asserts(name: &str, values: &[u8]) {
    println!("    assert {name}.len() == {}u64", values.len());
    for (index, value) in values.iter().enumerate() {
        println!("    assert {name}[{index}u64] == {value}u8");
    }
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}real aes encrypt decrypt\u{22} {{");
    let plain128 = [
        0x00u8, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77,
        0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff,
    ];
    let keys = [
        AesKey::AesKey128([0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15]),
        AesKey::AesKey192([0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23]),
        AesKey::AesKey256([0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31]),
    ];
    for (case, key) in keys.into_iter().enumerate() {
        let key_values = match &key {
            AesKey::AesKey128(values) => values.as_slice().to_vec(),
            AesKey::AesKey192(values) => values.as_slice().to_vec(),
            AesKey::AesKey256(values) => values.as_slice().to_vec(),
        };
        let variant = match &key { AesKey::AesKey128(_) => 128, AesKey::AesKey192(_) => 192, AesKey::AesKey256(_) => 256 };
        let encrypted = aes_encrypt(&plain128, key);
        println!("    let cipher{case}: Vec<u8> = aes_encrypt([{}], AesKey.AesKey{variant} {{ field0: [{}] }})", u8s(&plain128), u8s(&key_values));
        emit_vec_asserts(&format!("cipher{case}"), &encrypted);
        let decrypt_key = match variant {
            128 => AesKey::AesKey128([0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15]),
            192 => AesKey::AesKey192([0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23]),
            _ => AesKey::AesKey256([0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31]),
        };
        let decrypted = aes_decrypt(&encrypted, decrypt_key);
        println!("    let plain{case}: Vec<u8> = aes_decrypt(cipher{case}, AesKey.AesKey{variant} {{ field0: [{}] }})", u8s(&key_values));
        emit_vec_asserts(&format!("plain{case}"), &decrypted);
    }
    let long_plain = (0u8..37).map(|value| value.wrapping_mul(7).wrapping_add(3)).collect::<Vec<_>>();
    let key = AesKey::AesKey128([15,14,13,12,11,10,9,8,7,6,5,4,3,2,1,0]);
    let encrypted = aes_encrypt(&long_plain, key);
    println!("    let longcipher: Vec<u8> = aes_encrypt([{}], AesKey.AesKey128 {{ field0: [{}] }})", u8s(&long_plain), u8s(&[15,14,13,12,11,10,9,8,7,6,5,4,3,2,1,0]));
    emit_vec_asserts("longcipher", &encrypted);
    let decrypted = aes_decrypt(&encrypted, AesKey::AesKey128([15,14,13,12,11,10,9,8,7,6,5,4,3,2,1,0]));
    println!("    let longplain: Vec<u8> = aes_decrypt(longcipher, AesKey.AesKey128 {{ field0: [{}] }})", u8s(&[15,14,13,12,11,10,9,8,7,6,5,4,3,2,1,0]));
    emit_vec_asserts("longplain", &decrypted);
    println!("}}");
}
''')
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(body)
            binary = root / "oracle-bin"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True, text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            oracle = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            (port / "aes_test.blood").write_text(oracle.stdout)
            self.check_and_native(root, port, "aes_test.blood")


if __name__ == "__main__":
    unittest.main()
