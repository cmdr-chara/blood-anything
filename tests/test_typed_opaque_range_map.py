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
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]
SKILL = ROOT / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


SOURCE = r'''
pub fn numbers() -> impl Iterator<Item = i32> {
    (1..6).map(|i| i + 1)
}
pub fn sum_loop() -> i32 {
    let mut out = 0i32;
    for x in numbers() {
        out += x;
    }
    out
}
pub fn numbers_dynamic(lo: i32, hi: i32) -> impl Iterator<Item = i32> {
    (lo..hi).map(|i| i + 1)
}
pub fn sum_dynamic(lo: i32, hi: i32, calls: &mut i32) -> i32 {
    let mut out = 0i32;
    for x in numbers_dynamic({ *calls += 1; lo }, { *calls += 1; hi }) {
        out += x;
    }
    out
}
pub fn identity<T>(x: T) -> T { x }
pub fn identity_numbers_u64(lo: u64, hi: u64) -> impl Iterator<Item = u64> {
    (lo..hi).map(|i| i)
}
pub fn sum_u64(lo: u64, hi: u64) -> u64 {
    let mut out = 0u64;
    for x in identity_numbers_u64(lo, hi) {
        out += x;
    }
    out
}
pub fn inclusive_dynamic(lo: i32, hi: i32) -> impl Iterator<Item = i32> {
    (lo..=hi).map(|i| i)
}
pub fn count_inclusive_dynamic(lo: i32, hi: i32) -> u64 {
    let mut n = 0u64;
    for _x in inclusive_dynamic(lo, hi) { n += 1; }
    n
}
pub fn inclusive_numbers() -> impl Iterator<Item = i32> {
    (1..=3).map(|i| i)
}
pub fn inclusive_sum() -> i32 {
    let mut out = 0;
    for x in inclusive_numbers() { out += x; }
    out
}

pub fn plus_one() -> impl Iterator<Item = i32> {
    (1..4).map(|i| i + 1)
}
pub fn plus_two() -> impl Iterator<Item = i32> {
    (1..4).map(|i| i + 2)
}
pub fn sum_plus_one() -> i32 {
    let mut out = 0;
    for x in plus_one() { out += x; }
    out
}
pub fn sum_plus_two() -> i32 {
    let mut out = 0;
    for x in plus_two() { out += x; }
    out
}
pub fn early_break() -> i32 {
    let mut out = 0;
    for x in plus_two() {
        if x > 4 { break; }
        out += x;
    }
    out
}
pub fn effect_break(calls: &mut i32) -> i32 {
    let mut out = 0;
    for x in plus_two() {
        *calls += 1;
        if x > { *calls += 1; 4 } { break; }
        out += x;
    }
    out
}

#[derive(Copy, Clone)]
pub enum ProbeLevel { Error = 1, Warn, Info, Debug, Trace }
impl ProbeLevel {
    pub fn from_usize(x: usize) -> Option<Self> {
        match x {
            1 => Some(Self::Error),
            2 => Some(Self::Warn),
            3 => Some(Self::Info),
            4 => Some(Self::Debug),
            5 => Some(Self::Trace),
            _ => None,
        }
    }
    pub fn iter() -> impl Iterator<Item = Self> {
        (1..6).map(|i| Self::from_usize(i).unwrap())
    }
}
#[derive(Copy, Clone)]
pub enum ProbeFilter { Off, Error, Warn, Info, Debug, Trace }
impl ProbeFilter {
    pub fn from_usize(x: usize) -> Option<Self> {
        match x {
            0 => Some(Self::Off),
            1 => Some(Self::Error),
            2 => Some(Self::Warn),
            3 => Some(Self::Info),
            4 => Some(Self::Debug),
            5 => Some(Self::Trace),
            _ => None,
        }
    }
    pub fn iter() -> impl Iterator<Item = Self> {
        (0..6).map(|i| Self::from_usize(i).unwrap())
    }
}
pub fn level_probe() -> usize {
    let mut out = 0usize;
    for x in ProbeLevel::iter() { out = out * 10 + x as usize; }
    out
}
pub fn filter_probe() -> usize {
    let mut out = 1usize;
    for x in ProbeFilter::iter() { out = out * 10 + x as usize; }
    out
}


pub fn first_plus_one() -> Option<i32> {
    plus_one().next()
}
pub fn interleaved_closures() -> i32 {
    let mut a = plus_one();
    let mut b = plus_two();
    let mut out = 0;
    if let Some(x) = a.next() { out = out * 10 + x; }
    if let Some(x) = b.next() { out = out * 10 + x; }
    if let Some(x) = a.next() { out = out * 10 + x; }
    if let Some(x) = b.next() { out = out * 10 + x; }
    out
}
fn explode_on_two(x: i32) -> i32 {
    if x == 2 { panic!("two") }
    x + 10
}
pub fn panic_numbers() -> impl Iterator<Item = i32> {
    (1..4).map(|i| explode_on_two(i))
}
pub fn panic_first() -> Option<i32> {
    panic_numbers().next()
}
pub fn panic_second() -> Option<i32> {
    let mut it = panic_numbers();
    let _ = it.next();
    it.next()
}

pub fn unwrap_none_numbers() -> impl Iterator<Item = i32> {
    (0..1).map(|_| None::<i32>.unwrap())
}
pub fn unwrap_none_first() -> Option<i32> {
    unwrap_none_numbers().next()
}

pub fn generic_first<T: Iterator<Item = i32>>(mut it: T) -> Option<i32> {
    it.next()
}
pub fn generic_second<T: Iterator<Item = i32>>(mut it: T) -> Option<i32> {
    let _ = it.next();
    it.next()
}
pub fn generic_first_plus_one() -> Option<i32> {
    generic_first(plus_one())
}
pub fn generic_first_plus_two() -> Option<i32> {
    generic_first(plus_two())
}
pub fn generic_range_first() -> Option<i32> {
    generic_first(1..4)
}
pub fn generic_range_empty() -> Option<i32> {
    generic_first(1..1)
}
pub fn generic_range_reversed() -> Option<i32> {
    generic_first(4..1)
}
pub fn generic_range_second() -> Option<i32> {
    generic_second(1..4)
}
pub fn generic_range_second_end() -> Option<i32> {
    generic_second(1..2)
}


pub fn ufcs_first<T: Iterator<Item = i32>>(mut it: T) -> Option<i32> {
    Iterator::next(&mut it)
}
pub fn forward_first<T: Iterator<Item = i32>>(it: T) -> Option<i32> {
    generic_first(it)
}
pub fn forward_second<T: Iterator<Item = i32>>(it: T) -> Option<i32> {
    generic_second(it)
}
pub fn partial_effect<T: Iterator<Item = i32>>(mut it: T, calls: &mut i32) -> i32 {
    *calls += 1;
    let a = Iterator::next(&mut it);
    *calls += 1;
    if a == Some(1) { 10 } else { 20 }
}
pub struct PanicAfterFirst(i32);
impl Iterator for PanicAfterFirst {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.0 == 0 {
            self.0 = 1;
            Some(1)
        } else {
            panic!("iterator advanced too far")
        }
    }
}
pub fn range_ufcs() -> Option<i32> {
    ufcs_first(1..4)
}
pub fn range_forward() -> Option<i32> {
    forward_first(1..4)
}
pub fn one_witness_forward_second() -> Option<i32> {
    forward_second(OneWitness(0))
}
pub fn two_witness_forward_second() -> Option<i32> {
    forward_second(TwoWitness(0))
}
pub fn partial_panic_after_first(calls: &mut i32) -> i32 {
    partial_effect(PanicAfterFirst(0), calls)
}

pub struct OneWitness(i32);
impl Iterator for OneWitness {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.0 == 0 {
            self.0 = 1;
            Some(7)
        } else if self.0 == 1 {
            self.0 = 2;
            Some(8)
        } else {
            None
        }
    }
}
pub struct TwoWitness(i32);
impl Iterator for TwoWitness {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.0 == 0 {
            self.0 = 1;
            Some(70)
        } else if self.0 == 1 {
            self.0 = 2;
            Some(80)
        } else {
            None
        }
    }
}
pub fn one_witness_first() -> Option<i32> {
    generic_first(OneWitness(0))
}
pub fn two_witness_first() -> Option<i32> {
    generic_first(TwoWitness(0))
}
pub fn one_witness_second() -> Option<i32> {
    generic_second(OneWitness(0))
}
pub fn two_witness_second() -> Option<i32> {
    generic_second(TwoWitness(0))
}

fn local_ref_input(x: &i32) -> i32 { *x }
pub fn reject_ref_input() -> impl Iterator<Item = i32> {
    (1..3).map(|i| local_ref_input(&i))
}
pub fn use_reject_ref_input() -> Option<i32> {
    reject_ref_input().next()
}
fn local_drop_output(x: i32) -> String { x.to_string() }
pub fn reject_drop_output() -> impl Iterator<Item = String> {
    (1..3).map(|i| local_drop_output(i))
}
pub fn use_reject_drop_output() -> Option<String> {
    reject_drop_output().next()
}


#[derive(Copy, Clone)]
struct HiddenCopy(i32);
pub fn custom_opaque() -> impl Copy { HiddenCopy(1) }
pub fn custom_opaque_local() {
    let x = custom_opaque();
    let _y = x;
}

pub fn wide_numbers() -> impl Iterator<Item = u128> {
    (1u128..3u128).map(|i| i)
}
pub fn wide_sum() -> u128 {
    let mut out = 0;
    for x in wide_numbers() { out += x; }
    out
}
pub fn capturing(scale: i32) -> impl Iterator<Item = i32> {
    (1..3).map(move |i| i + scale)
}
pub fn capturing_sum(scale: i32) -> i32 {
    let mut out = 0;
    for x in capturing(scale) { out += x; }
    out
}
pub fn capture_mut() -> impl Iterator<Item = i32> {
    let mut n = 0i32;
    (0..2).map(move |i| { n += 1; i + n })
}
pub fn indirect() -> impl Iterator<Item = i32> {
    let f = |i| i + 1;
    (1..4).map(f)
}
'''

