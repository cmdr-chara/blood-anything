"""Differential tests for ordering shared references by referent."""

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
pub fn ordered_nested() -> Vec<u8> {
    let z = String::from("z");
    let a = String::from("a");
    let m = String::from("m");
    let mut rows = vec![
        ((0u8, &z), 4u8),
        ((0u8, &a), 2u8),
        ((0u8, &m), 3u8),
    ];
    rows.sort();
    rows.into_iter().map(|(_, tag)| tag).collect()
}

pub fn ordered_equal_payloads() -> Vec<u8> {
    let first = String::from("same");
    let second = String::from("same");
    let mut rows = vec![((0u8, &first), 8u8), ((0u8, &second), 9u8)];
    rows.sort();
    rows.into_iter().map(|(_, tag)| tag).collect()
}

pub fn sort_mutable_refs(rows: &mut Vec<(u8, &mut u64)>) {
    rows.sort();
}
'''

ORACLE = r'''
fn u8s(values: &[u8]) -> String {
    values.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}shared reference ordering\u{22} {{");
    println!("    assert ordered_nested() == [{}]", u8s(&ordered_nested()));
    println!("    assert ordered_equal_payloads() == [{}]", u8s(&ordered_equal_payloads()));
    for (case, msg, key) in [
        (0usize, "ABCDEFG", vec![2usize, 0, 1]),
        (1, "ABCDEFGHI", vec![1, 0, 2]),
        (2, "ABC", vec![0]),
        (3, "ABCDEFGHIJK", vec![3, 1, 0, 2]),
    ] {
        let out = encrypt(msg.to_string(), key.clone());
        let key_text = key.iter().map(|value| format!("{value}u64")).collect::<Vec<_>>().join(", ");
        println!("    assert encrypt({msg:?}, [{key_text}]) == {out:?}");
    }
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
@unittest.skipUnless(REAL_SOURCE.is_file(), "requires the Rust checkout")
class SharedReferenceOrder(unittest.TestCase):
    def test_reference_order_and_real_encrypt_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            real = REAL_SOURCE.read_text()
            real = "\n".join(
                "//" + line[2:] if line.startswith("//!") else line
                for line in real.splitlines()
            )
            source = real + EXTRA
            fixture = root / "reference_order_fixture.rs"
            fixture.write_text(source)
            port = root / "port"
            translated = subprocess.run([*CLI, fixture, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for name in ["encrypt", "ordered_nested", "ordered_equal_payloads"]:
                self.assertIsNone(functions[name]["todo"], (name, functions[name]["todo"]))
            self.assertIsNotNone(functions["sort_mutable_refs"]["todo"])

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
            (port / "reference_test.blood").write_text(oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check.db"), "check", "--json", "--all-errors"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "native.db"), "test", "reference_test.blood", "--engine", "native"],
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
