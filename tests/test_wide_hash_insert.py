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
MASK = (1 << 64) - 1

MEMOIZED = """
use std::collections::HashMap;
pub fn memoized_fibonacci(n: u32) -> u128 {
    let mut cache = HashMap::new();
    _memoized_fibonacci(n, &mut cache)
}
fn _memoized_fibonacci(n: u32, cache: &mut HashMap<u32, u128>) -> u128 {
    if n == 0 { return 0; }
    if n == 1 { return 1; }
    let f = match cache.get(&n) {
        Some(f) => f,
        None => {
            let f1 = _memoized_fibonacci(n - 1, cache);
            let f2 = _memoized_fibonacci(n - 2, cache);
            cache.insert(n, f1 + f2);
            cache.get(&n).unwrap()
        }
    };
    *f
}
"""

EFFECTS = """
use std::collections::HashMap;
fn bump(counter: &mut u64, value: u128) -> u128 {
    *counter += 1;
    value
}
pub fn effect(cache: &mut HashMap<u32, u128>, counter: &mut u64) -> u128 {
    cache.insert(1, bump(counter, 5) + bump(counter, 7));
    *cache.get(&1).unwrap()
}
"""


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


def pair(value):
    return f"({value & MASK}u64, {value >> 64}u64)"


def blood_env():
    return {
        **os.environ,
        "BLOOD_CC": "/usr/bin/clang-19",
        "BLOOD_NO_VERDICT_CACHE": "1",
    }


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class WideHashInsert(unittest.TestCase):
    def translate(self, root, name, text):
        source = root / f"{name}.rs"
        source.write_text(text)
        port = root / name
        translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
        self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
        report = json.loads((port / "translation.json").read_text())
        for item in report["functions"]:
            self.assertIsNone(item["todo"], item["name"])
        return port

    def test_memoized_fibonacci_wide_values(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            cases = [0, 1, 2, 3, 10, 20, 100, 184, 185, 186]
            oracle = root / "oracle.rs"
            oracle.write_text(MEMOIZED + "\nfn main() {\n" + "".join(
                f'    println!("{{}}", memoized_fibonacci({n}));\n' for n in cases
            ) + "}\n")
            binary = root / "oracle"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle,
                 "-C", "overflow-checks=on", "-o", binary],
                check=True,
                capture_output=True,
                text=True,
            )
            expected = [int(row) for row in subprocess.check_output([binary], text=True).splitlines()]
            port = self.translate(root, "memo", MEMOIZED)
            lines = ['namespace baport', '', 'test "memoized fibonacci wide hash values" {']
            for n, value in zip(cases, expected):
                lines.append(f"    assert memoized_fibonacci({n}) == {pair(value)}")
            lines.append("}")
            test = port / "memo_test.blood"
            test.write_text("\n".join(lines) + "\n")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=blood_env(),
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)

            overflow = port / "overflow_test.blood"
            overflow.write_text('''namespace baport
test "memoized fibonacci overflow" {
    let ignored = memoized_fibonacci(187)
}
''')
            negative = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "negative-db", overflow],
                cwd=port,
                capture_output=True,
                text=True,
                env=blood_env(),
            )
            self.assertNotEqual(negative.returncode, 0)
            self.assertIn("integer_overflow", negative.stdout + negative.stderr)

    def test_wide_hash_insert_evaluates_effects_once_in_order(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(EFFECTS + """
fn main() {
    let mut cache = HashMap::new();
    let mut counter = 0;
    let value = effect(&mut cache, &mut counter);
    assert_eq!(value, 12);
    assert_eq!(counter, 2);
}
""")
            binary = root / "oracle"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle,
                 "-C", "overflow-checks=on", "-o", binary],
                check=True,
                capture_output=True,
                text=True,
            )
            subprocess.run([binary], check=True)
            port = self.translate(root, "effect", EFFECTS)
            test = port / "effect_test.blood"
            test.write_text('''namespace baport
test "wide hash insert effects" {
    let cache: Map<u32, (u64, u64)> = Map.new()
    let counter: u64 = 0
    assert effect(mut cache, mut counter) == (12u64, 0u64)
    assert counter == 2
}
''')
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=blood_env(),
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)


    def test_wide_hash_key_expression(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = """
use std::collections::HashMap;
pub fn key_sum(cache: &mut HashMap<u128, u32>, a: u128, b: u128) -> Option<u32> {
    cache.insert(a + b, 9);
    cache.get(&(a + b)).copied()
}
"""
            oracle = root / "oracle.rs"
            oracle.write_text(source + """
fn main() {
    let mut cache = HashMap::new();
    let a = (1u128 << 100) + 5;
    let b = 7;
    assert_eq!(key_sum(&mut cache, a, b), Some(9));
    assert_eq!(cache.get(&(a + b)), Some(&9));
}
""")
            binary = root / "oracle"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle,
                 "-C", "overflow-checks=on", "-o", binary],
                check=True,
                capture_output=True,
                text=True,
            )
            subprocess.run([binary], check=True)
            port = self.translate(root, "key", source)
            test = port / "key_test.blood"
            test.write_text("""namespace baport
test "wide hash key expression" {
    let cache: Map<(u64, u64), u32> = Map.new()
    assert key_sum(mut cache, (5u64, 1099511627776u64), (7u64, 0u64)) == Option<u32>.Some(9)
    assert (try cache.get((12u64, 1099511627776u64))).ok() == Option<u32>.Some(9)
}
""")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=blood_env(),
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)

if __name__ == "__main__":
    unittest.main()