ORACLE_MAIN = r'''
fn main() {
    assert_eq!(sum_loop(), 20);
    let mut calls = 0;
    assert_eq!(sum_dynamic(2, 5, &mut calls), 12);
    assert_eq!(calls, 2);
    assert_eq!(sum_dynamic(5, 2, &mut calls), 0);
    assert_eq!(calls, 4);
    assert_eq!(sum_dynamic(3, 3, &mut calls), 0);
    assert_eq!(calls, 6);
    assert_eq!(sum_u64(u64::MAX - 1, u64::MAX), u64::MAX - 1);
    assert_eq!(sum_u64(3, 3), 0);
    assert_eq!(inclusive_sum(), 6);
    assert_eq!(count_inclusive_dynamic(i32::MAX - 1, i32::MAX), 2);
    assert_eq!(count_inclusive_dynamic(3, 2), 0);
    assert_eq!(identity(41i32) + 1, 42);
    assert_eq!(identity((2u8, 3u8)), (2, 3));
    assert_eq!(sum_plus_one(), 9);
    assert_eq!(sum_plus_two(), 12);
    assert_eq!(early_break(), 7);
    let mut break_calls = 0;
    assert_eq!(effect_break(&mut break_calls), 7);
    assert_eq!(break_calls, 6);
    assert_eq!(level_probe(), 12345);
    assert_eq!(filter_probe(), 1012345);
    assert_eq!(first_plus_one(), Some(2));
    assert_eq!(interleaved_closures(), 2334);
    assert_eq!(panic_first(), Some(11));
    assert!(std::panic::catch_unwind(|| panic_second()).is_err());
    assert!(std::panic::catch_unwind(|| unwrap_none_first()).is_err());
    assert_eq!(generic_range_first(), Some(1));
    assert_eq!(generic_range_empty(), None);
    assert_eq!(generic_range_reversed(), None);
    assert_eq!(generic_range_second(), Some(2));
    assert_eq!(generic_range_second_end(), None);
    assert_eq!(one_witness_first(), Some(7));
    assert_eq!(two_witness_first(), Some(70));
    assert_eq!(one_witness_second(), Some(8));
    assert_eq!(two_witness_second(), Some(80));
    assert_eq!(range_ufcs(), Some(1));
    assert_eq!(range_forward(), Some(1));
    assert_eq!(one_witness_forward_second(), Some(8));
    assert_eq!(two_witness_forward_second(), Some(80));
    let mut partial_calls = 0;
    assert_eq!(partial_panic_after_first(&mut partial_calls), 10);
    assert_eq!(partial_calls, 2);
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedOpaqueRangeMap(unittest.TestCase):
    def test_opaque_captureless_range_map_state(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "opaque.rs"
            source.write_text(SOURCE)
            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle-bin"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2021", oracle, "-o", binary],
                check=True,
            )
            subprocess.run([binary], check=True)

            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            positive = {
                "numbers",
                "sum_loop",
                "numbers_dynamic",
                "sum_dynamic",
                "identity",
                "identity_numbers_u64",
                "sum_u64",
                "inclusive_dynamic",
                "count_inclusive_dynamic",
                "inclusive_numbers",
                "inclusive_sum",
                "wide_numbers",
                "plus_one",
                "plus_two",
                "sum_plus_one",
                "sum_plus_two",
                "early_break",
                "effect_break",
                "ProbeLevel_from_usize",
                "ProbeLevel_iter",
                "ProbeFilter_from_usize",
                "ProbeFilter_iter",
                "level_probe",
                "filter_probe",
                "first_plus_one",
                "interleaved_closures",
                "explode_on_two",
                "panic_numbers",
                "panic_first",
                "panic_second",
                "unwrap_none_numbers",
                "unwrap_none_first",
                "generic_first",
                "generic_range_first",
                "generic_range_empty",
                "generic_range_reversed",
                "generic_second",
                "generic_range_second",
                "generic_range_second_end",
                "OneWitness_next",
                "TwoWitness_next",
                "one_witness_first",
                "two_witness_first",
                "one_witness_second",
                "two_witness_second",
                "ufcs_first",
                "forward_first",
                "forward_second",
                "partial_effect",
                "PanicAfterFirst_next",
                "range_ufcs",
                "range_forward",
                "one_witness_forward_second",
                "two_witness_forward_second",
                "partial_panic_after_first",
            }
            for name in positive:
                self.assertIsNone(items[name]["todo"], name)
            for name in {
                "wide_sum",
                "capturing",
                "capturing_sum",
                "capture_mut",
                "indirect",
                "generic_first_plus_one",
                "generic_first_plus_two",
                "use_reject_ref_input",
                "use_reject_drop_output",
                "custom_opaque_local",
            }:
                self.assertIsNotNone(items[name]["todo"], name)
            blood = (port / "port.blood").read_text()
            self.assertIn("pub fn numbers() -> Ext_std__iter__Map<(i32, i32), ()>", blood)
            self.assertIn(".iter).0 += 1", blood)
            self.assertIn("pub fn generic_first<T: BaTrait_std_iter_Iterator<i32>>(move it: T) -> Option<i32>", blood)
            self.assertIn("impl BaTrait_std_iter_Iterator<i32> for (i32, i32)", blood)

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            (port / "behavior.blood").write_text('''namespace baport

