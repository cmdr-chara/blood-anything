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
    def test_local_dependency_and_registry_patch_have_different_semantics(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            dep = root / "memchr-2.8.4"
            (dep / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text(
                '[package]\nname="memchr"\nversion="2.8.4"\nedition="2021"\n'
            )
            (dep / "src/lib.rs").write_text("mod memchr; pub use memchr::*;")
            (dep / "src/memchr.rs").write_text("""
pub fn memchr(_: u8, _: &[u8]) -> Option<usize> { Some(71) }
pub fn memrchr(_: u8, _: &[u8]) -> Option<usize> { Some(72) }
pub fn memchr2(_: u8, _: u8, _: &[u8]) -> Option<usize> { Some(73) }
pub struct Memchr;
pub fn memchr_iter(_: u8, _: &[u8]) -> Memchr { Memchr }
impl Iterator for Memchr {
    type Item = usize;
    fn next(&mut self) -> Option<usize> { None }
    fn count(self) -> usize { 74 }
}
""")
            (root / "src").mkdir()
            (root / "src/lib.rs").write_text("""
pub fn first(s: &[u8]) -> usize { memchr::memchr(1, s).unwrap_or(0) }
pub fn last(s: &[u8]) -> usize { memchr::memrchr(1, s).unwrap_or(0) }
pub fn either(s: &[u8]) -> usize { memchr::memchr2(1, 2, s).unwrap_or(0) }
pub fn occurrences(s: &[u8]) -> usize { memchr::memchr_iter(1, s).count() }
""")
            (root / "src/main.rs").write_text("""
fn main() {
    assert_eq!(consumer::first(&[1]), 71);
    assert_eq!(consumer::last(&[1]), 72);
    assert_eq!(consumer::either(&[1]), 73);
    assert_eq!(consumer::occurrences(&[1]), 74);
}
""")
            for name, dependency in [
                ("local", 'memchr={path="memchr-2.8.4"}'),
                ("patch", 'memchr="=2.8.4"\n[patch.crates-io]\nmemchr={path="memchr-2.8.4"}'),
            ]:
                with self.subTest(name=name):
                    manifest = root / "Cargo.toml"
                    manifest.write_text(
                        '[package]\nname="consumer"\nversion="0.1.0"\nedition="2021"\n'
                        '[dependencies]\n' + dependency + '\n'
                    )
                    subprocess.run(["cargo", f"+{TOOLCHAIN}", "run", "--offline", "--quiet"],
                                   cwd=root, check=True)
                    port = root / name
                    subprocess.run([*CLI, manifest, port], check=True, stdout=subprocess.PIPE)
                    report = json.loads((port / "translation.json").read_text())
                    items = {item["rust"]: item["todo"] for item in report["functions"]}
                    for function in ["first", "last", "either", "occurrences"]:
                        self.assertIsNone(items[function], function)
                    # These tiny dependency bodies can still be inlined via MIR.
                    (port / "local_test.blood").write_text("""namespace baport
test "different implementation" {
    assert first([1]) == 71
    assert last([1]) == 72
    assert either([1]) == 73
    assert occurrences([1]) == 74
}
""")
                    subprocess.run(["blood", "check", "--json", "--all-errors"],
                                   cwd=port, check=True, stdout=subprocess.PIPE)
                    runtime = subprocess.run(
                        ["blood", "test", "--engine", "native"], cwd=port,
                        env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), text=True,
                        stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                    )
                    self.assertEqual(runtime.returncode, 0, runtime.stdout)
                    self.assertIn("executed=1 passed=1", runtime.stdout)

    def test_reverse_two_needles_and_count_positions(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "Cargo.toml").write_text("""[package]
name = "searchmain"
version = "0.1.0"
edition = "2021"
[dependencies]
memchr = "=2.8.4"
[lib]
path = "lib.rs"
[[bin]]
name = "searchmain-oracle"
path = "main.rs"
""")
            (root / "lib.rs").write_text(r"""
pub fn first_one(bytes: &[u8], a: u8) -> usize {
    memchr::memchr(a, bytes).unwrap_or(999)
}
pub fn locate<T: Copy>(bytes: &[u8], needles: &[T]) -> Option<T> {
    let at = memchr::memchr(b'x', bytes).unwrap_or(999);
    needles.get(at).copied()
}
pub fn caller(bytes: &[u8], data: &[u8]) -> u8 {
    locate(bytes, data).unwrap_or(255)
}
#[no_implicit_prelude]
pub mod other {
    extern crate memchr;
    trait Count { fn count(self) -> usize; }
    impl Count for memchr::Memchr<'_> {
        fn count(self) -> usize { 456 }
    }
    pub fn custom_count(bytes: &[u8]) -> usize {
        memchr::memchr_iter(10, bytes).count()
    }
}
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
    assert_eq!(searchmain::other::custom_count(bytes), 456);
    assert_eq!(searchmain::first_one("é🌷x".as_bytes(), b'x'), 6);
    assert_eq!(searchmain::locate::<usize>(b"ax", &[42, 83]), Some(83));
    assert_eq!(searchmain::locate::<u8>(b"ax", b"ab"), Some(98));
    assert_eq!(searchmain::caller(b"ax", b"ab"), 98);
    assert_eq!(searchmain::caller(b"", b""), 255);
    assert_eq!(searchmain::order_count(b""), 12000);
    assert_eq!(searchmain::order_reverse(b""), 12099);
    assert_eq!(searchmain::order_two(b""), 123099);
    assert_eq!(searchmain::first_two(b"ax", b'x', b'x'), 1);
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
                "order_count", "vector_two", "array_reverse", "shadowed", "first_one",
                "locate", "caller",
            ]:
                self.assertIsNone(items[rust]["todo"], (rust, items[rust]["todo"]))
            self.assertTrue(items["other::custom_count"]["todo"])

            self.assertEqual(oracle[10], "(70, 71)")
            source = port / "port.blood"
            code = source.read_text()
            self.assertNotIn("Vec<u64>", code)
            special = re.search(r"fn (locate_\w+)\(", code)[1]
            source.write_text(code + f"""
test "memchr ordered positions" {{
    assert first_one([195, 169, 240, 159, 140, 183, 120], 120) == 6
    assert match locate<u64>([97, 120], [42u64, 83u64]) {{ .Some(x) => x == 83, _ => false }}
    assert match locate<u8>([97, 120], [97u8, 98u8]) {{ .Some(x) => x == 98, _ => false }}
    assert match {special}([97, 120], [97, 98]) {{ .Some(x) => x == 98, _ => false }}
    assert caller([97, 120], [97, 98]) == 98
    assert caller([], []) == 255
    assert order_count([]) == 12000
    assert order_reverse([]) == 12099
    assert order_two([]) == 123099
    assert first_two([97, 120], 120, 120) == 1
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
    assert shadowed([120, 121, 120]) == (70u64, 71u64)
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
