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
RUST_CRATE = Path("/home/ubuntu/repos/clones/Rust/Cargo.toml")


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class VecDrainMove(unittest.TestCase):
    def translate(self, text, root, verify=False):
        source = root / "input.rs"
        source.write_text(text)
        port = root / "port"
        command = [*CLI, source, port]
        if verify:
            command += ["--verify", "--edges"]
        result = subprocess.run(command, capture_output=True, text=True, env=ENV)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return json.loads((port / "translation.json").read_text()), port

    def test_full_drain_moves_noncopy_values_in_order(self):
        with tempfile.TemporaryDirectory() as temporary:
            report, port = self.translate(r"""
use std::collections::LinkedList;
pub struct Token(u64);
pub fn move_tokens(n: i32) -> i32 {
    let mut v: Vec<Token> = Vec::new();
    v.push(Token((n as u64) % 7));
    v.push(Token(2));
    v.push(Token(2));
    let mut total = 0u64;
    for token in v.drain(..) {
        total = total * 10 + token.0;
    }
    (total + v.len() as u64) as i32
}
pub fn early_exit(n: i32) -> i32 {
    let mut v: Vec<Token> = Vec::new();
    v.push(Token((n as u64) % 7));
    v.push(Token(2));
    for token in v.drain(..) {
        if token.0 % 2 == 0 { break; }
    }
    v.len() as i32
}
pub fn list_order(n: i32) -> i32 {
    let mut v: LinkedList<u64> = LinkedList::new();
    v.push_back((n as u64) % 7);
    v.push_back(2);
    v.push_back(2);
    let mut total = 1u64;
    for x in v {
        total = total * 10 + x;
    }
    total as i32
}
pub fn generic_drain<T>(mut v: Vec<T>, probe: fn(T) -> u64) -> (u64, usize) {
    let mut total = 1u64;
    for x in v.drain(..) {
        total = total * 10 + probe(x);
    }
    (total, v.len())
}
fn probe_u64(x: u64) -> u64 { x }
pub fn generic_probe(n: i32) -> i32 {
    let v = vec![(n as u64) % 7, 2, 2];
    generic_drain(v, probe_u64).0 as i32
}
""", Path(temporary), verify=True)
            self.assertEqual(report["blocked"], 0)
            self.assertCountEqual(
                report["verified_symbols"],
                ["move_tokens", "early_exit", "list_order", "generic_probe"],
            )
            self.assertGreaterEqual(report["verified_samples"], 100)
            full_port = Path(temporary) / "portfull"
            full = subprocess.run(
                [*CLI, Path(temporary) / "input.rs", full_port],
                capture_output=True,
                text=True,
                env=ENV,
            )
            self.assertEqual(full.returncode, 0, full.stdout + full.stderr)
            generated = (full_port / "port.blood").read_text()
            self.assertIn("pub fn generic_drain<T>(move v: Vec<T>", generated)
            test = full_port / "direct_test.blood"
            test.write_text(
                'fn probe(x: u64) -> u64 { x }\n\n'
                'test "direct generic full drain moves in order" {\n'
                '    let out: (u64, u64) = baport.generic_drain<u64>(move [1u64, 2u64, 2u64], probe)\n'
                '    assert out.0 == 1122u64\n'
                '    assert out.1 == 0u64\n'
                '}\n'
            )
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", Path(temporary) / "direct-db", test],
                cwd=full_port,
                capture_output=True,
                text=True,
                env={**ENV, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1", native.stdout)

    def test_partial_borrowed_and_custom_drop_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            report, _ = self.translate(r"""
pub fn borrowed<'a>(v: &'a mut Vec<&'a u64>) -> usize {
    let mut n = 0usize;
    for _x in v.drain(..) { n += 1; }
    n
}
pub fn partial(v: &mut Vec<u64>) -> usize {
    let mut n = 0usize;
    for _x in v.drain(1..) { n += 1; }
    n
}
pub struct Drops(u64);
impl Drop for Drops {
    fn drop(&mut self) {}
}
pub fn custom_drop(v: &mut Vec<Drops>) -> usize {
    let mut n = 0usize;
    for _x in v.drain(..) { n += 1; }
    n
}
""", Path(temporary))
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(functions["borrowed"]["todo"], "Vec::drain requires owned data")
            self.assertEqual(functions["partial"]["todo"], "iterator source std::vec::Drain<'_, u64>")
            self.assertEqual(functions["custom_drop"]["todo"], "unsupported item Drops")

    @unittest.skipUnless(RUST_CRATE.exists(), "requires the pinned TheAlgorithms/Rust clone")
    def test_real_hash_table_resize_matches_rust_oracle(self):
        with tempfile.TemporaryDirectory() as temporary:
            port = Path(temporary) / "port"
            result = subprocess.run(
                [*CLI, RUST_CRATE, port],
                capture_output=True,
                text=True,
                env=ENV,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for name in [
                "data_structures::hash_table::HashTable::<K, V>::insert",
                "data_structures::hash_table::HashTable::<K, V>::resize",
                "data_structures::hash_table::HashTable::<K, V>::search",
            ]:
                self.assertIsNone(functions[name]["todo"], name)
            test = port / "direct_test.blood"
            test.write_text(r"""
impl baport.BaTrait_data_structures_hash_table_Hashable for u64 {
    fn hash(arg0: u64) -> u64 { arg0 % 7u64 }
}

test "hash table resize preserves duplicate order" {
    let table: baport.HashTable<u64, u64> = baport.data_structures__hash_table__HashTable_K__V__new<u64, u64>()
    let i: u64 = 0
    while i <= 2250u64 {
        baport.data_structures__hash_table__HashTable_K__V__insert<u64, u64>(mut table, i, i + 100u64)
        i += 1u64
    }
    baport.data_structures__hash_table__HashTable_K__V__insert<u64, u64>(mut table, 0u64, 7u64)
    assert match baport.data_structures__hash_table__HashTable_K__V__search<u64, u64>(table, 0u64) { .Some(v) => v == 100u64, .None => false }
    assert match baport.data_structures__hash_table__HashTable_K__V__search<u64, u64>(table, 2250u64) { .Some(v) => v == 2350u64, .None => false }
    assert match baport.data_structures__hash_table__HashTable_K__V__search<u64, u64>(table, 999999u64) { .Some(_) => false, .None => true }
    assert match baport.data_structures__hash_table__HashTable_K__V__search<u64, u64>(table, 7u64) { .Some(v) => v == 107u64, .None => false }
}
""")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", Path(temporary) / "hash-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env={**ENV, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1", native.stdout)

            oracle = Path(temporary) / "oracle.rs"
            oracle.write_text(f"""
mod hash_table {{
    include!(\"{(RUST_CRATE.parent / 'src/data_structures/hash_table.rs')}\");
}}
use hash_table::{{HashTable, Hashable}};
#[derive(PartialEq)]
struct Key(u64);
impl Hashable for Key {{
    fn hash(&self) -> usize {{ (self.0 % 7) as usize }}
}}
fn main() {{
    let mut table = HashTable::<Key, u64>::new();
    for i in 0..=2250u64 {{
        table.insert(Key(i), i + 100);
    }}
    table.insert(Key(0), 7);
    let first = table.search(Key(0)).copied().unwrap_or(9999);
    let last = table.search(Key(2250)).copied().unwrap_or(9999);
    let missing = table.search(Key(999999)).copied().unwrap_or(9999);
    let collision = table.search(Key(7)).copied().unwrap_or(9999);
    println!("{{first}} {{last}} {{missing}} {{collision}}");
}}
""")
            binary = Path(temporary) / "oracle"
            compile_oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compile_oracle.returncode, 0, compile_oracle.stderr)
            run_oracle = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(run_oracle.stdout.strip(), "100 2350 9999 107")
