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
class TypedCustomOperatorTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_real_point_subtraction_differentially(self):
        source = self.root / "point_ops.rs"
        source.write_text("""
use std::ops::Sub;
#[derive(Clone, Debug, PartialEq)]
pub struct Point { pub x: f64, pub y: f64 }
impl Point {
    pub fn new(x: f64, y: f64) -> Point { Point { x, y } }
    pub fn consecutive_orientation(&self, b: &Point, c: &Point) -> f64 {
        let p1 = b - self;
        let p2 = c - self;
        p1.cross_prod(&p2)
    }
    pub fn cross_prod(&self, other: &Point) -> f64 {
        self.x * other.y - self.y * other.x
    }
}
impl Sub for &Point {
    type Output = Point;
    fn sub(self, other: Self) -> Point {
        let x = self.x - other.x;
        let y = self.y - other.y;
        Point::new(x, y)
    }
}
pub fn point_real(n: i32) -> i32 {
    let a = Point::new(n as f64, 1.0);
    let b = Point::new(1.0, 2.0);
    let c = Point::new(2.0, 1.0);
    (a.consecutive_orientation(&b, &c) * 1000.0) as i32
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        # Derived implementations are reported separately from source bodies.
        self.assertEqual(report["blocked"], 0)
        derived = {item["name"]: item for item in report["derived"]}
        self.assertIsNone(derived["Point_fmt_debug"]["todo"])
        port = self.root / "port"
        (port / "point_test.blood").write_text("""namespace baport
test "derived Point preserves floating coordinates" {
    let p = Point_new(-0.0, 1.25)
    assert Point_fmt_debug(p) == "Point { x: -0.0, y: 1.25 }"
}
""")
        result = subprocess.check_output(
            ["blood", "test", "point_test.blood", "--engine", "native",
             "--db", self.root / "point.db"],
            cwd=port, text=True, stderr=subprocess.STDOUT,
            env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
        )
        self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", result)
        self.assertEqual(report["verified_symbols"], ["point_real"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["Point_consecutive_orientation"]["todo"])
        self.assertIsNone(items["_Point_sub"]["todo"])

    def test_operand_effects_keep_left_to_right_order(self):
        source = self.root / "operator_order.rs"
        source.write_text("""
use std::ops::Sub;
#[derive(Copy, Clone)]
struct Scalar(i32);
impl Sub for Scalar {
    type Output = Scalar;
    fn sub(self, other: Self) -> Scalar { Scalar(self.0 - other.0) }
}
pub fn ordered(n: i32) -> i32 {
    let mut order = 0i32;
    let small = ((n % 50) + 50) % 50;
    let value = ({ order = order * 10 + 1; Scalar(small) })
        - ({ order = order * 10 + 2; Scalar(1) });
    order.wrapping_mul(100).wrapping_add(value.0 % 10)
}
""")
        report, _ = self.translate(source, self.root / "order_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["ordered"])
        self.assertEqual(report["verified_samples"], 32)

    def test_unary_neg_and_not_dispatch_differentially(self):
        source = self.root / "unary_ops.rs"
        source.write_text("""
use std::ops::{Neg, Not};
#[derive(Copy, Clone)]
pub struct V(pub i32);
impl Neg for V {
    type Output = V;
    fn neg(self) -> V { V(self.0.wrapping_neg()) }
}
impl Not for V {
    type Output = V;
    fn not(self) -> V { V(!self.0) }
}
fn generic_neg<T: Neg<Output = T>>(value: T) -> T { -value }
fn generic_not<T: Not<Output = T>>(value: T) -> T { !value }
pub fn direct(n: i32) -> i32 {
    (-V(n)).0.wrapping_add((!V(n)).0)
}
pub fn generic_caller(n: i32) -> i32 {
    generic_neg(V(n)).0.wrapping_add(generic_not(V(n)).0)
}
pub fn effect_once(n: i32) -> i32 {
    let mut order = 1i32;
    let value = -({ order = order.wrapping_mul(10).wrapping_add(2); V(n) });
    order.wrapping_mul(100000).wrapping_add(value.0)
}
pub struct G<T>(pub T);
impl<T> Neg for G<T> {
    type Output = G<T>;
    fn neg(self) -> G<T> { panic!("unused") }
}
pub fn generic_impl(n: i32) -> i32 {
    (-G(n)).0
}
""")
        port = self.root / "unary_port"
        report, items = self.translate(source, port, "--verify", "--edges")
        blocked = {name: f["todo"] for name, f in items.items() if f["todo"]}
        self.assertEqual(blocked, {"generic_impl": "generic unary operation"})
        symbols = ["direct", "generic_caller", "effect_once"]
        self.assertCountEqual(report["verified_symbols"], symbols)
        self.assertEqual(report["verified_samples"], len(symbols) * 32)
        with (port / "module.blood").open("a") as module:
            module.write("""
namespace baport

test "direct generic unary operator bodies" {
    assert generic_neg<i32>(7) == -7
    assert generic_not<i32>(7) == ~7
    assert generic_neg<i32>(2147483647) == -2147483647
    let a = generic_neg__V(V { field0: 7 })
    let b = generic_not__V(V { field0: 7 })
    assert a.field0 == -7
    assert b.field0 == ~7
    assert generic_caller(7) == -15
}
""")
        self.check_unary_module(port)

    def test_const_generic_neg_not_once(self):
        source = self.root / "masks.rs"
        source.write_text("""
use std::ops::{Neg, Not};

#[derive(Clone, Copy)]
pub struct Masked<const MASK: u8> { pub flags: u8 }

impl<const MASK: u8> Not for Masked<MASK> {
    type Output = u8;
    fn not(self) -> Self::Output { (!self.flags) & MASK }
}

impl<const MASK: u8> Neg for Masked<MASK> {
    type Output = i16;
    fn neg(self) -> Self::Output { -(self.flags as i16) }
}

fn next_masked(order: &mut u64, flags: u8) -> Masked<15> {
    *order += 1;
    Masked { flags }
}

pub fn once_not(flags: u8) -> u64 {
    let mut order = 0u64;
    let value = !next_masked(&mut order, flags);
    order * 256 + value as u64
}

pub fn once_neg(flags: u8) -> i64 {
    let mut order = 0u64;
    let value = -next_masked(&mut order, flags);
    order as i64 * 256 + value as i64
}

pub fn flip_masked<const MASK: u8>(x: Masked<MASK>) -> u8 { !x }
pub fn negate_masked<const MASK: u8>(x: Masked<MASK>) -> i16 { -x }

pub fn caller(flags: u8) -> i32 {
    let x = Masked::<15> { flags };
    flip_masked::<15>(x) as i32 + negate_masked::<15>(x) as i32
}

pub struct Typed<T> { pub value: T }
impl<T> Not for Typed<T> {
    type Output = bool;
    fn not(self) -> Self::Output { false }
}
pub fn typed_probe<T>(x: Typed<T>) -> bool { !x }
""")
        port = self.root / "mask_port"
        report, items = self.translate(source, port, "--verify", "--edges")
        blocked = {name: item["todo"] for name, item in items.items() if item["todo"]}
        self.assertEqual(blocked, {"typed_probe": "generic unary operation"})
        self.assertCountEqual(report["verified_symbols"], ["caller", "once_neg", "once_not"])
        self.assertEqual(report["verified_samples"], 96)
        with (port / "module.blood").open("a") as module:
            module.write("""
namespace baport

struct Const3 {}
impl BaConst_u8 for Const3 { fn value() -> u8 { 3 } }
test "const unary operators with different result types" {
    assert flip_masked__15(Masked<BaConst_u8_15> { flags: 5u8 }) == 10u8
    assert negate_masked__15(Masked<BaConst_u8_15> { flags: 255u8 }) == -255i16
    let x: Masked<Const3> = Masked<Const3> { flags: 5u8 }
    let y: Masked<Const3> = Masked<Const3> { flags: 255u8 }
    assert flip_masked<Const3>(move x) == 2u8
    assert negate_masked<Const3>(move y) == -255i16
    assert caller(5u8) == 5i32
}
""")
        self.check_unary_module(port)

    def check_unary_module(self, port):
        checked = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", self.root / "check.db"],
            cwd=port,
            check=True,
            capture_output=True,
            text=True,
        )
        check_report = json.loads(checked.stdout)
        self.assertTrue(check_report["ok"])
        self.assertEqual(check_report["diagnostics"], [])
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.root / "native.db"],
            cwd=port,
            env=env,
            check=True,
            capture_output=True,
            text=True,
        )
        self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", result.stdout)

    def test_custom_index_is_not_emitted_as_builtin_indexing(self):
        source = self.root / "custom_index.rs"
        source.write_text("""
struct Pair(i32, i32);
pub fn read(pair: &Pair, n: i32) -> i32 {
    pair[n as usize]
}
impl std::ops::Index<usize> for Pair {
    type Output = i32;
    fn index(&self, index: usize) -> &Self::Output {
        if index == 0 { &self.0 } else { &self.1 }
    }
}
pub fn read_wrapped(n: i32) -> i32 {
    let small = ((n % 50) + 50) % 50;
    let pair = Pair(small, small + 1);
    read(&pair, small % 2)
}
""")
        output = self.root / "index_port"
        subprocess.run([*CLI, source, output, "--verify", "--edges"], check=True)
        report = json.loads((output / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        self.assertIsNone(items["read"]["todo"])
        self.assertIsNone(items["Pair_index"]["todo"])
        self.assertEqual(report["verified_symbols"], ["read_wrapped"])
        self.assertEqual(report["verified_samples"], 32)


if __name__ == "__main__":
    unittest.main()