test "opaque captureless range map matches rust" {
    assert sum_loop() == 20
    let calls = 0
    assert sum_dynamic(2, 5, mut calls) == 12
    assert calls == 2
    assert sum_dynamic(5, 2, mut calls) == 0
    assert calls == 4
    assert sum_dynamic(3, 3, mut calls) == 0
    assert calls == 6
    assert sum_u64(18446744073709551614u64, 18446744073709551615u64) == 18446744073709551614u64
    assert sum_u64(3u64, 3u64) == 0u64
    assert inclusive_sum() == 6
    assert count_inclusive_dynamic(2147483646, 2147483647) == 2u64
    assert count_inclusive_dynamic(3, 2) == 0u64
    assert identity(41i32) + 1i32 == 42i32
    assert generic_first<(i32, i32)>(move (1, 4)) == Option<i32>.Some(1)
    assert generic_first<(i32, i32)>(move (1, 1)) == Option<i32>.None
    assert generic_first<(i32, i32)>(move (4, 1)) == Option<i32>.None
    assert generic_range_first() == Option<i32>.Some(1)
    assert generic_range_empty() == Option<i32>.None
    assert generic_range_reversed() == Option<i32>.None
    assert generic_second<(i32, i32)>(move (1, 4)) == Option<i32>.Some(2)
    assert generic_second<(i32, i32)>(move (1, 2)) == Option<i32>.None
    assert generic_range_second() == Option<i32>.Some(2)
    assert generic_range_second_end() == Option<i32>.None
    assert one_witness_first() == Option<i32>.Some(7)
    assert two_witness_first() == Option<i32>.Some(70)
    assert one_witness_second() == Option<i32>.Some(8)
    assert two_witness_second() == Option<i32>.Some(80)
    assert ufcs_first<(i32, i32)>(move (1, 4)) == Option<i32>.Some(1)
    assert forward_first<(i32, i32)>(move (1, 4)) == Option<i32>.Some(1)
    assert forward_second<(i32, i32)>(move (2, 4)) == Option<i32>.Some(3)
    assert range_ufcs() == Option<i32>.Some(1)
    assert range_forward() == Option<i32>.Some(1)
    assert one_witness_forward_second() == Option<i32>.Some(8)
    assert two_witness_forward_second() == Option<i32>.Some(80)
}

