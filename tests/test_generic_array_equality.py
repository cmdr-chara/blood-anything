"""Generic array and Vec equality ask each element for ne, like Rust."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from test_custom_partial_eq_chain import CLI, TOOLCHAIN, installed

LIB = r"""
#[derive(Clone, Copy)]
pub struct Odd { pub value: u64 }
impl PartialEq for Odd {
    fn eq(&self, other: &Self) -> bool { self.value % 2 == other.value % 2 }
    fn ne(&self, other: &Self) -> bool { self.value / 2 != other.value / 2 }
}
#[derive(Clone, Copy, PartialEq)]
pub struct Px<T: Copy>(pub [T; 3]);
pub fn same<T: Copy + PartialEq>(a: &[T; 3], b: &[T; 3]) -> bool { a == b }
pub fn differ<T: Copy + PartialEq>(a: &[T; 3], b: &[T; 3]) -> bool { a != b }
pub fn ints(a: [u8; 3], b: [u8; 3]) -> bool { Px(a) == Px(b) }
pub fn ints_ne(a: [u8; 3], b: [u8; 3]) -> bool { differ(&a, &b) }
pub fn floats(a: [f32; 3], b: [f32; 3]) -> bool { Px(a) == Px(b) }
fn odd(a: [u64; 3]) -> [Odd; 3] { [Odd { value: a[0] }, Odd { value: a[1] }, Odd { value: a[2] }] }
pub fn custom(a: [u64; 3], b: [u64; 3]) -> bool { Px(odd(a)) == Px(odd(b)) }
pub fn custom_same(a: [u64; 3], b: [u64; 3]) -> bool { same(&odd(a), &odd(b)) }
pub fn custom_ne(a: [u64; 3], b: [u64; 3]) -> bool { differ(&odd(a), &odd(b)) }
pub fn vectors(a: &Vec<Odd>, b: &Vec<Odd>) -> bool { a == b }
pub fn custom_vec(a: [u64; 3], b: [u64; 3], n: usize) -> bool {
    let mut left = Vec::new();
    let mut right = Vec::new();
    for x in odd(a) { left.push(x); }
    for x in odd(b) { if right.len() < n { right.push(x); } }
    vectors(&left, &right)
}
"""

# 2 and 3 differ by eq but not by ne; 1 and 3 differ by ne but not by eq.
CASES = [
    ("ints", "[1, 2, 3], [1, 2, 3]"), ("ints", "[1, 2, 3], [1, 2, 4]"), ("ints", "[0, 2, 3], [1, 2, 3]"),
    ("ints_ne", "[1, 2, 3], [1, 2, 3]"), ("ints_ne", "[1, 2, 3], [1, 9, 3]"),
    ("floats", "[1.5, 0.0, 2.0], [1.5, -0.0, 2.0]"), ("floats", "[1.5, NAN, 2.0], [1.5, NAN, 2.0]"),
    *((name, args) for name in ("custom", "custom_same", "custom_ne")
      for args in ("[2, 4, 6], [3, 5, 7]", "[1, 4, 6], [3, 4, 6]", "[2, 4, 6], [2, 4, 6]", "[2, 4, 6], [2, 4, 8]")),
    ("custom_vec", "[2, 4, 6], [3, 5, 7], 3"), ("custom_vec", "[1, 4, 6], [3, 4, 6], 3"),
    ("custom_vec", "[2, 4, 6], [2, 4, 6], 2"),
]


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class GenericArrayEquality(unittest.TestCase):
    def test_against_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(LIB)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            todo = {i["name"]: i["todo"] for i in report["functions"] + report["derived"] if i["todo"]}
            self.assertEqual(todo, {})

            oracle = root / "oracle.rs"
            oracle.write_text(LIB + "use std::f32::NAN;\nfn main() {" + "".join(
                f'println!("{{}}", {name}({args}));' for name, args in CASES) + "}")
            binary = root / "oracle"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition", "2024", oracle, "-o", binary],
                           check=True, capture_output=True)
            expected = subprocess.check_output([binary], text=True).split()
            self.assertEqual(len(expected), len(CASES))
            self.assertEqual(set(expected), {"true", "false"})

            lines = "\n".join(
                f"    assert {name}({args.replace('NAN', 'nan')}) == {value}"
                for (name, args), value in zip(CASES, expected))
            (port / "direct_test.blood").write_text(
                f'namespace baport\n\ntest "array equality" {{\n    let nan: f32 = 0.0 / 0.0\n{lines}\n}}\n')
            run = subprocess.run(
                ["blood", "--db", str(root / "db"), "test", "--engine", "native", "direct_test.blood"],
                cwd=port, capture_output=True, text=True, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"))
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("executed=1 passed=1 failed=0", run.stdout + run.stderr)


if __name__ == "__main__":
    unittest.main()
