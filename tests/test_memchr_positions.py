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


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class MemchrPositions(unittest.TestCase):
    def test_reverse_two_needles_and_count_positions(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            dep = root / "memchr"
            dep.mkdir()
            (dep / "Cargo.toml").write_text("""[package]
name = "memchr"
version = "2.8.4"
edition = "2021"
[lib]
path = "lib.rs"
""")
            (dep / "lib.rs").write_text(r"""
pub fn memchr(needle: u8, bytes: &[u8]) -> Option<usize> {
    bytes.iter().position(|&byte| byte == needle)
}
pub fn memrchr(needle: u8, bytes: &[u8]) -> Option<usize> {
    bytes.iter().rposition(|&byte| byte == needle)
}
pub fn memchr2(needle1: u8, needle2: u8, bytes: &[u8]) -> Option<usize> {
    bytes.iter().position(|&byte| byte == needle1 || byte == needle2)
}
pub struct Memchr<'h> {
    needle: u8,
    bytes: &'h [u8],
    at: usize,
}
impl Iterator for Memchr<'_> {
    type Item = usize;
    fn next(&mut self) -> Option<usize> {
        let found = memchr(self.needle, &self.bytes[self.at..])? + self.at;
        self.at = found + 1;
        Some(found)
    }
}
pub fn memchr_iter(needle: u8, bytes: &[u8]) -> Memchr<'_> {
    Memchr { needle, bytes, at: 0 }
}
""")
            (root / "Cargo.toml").write_text("""[package]
name = "searchmain"
version = "0.1.0"
edition = "2021"
[dependencies]
memchr = { path = "memchr" }
[lib]
path = "lib.rs"
[[bin]]
name = "searchmain-oracle"
path = "main.rs"
""")
            (root / "lib.rs").write_text(r"""
pub fn first_two(bytes: &[u8], a: u8, b: u8) -> usize {
    memchr::memchr2(a, b, bytes).unwrap_or(999)
}
pub fn last_one(bytes: &[u8], a: u8) -> usize {
    memchr::memrchr(a, bytes).unwrap_or(999)
}
pub fn newline_count(bytes: &[u8]) -> usize {
    memchr::memchr_iter(b'\n', bytes).count()
}
pub fn order_two(bytes: &[u8]) -> usize {
    let mut order = 0usize;
    let index = memchr::memchr2(
        { order = order * 10 + 1; 34 },
        { order = order * 10 + 2; 92 },
        { order = order * 10 + 3; bytes },
    ).unwrap_or(99);
    order * 1000 + index
}
pub fn order_reverse(bytes: &[u8]) -> usize {
    let mut order = 0usize;
    let index = memchr::memrchr(
        { order = order * 10 + 1; 42 },
        { order = order * 10 + 2; bytes },
    ).unwrap_or(99);
    order * 1000 + index
}
pub fn order_count(bytes: &[u8]) -> usize {
    let mut order = 0usize;
    let count = memchr::memchr_iter(
        { order = order * 10 + 1; b'\n' },
        { order = order * 10 + 2; bytes },
    ).count();
    order * 1000 + count
}
pub fn vector_two(bytes: &Vec<u8>) -> usize {
    memchr::memchr2(b'a', b'b', bytes).unwrap_or(999)
}
pub fn array_reverse(bytes: &[u8; 5]) -> usize {
    memchr::memrchr(b'x', bytes).unwrap_or(999)
}
mod local {
    pub fn memrchr(_: u8, _: &[u8]) -> Option<usize> { Some(70) }
    pub fn memchr2(_: u8, _: u8, _: &[u8]) -> Option<usize> { Some(71) }
}
pub fn shadowed(bytes: &[u8]) -> (usize, usize) {
    (local::memrchr(b'x', bytes).unwrap_or(0), local::memchr2(b'x', b'y', bytes).unwrap_or(0))
}
""")
            (root / "main.rs").write_text(r"""
fn main() {
    let bytes = b"\nab\nx\n";
    println!("{}", searchmain::first_two(bytes, b'x', b'b'));
    println!("{}", searchmain::first_two(bytes, b'q', b'z'));
    println!("{}", searchmain::last_one(bytes, b'\n'));
    println!("{}", searchmain::last_one(b"", b'x'));
    println!("{}", searchmain::newline_count(bytes));
    println!("{}", searchmain::order_two(b"ab\\"));
    println!("{}", searchmain::order_reverse(b"xax"));
    println!("{}", searchmain::order_count(bytes));
    println!("{}", searchmain::vector_two(&vec![b'q', b'b', b'a']));
    println!("{}", searchmain::array_reverse(b"axbxx"));
    println!("{:?}", searchmain::shadowed(b"xyx"));
}
""")
            oracle_result = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline", "--bin", "searchmain-oracle"],
                cwd=root, capture_output=True, text=True,
            )
            self.assertEqual(oracle_result.returncode, 0, oracle_result.stderr)
            oracle = oracle_result.stdout.splitlines()
            self.assertEqual(len(oracle), 11)

            port = root / "port"
            subprocess.run(
                [*CLI, root / "Cargo.toml", port],
                check=True, capture_output=True, text=True,
            )
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for rust in [
                "first_two", "last_one", "newline_count", "order_two", "order_reverse",
                "order_count", "vector_two", "array_reverse", "shadowed",
            ]:
                self.assertIsNone(items[rust]["todo"], rust)

            def tupletext(text):
                pair = eval(text.replace("usize", ""))
                return f"({pair[0]}u64, {pair[1]}u64)"

            (port / "memchr_test.blood").write_text(f"""namespace baport
test "memchr ordered positions" {{
    assert first_two([10, 97, 98, 10, 120, 10], 120, 98) == {oracle[0]}u64
    assert first_two([10, 97, 98, 10, 120, 10], 113, 122) == {oracle[1]}u64
    assert last_one([10, 97, 98, 10, 120, 10], 10) == {oracle[2]}u64
    assert last_one([], 120) == {oracle[3]}u64
    assert newline_count([10, 97, 98, 10, 120, 10]) == {oracle[4]}u64
    assert order_two([97, 98, 92]) == {oracle[5]}u64
    assert order_reverse([120, 97, 120]) == {oracle[6]}u64
    assert order_count([10, 97, 98, 10, 120, 10]) == {oracle[7]}u64
    assert vector_two([113, 98, 97]) == {oracle[8]}u64
    assert array_reverse([97, 120, 98, 120, 120]) == {oracle[9]}u64
    assert shadowed([120, 121, 120]) == {tupletext(oracle[10])}
}}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            checked = json.loads(check.stdout)
            self.assertTrue(checked["ok"])
            self.assertEqual(checked["diagnostics"], [])
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)


if __name__ == "__main__":
    unittest.main()
