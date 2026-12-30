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
class WideCompoundIndex(unittest.TestCase):
    def test_indexed_wide_products_and_compound_assignment(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "wide_compound.rs"
            source.write_text(r"""
fn matrix_multiply(multiplier: &[Vec<u128>], multiplicand: &[Vec<u128>]) -> Vec<Vec<u128>> {
    let mut result: Vec<Vec<u128>> = vec![];
    let mut temp;
    let row_right_length = multiplicand[0].len();
    for row_left in 0..multiplier.len() {
        if multiplier[row_left].len() != multiplicand.len() {
            panic!("Matrix dimensions do not match");
        }
        result.push(vec![]);
        for column_right in 0..multiplicand[0].len() {
            temp = 0;
            for row_right in 0..multiplicand.len() {
                if row_right_length != multiplicand[row_right].len() {
                    panic!("Matrix dimensions do not match");
                }
                temp += multiplier[row_left][row_right] * multiplicand[row_right][column_right];
            }
            result[row_left].push(temp);
        }
    }
    result
}
fn matrix_power(base: &Vec<Vec<u128>>, power: u32) -> Vec<Vec<u128>> {
    let identity_matrix: Vec<Vec<u128>> = vec![vec![1, 0], vec![0, 1]];
    vec![base; power as usize]
        .iter()
        .fold(identity_matrix, |acc, x| matrix_multiply(&acc, x))
}
fn matrix_fibonacci(n: u32) -> u128 {
    let multiplier: Vec<Vec<u128>> = vec![vec![1, 1], vec![1, 0]];
    let multiplier = matrix_power(&multiplier, n);
    let initial_fib_matrix: Vec<Vec<u128>> = vec![vec![1], vec![0]];
    let res = matrix_multiply(&multiplier, &initial_fib_matrix);
    res[1][0]
}
pub fn fibonacci_low(seed: u32) -> u64 { matrix_fibonacci((seed % 100) + 1) as u64 }
pub fn fibonacci_high(seed: u32) -> u64 { (matrix_fibonacci((seed % 100) + 1) >> 64) as u64 }
pub fn direct_compound(a: u128, b: u128) -> u128 {
    let mut out = a;
    out += b;
    out *= 3;
    out /= 5;
    out %= 1000000007;
    out
}
pub fn compound_order(mut out: u128) -> u128 {
    out += { out = 90; 20 };
    out /= { out = out + 10; 5 };
    out
}
pub fn signed_compound(a: i128, b: i128) -> i128 {
    let mut out = a;
    out += b;
    out *= 3;
    out -= 7;
    out /= 5;
    out %= 1000000007;
    out
}
""")
            port = root / "port"
            translated = subprocess.run(
                [*CLI, source, port, "--verify", "--edges"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertCountEqual(report["verified_symbols"], ["fibonacci_high", "fibonacci_low"])
            self.assertEqual(report["verified_samples"], 64)
            self.assertIsNone(items["matrix_multiply"]["todo"])
            self.assertIsNone(items["matrix_power"]["todo"])
            self.assertIsNone(items["direct_compound"]["todo"])
            self.assertIsNone(items["signed_compound"]["todo"])

            cases = [
                (0, 0),
                (1 << 80, (1 << 65) + 3),
                ((1 << 64) - 1, (1 << 64) - 1),
                (123456789, 987654321),
            ]
            signed_cases = [
                (0, 0),
                (1 << 80, -((1 << 65) + 3)),
                (-(1 << 70), (1 << 40) - 9),
                (123456789, -987654321),
                (-123456789, 987654321),
            ]
            oracle = root / "compound_oracle.rs"
            oracle.write_text("""fn direct_compound(a: u128, b: u128) -> u128 {
    let mut out = a;
    out += b;
    out *= 3;
    out /= 5;
    out %= 1000000007;
    out
}
fn signed_compound(a: i128, b: i128) -> i128 {
    let mut out = a;
    out += b;
    out *= 3;
    out -= 7;
    out /= 5;
    out %= 1000000007;
    out
}
fn main() {
""" + "".join(f'    println!("{{}}", direct_compound({a}u128, {b}u128));\n' for a, b in cases) + "".join(f'    println!("{{}}", signed_compound({a}i128, {b}i128));\n' for a, b in signed_cases) + "}\n")
            binary = root / "compound-oracle"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle, "-O", "-o", binary],
                check=True,
            )
            all_rows = [int(row) for row in subprocess.check_output([binary], text=True).splitlines()]
            expected_rows = all_rows[:len(cases)]
            signed_expected_rows = all_rows[len(cases):]
            lines = ['test "direct u128 compound assignment" {']
            mask = (1 << 64) - 1
            def pair(value):
                value %= 1 << 128
                return f"({value & mask}u64, {value >> 64}u64)"
            for (a, b), expected in zip(cases, expected_rows):
                lines.append(
                    f"    assert baport.direct_compound({pair(a)}, {pair(b)}) == {pair(expected)}"
                )
            for (a, b), expected in zip(signed_cases, signed_expected_rows):
                lines.append(
                    f"    assert baport.signed_compound({pair(a)}, {pair(b)}) == {pair(expected)}"
                )
            lines.append("    assert baport.compound_order((1u64, 0u64)) == (24u64, 0u64)")
            lines.append("}")
            test = port / "wide_compound_test.blood"
            test.write_text("\n".join(lines) + "\n")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)

    def test_indexed_wide_assignment_effects_shifts_and_negatives(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source_text = r"""
pub fn partition(m: i32) -> u128 {
    assert!(m > 0, "Input must be a positive integer greater than 0");
    let m = m as usize;
    let mut memo: Vec<Vec<u128>> = Vec::with_capacity(m + 1);
    for _ in 0..=m { memo.push(vec![0u128; m]); }
    for i in 0..=m { memo[i][0] = 1; }
    for n in 0..=m {
        for k in 1..m {
            memo[n][k] += memo[n][k - 1];
            if n > k { memo[n][k] += memo[n - k - 1][k]; }
        }
    }
    memo[m][m - 1]
}
pub fn grow() -> u128 {
    let mut v = vec![7u128];
    v[1] += { v.push(5); 2 };
    v[1]
}
pub fn index_once() -> u128 {
    let mut v = vec![7u128, 11, 13];
    let mut i = 0usize;
    let mut evaluations = 0u128;
    v[{ evaluations += 1; i = 1; i }] += 5;
    v[1] + evaluations
}
pub fn assign_effect() -> u128 {
    let mut v = vec![7u128];
    let mut i = 0usize;
    v[{ i = 1; i }] = { v.push(5); 9 };
    v[1]
}
pub fn indexed_signed(x: i128, y: i128) -> i128 {
    let mut v = vec![x, 3];
    v[0] *= y;
    v[1] -= x;
    v[0] / v[1]
}
pub fn indexed_bits(x: u128, y: u128) -> u128 {
    let mut v = vec![x, y];
    v[0] |= v[1];
    v[1] &= x;
    v[0] ^ v[1]
}
pub fn indexed_shift(x: u128, count: u32) -> u128 {
    let mut v = vec![x, 3];
    v[0] <<= count;
    v[1] >>= 1u32;
    v[0] + v[1]
}
pub fn shift_effect(x: u128) -> u128 {
    let mut v = vec![x];
    let mut i = 0usize;
    v[{ i = 1; i - 1 }] <<= { i = 4; 3u32 };
    v[0] + i as u128
}
pub fn signed_shift(x: i128, count: i32) -> i128 {
    let mut v = vec![x];
    v[0] >>= count;
    v[0]
}
pub fn array_compound(x: u128) -> u128 {
    let mut a = [x, 2, 3];
    a[0] += a[1];
    a[2] *= 4;
    a[0] + a[2]
}
pub fn field_compound(x: u128) -> u128 {
    struct Holder { values: Vec<u128> }
    let mut h = Holder { values: vec![x, 2] };
    h.values[0] += h.values[1];
    h.values[0]
}
pub fn generic_indexed<T>(x: u128, marker: T) -> u128 {
    let _ = marker;
    let mut v = vec![x, 2];
    v[0] += v[1];
    v[0]
}
pub fn concrete(x: u128) -> u128 { generic_indexed::<u64>(x, 0) }
pub fn overflow_index() -> u128 {
    let mut v = vec![u128::MAX];
    v[0] += 1;
    v[0]
}
pub fn div_zero_index(divisor: u128) -> u128 {
    let mut v = vec![7u128];
    v[0] /= divisor;
    v[0]
}
pub fn shift_too_far(count: u32) -> u128 {
    let mut v = vec![7u128];
    v[0] <<= count;
    v[0]
}
pub fn oob_index() -> u128 {
    let mut v = vec![7u128];
    v[1] += 2;
    v[1]
}
pub struct Reversed([u128; 2]);
impl std::ops::Index<usize> for Reversed {
    type Output = u128;
    fn index(&self, i: usize) -> &u128 { &self.0[1 - i] }
}
impl std::ops::IndexMut<usize> for Reversed {
    fn index_mut(&mut self, i: usize) -> &mut u128 { &mut self.0[1 - i] }
}
pub fn custom(mut data: Reversed) -> u128 {
    data[0] += 4;
    data.0[1]
}
"""
            source = root / "indexed.rs"
            source.write_text(source_text)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNotNone(items["custom"]["todo"])
            for name in [
                "partition", "grow", "index_once", "assign_effect", "indexed_signed",
                "indexed_bits", "indexed_shift", "shift_effect", "signed_shift",
                "array_compound", "field_compound", "generic_indexed", "concrete",
                "overflow_index", "div_zero_index", "shift_too_far", "oob_index",
            ]:
                self.assertIsNone(items[name]["todo"], name)

            oracle = root / "oracle.rs"
            oracle.write_text(source_text + """
fn main() {
    for m in [1, 2, 5, 7, 20, 100] { println!("{}", partition(m)); }
    println!("{}", grow());
    println!("{}", index_once());
    println!("{}", assign_effect());
    for (x, y) in [(7i128, 5i128), (-7, 5), ((1i128 << 80) + 9, -11), (-123456789, 987654321)] {
        println!("{}", indexed_signed(x, y));
    }
    for (x, y) in [(7u128, 5u128), ((1u128 << 80) + 9, 11), (u128::MAX, (1u128 << 64) + 3)] {
        println!("{}", indexed_bits(x, y));
    }
    for (x, count) in [(7u128, 3u32), ((1u128 << 80) + 9, 67), ((1u128 << 127) | (1u128 << 65), 126)] {
        println!("{}", indexed_shift(x, count));
    }
    println!("{}", shift_effect(9));
    println!("{}", shift_effect(1u128 << 100));
    for (x, count) in [(-8i128, 1i32), ((-1i128) << 64, 63), (i128::MIN, 127)] {
        println!("{}", signed_shift(x, count));
    }
    println!("{}", array_compound(5));
    println!("{}", field_compound(5));
    println!("{}", generic_indexed::<u64>(5, 0));
    println!("{}", concrete(5));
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
            rows = [int(row) for row in subprocess.check_output([binary], text=True).splitlines()]
            mask = (1 << 64) - 1
            def pair(value):
                value %= 1 << 128
                return f"({value & mask}u64, {(value >> 64) & mask}u64)"
            lines = ['test "indexed wide assignment effects shifts" {']
            for m, expected in zip([1, 2, 5, 7, 20, 100], rows[:6]):
                lines.append(f"    assert baport.partition({m}) == {pair(expected)}")
            for name, expected in zip(["grow", "index_once", "assign_effect"], rows[6:9]):
                lines.append(f"    assert baport.{name}() == {pair(expected)}")
            signed_cases = [(7, 5), (-7, 5), ((1 << 80) + 9, -11), (-123456789, 987654321)]
            for (x, y), expected in zip(signed_cases, rows[9:13]):
                lines.append(f"    assert baport.indexed_signed({pair(x)}, {pair(y)}) == {pair(expected)}")
            bit_cases = [(7, 5), ((1 << 80) + 9, 11), ((1 << 128) - 1, (1 << 64) + 3)]
            for (x, y), expected in zip(bit_cases, rows[13:16]):
                lines.append(f"    assert baport.indexed_bits({pair(x)}, {pair(y)}) == {pair(expected)}")
            shift_cases = [(7, 3), ((1 << 80) + 9, 67), ((1 << 127) | (1 << 65), 126)]
            for (x, count), expected in zip(shift_cases, rows[16:19]):
                lines.append(f"    assert baport.indexed_shift({pair(x)}, {count}u32) == {pair(expected)}")
            lines.append(f"    assert baport.shift_effect({pair(9)}) == {pair(rows[19])}")
            lines.append(f"    assert baport.shift_effect({pair(1 << 100)}) == {pair(rows[20])}")
            signed_shift_cases = [(-8, 1), ((-1) << 64, 63), (-(1 << 127), 127)]
            for (x, count), expected in zip(signed_shift_cases, rows[21:24]):
                lines.append(f"    assert baport.signed_shift({pair(x)}, {count}i32) == {pair(expected)}")
            lines.append(f"    assert baport.array_compound({pair(5)}) == {pair(rows[24])}")
            lines.append(f"    assert baport.field_compound({pair(5)}) == {pair(rows[25])}")
            lines.append(f"    assert baport.generic_indexed<u64>({pair(5)}, 0u64) == {pair(rows[26])}")
            lines.append(f"    assert baport.concrete({pair(5)}) == {pair(rows[27])}")
            lines.append("}")
            test = port / "indexed_wide_test.blood"
            test.write_text("\n".join(lines) + "\n")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            checked = subprocess.check_output(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port, text=True, env=env,
            )
            self.assertTrue(json.loads(checked)["ok"])
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "positive-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)

            negative_oracle = root / "negative_oracle.rs"
            negative_oracle.write_text(source_text + """
fn main() {
    match std::env::args().nth(1).unwrap().as_str() {
        "overflow" => { let _ = overflow_index(); }
        "divzero" => { let _ = div_zero_index(0); }
        "shift" => { let _ = shift_too_far(128); }
        "oob" => { let _ = oob_index(); }
        _ => unreachable!(),
    }
}
""")
            negative_binary = root / "negative-oracle"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", negative_oracle,
                 "-C", "overflow-checks=on", "-o", negative_binary],
                check=True,
                capture_output=True,
                text=True,
            )
            negative_cases = {
                "overflow": ("overflow_index", "", "add with overflow", "integer_overflow"),
                "divzero": ("div_zero_index", "(0u64, 0u64)", "divide by zero", "assertion_failed"),
                "shift": ("shift_too_far", "128u32", "shift left with overflow", "assertion_failed"),
                "oob": ("oob_index", "", "index out of bounds", "assertion_failed"),
            }
            for mode, (function, argument, panic, trap) in negative_cases.items():
                rust = subprocess.run([negative_binary, mode], capture_output=True, text=True)
                self.assertNotEqual(rust.returncode, 0, mode + ": Rust unexpectedly accepted")
                self.assertIn(panic, rust.stderr)
                negative = port / f"negative_{mode}.blood"
                negative.write_text(f'test "negative {mode}" {{ let ignored = baport.{function}({argument}) }}\n')
                result = subprocess.run(
                    ["blood", "test", "--engine", "native", "--db", root / f"negative-{mode}-db", negative],
                    cwd=port,
                    capture_output=True,
                    text=True,
                    env=env,
                )
                self.assertNotEqual(result.returncode, 0, mode + ": Blood unexpectedly accepted")
                self.assertIn(f"blood trap: {trap} in baport:baport.{function} ", result.stdout + result.stderr)

if __name__ == "__main__":
    unittest.main()
