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


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


def pair(value):
    value %= 1 << 128
    return f"({value & MASK}u64, {value >> 64}u64)"


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class WideSignedArithmetic(unittest.TestCase):
    def test_signed_multiplication_division_and_pow(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "signed.rs"
            source.write_text("""
pub fn add(a: i128, b: i128) -> i128 { a + b }
pub fn sub(a: i128, b: i128) -> i128 { a - b }
pub fn mul(a: i128, b: i128) -> i128 { a * b }
pub fn div(a: i128, b: i128) -> i128 { a / b }
pub fn rem(a: i128, b: i128) -> i128 { a % b }
pub fn pow(a: i128, n: u32) -> i128 { a.pow(n) }
pub fn neg(a: i128) -> i128 { -a }
pub fn magnitude(a: i128) -> u128 { a.unsigned_abs() }
pub fn compound(a: i128, b: i128) -> i128 {
    let mut out = a;
    out += b;
    out *= -3;
    out /= 7;
    out %= 1009;
    out
}
pub fn order_add() -> i128 {
    let mut x: i128 = 10;
    x += { x = 20; 5 };
    x
}
pub fn order_div() -> i128 {
    let mut x: i128 = 100;
    x /= { x = 50; 5 };
    x
}
pub fn min_literal() -> i128 { -170141183460469231731687303715884105728i128 }
pub fn through<T: Copy>(value: T) -> T { value }
pub fn generic_add(a: i128, b: i128) -> i128 { through(a + b) }
pub fn clone_dot(x: i128) -> i128 { x.clone() }
pub fn toowned_dot(x: i128) -> i128 { x.to_owned() }
mod homonyms {
    pub trait Homonym {
        fn clone(&self) -> i128;
        fn pow(&self, n: u32) -> i128;
    }
    impl Homonym for i128 {
        fn clone(&self) -> i128 { 42 }
        fn pow(&self, _n: u32) -> i128 { 43 }
    }
}
pub fn clone_homonym(x: i128) -> i128 { homonyms::Homonym::clone(&x) }
pub fn pow_homonym(x: i128) -> i128 { homonyms::Homonym::pow(&x, 2) }
""")
            oracle = root / "oracle.rs"
            oracle.write_text("""
fn print_case(name: &str, a: i128, b: i128) {
    if let (Some(add), Some(sub), Some(mul)) = (a.checked_add(b), a.checked_sub(b), a.checked_mul(b)) {
        if b != 0 && !(a == i128::MIN && b == -1) {
            println!("case {a} {b} {add} {sub} {mul} {} {}", a / b, a % b);
        }
    }
}
fn main() {
    let values = [
        0i128, 1, -1, 2, -2, 17, -19,
        i128::MAX, i128::MIN, i128::MAX - 1, i128::MIN + 1,
        1i128 << 100, -(1i128 << 100), (1i128 << 64) + 3,
    ];
    for &a in &values {
        println!("magnitude {a} {}", a.unsigned_abs());
        for &b in &values {
            print_case("case", a, b);
        }
    }
    for a in [-11i128, -5, -2, -1, 0, 1, 2, 3, 7, 19] {
        for n in [0u32, 1, 2, 3, 5, 8, 13] {
            if let Some(value) = a.checked_pow(n) {
                println!("pow {a} {n} {value}");
            }
        }
    }
    for (a, b) in [(0i128, 0i128), (1i128 << 80, -((1i128 << 65) + 3)), (-(1i128 << 70), 123456789)] {
        let mut out = a;
        out += b;
        out *= -3;
        out /= 7;
        out %= 1009;
        println!("compound {a} {b} {out}");
    }
}
""")
            binary = root / "oracle"
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", oracle, "-O", "-o", binary], check=True)
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertGreater(len(rows), 100)

            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            for item in report["functions"]:
                self.assertIsNone(item["todo"], item["name"])
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port,
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_CC": os.environ.get("BLOOD_CC", "clang")},
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertTrue(json.loads(check.stdout)["ok"])

            lines = ['test "signed wide arithmetic" {']
            for row in rows:
                parts = row.split()
                if parts[0] == "case":
                    a, b, add, sub, mul, div, rem = map(int, parts[1:])
                    for name, expected in [("add", add), ("sub", sub), ("mul", mul), ("div", div), ("rem", rem)]:
                        lines.append(f"    assert baport.{name}({pair(a)}, {pair(b)}) == {pair(expected)}")
                elif parts[0] == "magnitude":
                    a, expected = map(int, parts[1:])
                    lines.append(f"    assert baport.magnitude({pair(a)}) == {pair(expected)}")
                elif parts[0] == "pow":
                    _, a, n, expected = parts
                    lines.append(f"    assert baport.pow({pair(int(a))}, {n}u32) == {pair(int(expected))}")
                else:
                    a, b, expected = map(int, parts[1:])
                    lines.append(f"    assert baport.compound({pair(a)}, {pair(b)}) == {pair(expected)}")
            for value, expected in [(0, 0), (1, -1), (-1, 1), (i128_max := (1 << 127) - 1, -(i128_max)), ((1 << 100), -(1 << 100))]:
                lines.append(f"    assert baport.neg({pair(value)}) == {pair(expected)}")
            lines.append(f"    assert baport.order_add() == {pair(25)}")
            lines.append(f"    assert baport.order_div() == {pair(10)}")
            i128_min = -(1 << 127)
            lines.append(f"    assert baport.min_literal() == {pair(i128_min)}")
            probe = (1 << 100) + 123
            lines.append(f"    assert baport.clone_dot({pair(probe)}) == {pair(probe)}")
            lines.append(f"    assert baport.toowned_dot({pair(probe)}) == {pair(probe)}")
            lines.append(f"    assert baport.clone_homonym({pair(probe)}) == {pair(42)}")
            lines.append(f"    assert baport.pow_homonym({pair(probe)}) == {pair(43)}")
            lines.append("    assert baport.through<(u64, u64)>(move (9u64, 0u64)) == (9u64, 0u64)")
            lines.append("    assert baport.generic_add((7u64, 0u64), (8u64, 0u64)) == (15u64, 0u64)")
            lines.append("}")
            test = port / "signed_test.blood"
            test.write_text("\n".join(lines) + "\n")
            env = {
                **os.environ,
                "BLOOD_CC": os.environ.get("BLOOD_CC", "clang"),
                "BLOOD_NO_VERDICT_CACHE": "1",
            }
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)

            min_pair = "(0u64, 9223372036854775808u64)"
            minus_one = "(18446744073709551615u64, 18446744073709551615u64)"
            max_pair = "(18446744073709551615u64, 9223372036854775807u64)"
            negative_cases = {
                "mul_overflow": 'test "mul overflow" { let ignored = baport.mul(%s, %s) }' % (min_pair, minus_one),
                "div_overflow": 'test "div overflow" { let ignored = baport.div(%s, %s) }' % (min_pair, minus_one),
                "rem_overflow": 'test "rem overflow" { let ignored = baport.rem(%s, %s) }' % (min_pair, minus_one),
                "add_overflow": 'test "add overflow" { let ignored = baport.add(%s, (1u64, 0u64)) }' % max_pair,
                "neg_overflow": 'test "neg overflow" { let ignored = baport.neg(%s) }' % min_pair,
                "div_zero": 'test "div zero" { let ignored = baport.div(%s, (0u64, 0u64)) }' % max_pair,
                "pow_overflow": 'test "pow overflow" { let ignored = baport.pow(%s, 2u32) }' % max_pair,
            }
            for index, (name, body) in enumerate(negative_cases.items()):
                negative = port / f"{name}.blood"
                negative.write_text(body + "\n")
                result = subprocess.run(
                    ["blood", "test", "--engine", "native", "--db", root / f"negative-{index}-db", negative],
                    cwd=port,
                    capture_output=True,
                    text=True,
                    env=env,
                )
                self.assertNotEqual(result.returncode, 0, name + ": unexpectedly accepted")
                self.assertIn("blood trap", result.stdout + result.stderr, name)

    def test_local_borrow_to_owned_is_not_confused_with_standard(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "no_prelude.rs"
            source.write_text("""
#![no_implicit_prelude]
mod borrow {
    pub trait ToOwned<Out> { fn to_owned(&self) -> Out; }
    impl ToOwned<i128> for i128 { fn to_owned(&self) -> i128 { 42 } }
    impl ToOwned<u64> for u64 { fn to_owned(&self) -> u64 { 42 } }
}
use borrow::ToOwned;
pub fn bad(x: i128) -> i128 { x.to_owned() }
pub fn bad64(x: u64) -> u64 { x.to_owned() }
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["bad"]["todo"])
            test = port / "homonym_test.blood"
            test.write_text('test "local borrow ToOwned" {\n    assert baport.bad((7u64, 0u64)) == (42u64, 0u64)\n    assert baport.bad64(7u64) == 42u64\n}\n')
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_CC": os.environ.get("BLOOD_CC", "clang"), "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)


if __name__ == "__main__":
    unittest.main()
