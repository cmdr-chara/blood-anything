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

LIB = r'''
use num_traits::{CheckedAdd, CheckedMul, CheckedSub};

pub fn checked_u128_add(a: u128, b: u128) -> Option<u128> { CheckedAdd::checked_add(&a, &b) }
pub fn checked_u128_sub(a: u128, b: u128) -> Option<u128> { CheckedSub::checked_sub(&a, &b) }
pub fn checked_i128_add(a: i128, b: i128) -> Option<i128> { CheckedAdd::checked_add(&a, &b) }
pub fn checked_i128_sub(a: i128, b: i128) -> Option<i128> { CheckedSub::checked_sub(&a, &b) }
pub fn checked_u128_mul(a: u128, b: u128) -> Option<u128> { CheckedMul::checked_mul(&a, &b) }
pub fn checked_i128_mul(a: i128, b: i128) -> Option<i128> { CheckedMul::checked_mul(&a, &b) }
pub fn product_vec_i(values: Vec<i128>) -> i128 { values.into_iter().product() }
pub fn product_vec_u(values: Vec<u128>) -> u128 { values.into_iter().product() }
pub fn product_range_i(n: i128) -> i128 { (1..=n).product() }

pub fn binary_to_decimal(binary: &str) -> Option<u128> {
    if binary.len() > 128 { return None; }
    let mut num = 0;
    let mut idx_val = 1;
    for bit in binary.chars().rev() {
        match bit {
            '1' => {
                let sum = num.checked_add(&idx_val)?;
                num = sum;
            }
            '0' => {}
            _ => return None,
        }
        idx_val <<= 1;
    }
    Some(num)
}
'''


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


def pair(value):
    value %= 1 << 128
    return f"({value & MASK}u64, {value >> 64}u64)"


def opt_pair(value):
    if value is None:
        return None
    return pair(value)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class WideCheckedTrait(unittest.TestCase):
    def test_checked_add_sub_and_binary_conversion(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="widechecked"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\nnum-traits = "=0.2.19"\n'
            )
            (root / "src/lib.rs").write_text(LIB)
            unsigned_cases = [
                (0, 0), (1, 2), ((1 << 64) - 1, 1), (1 << 64, (1 << 64) - 1),
                ((1 << 127) - 1, 1), ((1 << 128) - 1, 0), ((1 << 128) - 1, 1),
                ((1 << 100) + 77, (1 << 27) + 9), ((1 << 127), (1 << 127)),
            ]
            signed_cases = [
                (0, 0), (1, -2), (-1, 1), ((1 << 126), (1 << 126) - 1),
                ((1 << 127) - 1, 1), (-(1 << 127), -1), (-(1 << 127), 1),
                ((1 << 96) + 33, -(1 << 95) - 7),
            ]
            binary_cases = [
                "", "0", "1", "0000000110", "1000011110", "2", "10x01",
                "1" * 64, "1" * 96, "1" * 128, "1" * 129,
                "0" * 127 + "1", "1" + "0" * 127,
            ]
            main = ['fn show_u(x: Option<u128>) { match x { Some(v) => println!("{v}"), None => println!("-") } }']
            main.append('fn show_i(x: Option<i128>) { match x { Some(v) => println!("{v}"), None => println!("-") } }')
            main.append('fn main() {')
            for a, b in unsigned_cases:
                main.append(f' show_u(widechecked::checked_u128_add({a}u128,{b}u128));')
                main.append(f' show_u(widechecked::checked_u128_sub({a}u128,{b}u128));')
                main.append(f' show_u(widechecked::checked_u128_mul({a}u128,{b}u128));')
            for a, b in signed_cases:
                main.append(f' show_i(widechecked::checked_i128_add({a}i128,{b}i128));')
                main.append(f' show_i(widechecked::checked_i128_sub({a}i128,{b}i128));')
                main.append(f' show_i(widechecked::checked_i128_mul({a}i128,{b}i128));')
            for text in binary_cases:
                escaped = text.replace('\\', '\\\\').replace('"', '\\"')
                main.append(f' show_u(widechecked::binary_to_decimal("{escaped}"));')
            main.append(' println!("{}", widechecked::product_range_i(33));')
            main.append(' println!("{}", widechecked::product_vec_i(vec![2i128, -3, 5, -7]));')
            main.append(' println!("{}", widechecked::product_vec_u(vec![2u128, 3, 5, 7]));')
            main.append(' println!("{}", widechecked::product_vec_u(vec![]));')
            main.append('}')
            (root / "src/main.rs").write_text("\n".join(main) + "\n")
            run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root,
                capture_output=True,
                text=True,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            oracle = [None if line == "-" else int(line) for line in run.stdout.splitlines()]

            port = root / "port"
            translated = subprocess.run(
                [*CLI, root / "Cargo.toml", port],
                capture_output=True,
                text=True,
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            positive = [
                "checked_u128_add", "checked_u128_sub", "checked_i128_add", "checked_i128_sub",
                "checked_u128_mul", "checked_i128_mul", "product_vec_i", "product_vec_u",
                "binary_to_decimal", "product_range_i",
            ]
            for name in positive:
                self.assertIsNone(items[name]["todo"], name)
            lines = ['test "wide checked trait arithmetic and binary conversion" {']
            cursor = 0
            case_number = 0
            def emit_option(call, expected, number):
                lines.append(f"    let r{number}: Option<(u64, u64)> = {call}")
                if expected is None:
                    lines.append(f"    match r{number} {{ .Some(_) => assert false, .None => {{}} }}")
                else:
                    lines.append(
                        f"    match r{number} {{ .Some(v) => assert v == {pair(expected)}, .None => assert false }}"
                    )
            for a, b in unsigned_cases:
                for fun in ("checked_u128_add", "checked_u128_sub", "checked_u128_mul"):
                    emit_option(f"baport.{fun}({pair(a)}, {pair(b)})", oracle[cursor], case_number)
                    cursor += 1
                    case_number += 1
            for a, b in signed_cases:
                for fun in ("checked_i128_add", "checked_i128_sub", "checked_i128_mul"):
                    emit_option(f"baport.{fun}({pair(a)}, {pair(b)})", oracle[cursor], case_number)
                    cursor += 1
                    case_number += 1
            for text in binary_cases:
                escaped = text.replace('\\', '\\\\').replace('"', '\\"')
                emit_option(f'baport.binary_to_decimal("{escaped}")', oracle[cursor], case_number)
                cursor += 1
                case_number += 1
            lines.append(f"    assert baport.product_range_i({pair(33)}) == {pair(oracle[-4])}")
            lines.append(f"    assert baport.product_vec_i([{pair(2)}, {pair(-3)}, {pair(5)}, {pair(-7)}]) == {pair(oracle[-3])}")
            lines.append(f"    assert baport.product_vec_u([{pair(2)}, {pair(3)}, {pair(5)}, {pair(7)}]) == {pair(oracle[-2])}")
            lines.append(f"    assert baport.product_vec_u([]) == {pair(oracle[-1])}")
            lines.append("}")
            test = port / "wide_checked_test.blood"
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
            self.assertEqual(cursor + 4, len(oracle))