test "partial generic next does not drain or trap" {
    let calls = 0
    assert partial_panic_after_first(mut calls) == 10
    assert calls == 2
    assert partial_effect<(i32, i32)>(move (1, 4), mut calls) == 10
    assert partial_effect<(i32, i32)>(move (4, 1), mut calls) == 20
    assert calls == 6
}

test "distinct closures early break and local unwrap match rust" {
    assert sum_plus_one() == 9
    assert sum_plus_two() == 12
    assert early_break() == 7
    let calls = 0
    assert effect_break(mut calls) == 7
    assert calls == 6
    assert level_probe() == 12345u64
    assert filter_probe() == 1012345u64
}

test "terminal next keeps closure identity and panic effects" {
    assert first_plus_one() == Option<i32>.Some(2)
    assert interleaved_closures() == 2334
    assert panic_first() == Option<i32>.Some(11)
}
''')
            db = root / "native" / "native.db"
            db.parent.mkdir()
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(db)],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=4 passed=4 failed=0 skipped=0 refused=0", result.stdout + result.stderr)

            (port / "panic.blood").write_text('''namespace baport

test "panic inside closure traps" {
    let _ = panic_second()
}

test "unwrap none inside closure traps" {
    let _ = unwrap_none_first()
}
''')
            panic_db = root / "panic-native" / "panic.db"
            panic_db.parent.mkdir()
            for panic_test, function in (
                ("panic inside closure traps", "panic_second"),
                ("unwrap none inside closure traps", "unwrap_none_first"),
            ):
                trapped = subprocess.run(
                    [
                        "blood",
                        "test",
                        panic_test,
                        "--engine",
                        "native",
                        "--db",
                        str(panic_db),
                    ],
                    cwd=port,
                    env=env,
                    capture_output=True,
                    text=True,
                )
                self.assertNotEqual(trapped.returncode, 0, trapped.stdout + trapped.stderr)
                self.assertIn(
                    f"blood trap: assertion_failed in baport:baport.{function} ",
                    trapped.stdout + trapped.stderr,
                    panic_test,
                )

    def test_closure_coercions_are_not_zero_sized_machine_values(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dep = root / "dep"
            app = root / "app"
            (dep / "src").mkdir(parents=True)
            (app / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text(
                '[package]\nname = "coercedep"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (dep / "src/lib.rs").write_text('''
pub fn invoke_fn(f: fn(i32) -> i32) -> i32 { f(3) }
pub fn invoke_dyn(f: &dyn Fn(i32) -> i32) -> i32 { f(3) }
''')
            (app / "Cargo.toml").write_text(
                '[package]\nname = "coerceapp"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\ncoercedep = { path = "../dep" }\n'
            )
            (app / "src/lib.rs").write_text('''
pub fn closure_fnptr() -> i32 { coercedep::invoke_fn(|i| i + 1) }
pub fn closure_dyn() -> i32 { coercedep::invoke_dyn(&|i| i + 2) }
''')
            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNotNone(items["closure_fnptr"]["todo"])
            self.assertIsNotNone(items["closure_dyn"]["todo"])


if __name__ == "__main__":
    unittest.main()
