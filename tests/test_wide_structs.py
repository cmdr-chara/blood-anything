import json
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


def words(value):
    return value & ((1 << 64) - 1), value >> 64


def literal(name, lo, hi):
    lo0, lo1 = words(lo)
    hi0, hi1 = words(hi)
    return f"{name} {{ lo: ({lo0}u64, {lo1}u64), hi: ({hi0}u64, {hi1}u64) }}"


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class WideStructs(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output):
        subprocess.run([*CLI, source, output], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {f["name"]: f for f in report["functions"]}

    def test_unchecked_wide_counts_and_custom_neg(self):
        manifest = self.root / "Cargo.toml"
        manifest.write_text('''[package]
name = "wide_counts"
version = "0.1.0"
edition = "2024"
[profile.dev]
overflow-checks = false
''')
        (self.root / "src").mkdir()
        (self.root / "src/lib.rs").write_text("""
pub fn narrow(a: i8, b: i128) -> i8 { a >> b }
pub fn left(a: u32, b: u128) -> u32 { a << b }
struct Custom(u32);
impl std::ops::Neg for Custom {
    type Output = i128;
    fn neg(self) -> i128 { self.0 as i128 + 900 }
}
pub fn custom(x: u32) -> i128 { -Custom(x) }
pub fn explicit(x: u32) -> i128 { std::ops::Neg::neg(Custom(x)) }
""")
        port = self.root / "port"
        _, functions = self.translate(manifest, port)
        self.assertIsNone(functions["custom"]["todo"])
        self.assertIsNone(functions["explicit"]["todo"])
        (port / "counts_test.blood").write_text("""namespace baport
test "wide result uses the local Neg implementation" {
    assert custom(33u32) == (933u64, 0u64)
    assert explicit(11u32) == (911u64, 0u64)
}
test "unchecked shifts mask wide counts before narrowing" {
    assert narrow(-8i8, (18446744073709551615u64, 18446744073709551615u64)) == -1i8
    assert left(3u32, (4294967297u64, 1u64)) == 6u32
}
""")
        subprocess.run(["blood", "test", "--engine", "native", "--db", self.root / "native"],
                       cwd=port, check=True)

    def test_wide_fields_constructors_and_two_word_operations(self):
        source = self.root / "wide_structs.rs"
        source.write_text("""
#[derive(Clone, Copy)]
pub struct Wide2 {
    pub lo: u128,
    pub hi: u128,
}

impl Wide2 {
    pub const ZERO: Self = Self { lo: 0, hi: 0 };
}

pub fn construct(x: u64) -> Wide2 {
    Wide2 { lo: x as u128, hi: u128::MAX }
}

pub fn zero_or_input(x: u64) -> Wide2 {
    if x == 0 { Wide2::ZERO } else { construct(x) }
}

pub fn bitops(mut x: Wide2, y: Wide2) -> Wide2 {
    x.lo |= y.lo;
    x.hi = !x.hi;
    x
}

pub fn add(x: Wide2, y: Wide2) -> Wide2 {
    let (lo, carry) = x.lo.overflowing_add(y.lo);
    let hi = x.hi.wrapping_add(carry as u128).wrapping_add(y.hi);
    Wide2 { lo, hi }
}

pub fn shr(mut x: Wide2, n: u32) -> Wide2 {
    debug_assert!(n < 256, "wide shift overflow");
    if n == 0 { return x; }
    if n < 128 {
        x.lo >>= n;
        x.lo |= x.hi << (128 - n);
        x.hi >>= n;
    } else {
        x.lo = x.hi >> (n - 128);
        x.hi = 0;
    }
    x
}

pub fn unsigned_wide_mul(x: u128, y: u128) -> (u128, bool) {
    x.overflowing_mul(y)
}

pub fn signed_wide_mul(x: i128, y: i128) -> (i128, bool) {
    x.overflowing_mul(y)
}

pub fn unsigned_checked_add(x: u128, y: u128) -> Option<u128> {
    x.checked_add(y)
}

pub fn unsigned_checked_sub(x: u128, y: u128) -> Option<u128> {
    x.checked_sub(y)
}

pub fn unsigned_checked_mul(x: u128, y: u128) -> Option<u128> {
    x.checked_mul(y)
}

pub fn signed_abs(x: i128) -> i128 {
    x.abs()
}

pub fn unsigned_diff(x: u128, y: u128) -> u128 {
    x.abs_diff(y)
}

pub fn signed_diff(x: i128, y: i128) -> u128 {
    x.abs_diff(y)
}
""")
        port = self.root / "port"
        report, items = self.translate(source, port)
        for name in [
            "construct", "zero_or_input", "bitops", "add", "shr", "unsigned_wide_mul",
            "unsigned_checked_add", "unsigned_checked_sub", "unsigned_checked_mul",
            "signed_wide_mul", "signed_abs", "unsigned_diff", "signed_diff",
        ]:
            self.assertIsNone(items[name]["todo"], name)
        code = (port / "port.blood").read_text()
        self.assertIn("pub struct Wide2 { lo: (u64, u64), hi: (u64, u64) }", code)

        xlo = 0xFEDCBA9876543210F00DBABE12345678
        xhi = 0x0123456789ABCDEFDEADBEEFCAFEBABE
        ylo = 0x112233445566778899AABBCCDDEEFF00
        yhi = 0xFFEEDDCCBBAA99887766554433221100
        x = xlo + (xhi << 128)
        y = ylo + (yhi << 128)
        mask = (1 << 256) - 1

        def check256(var, value):
            lo, hi = value & ((1 << 128) - 1), value >> 128
            lo0, lo1 = words(lo)
            hi0, hi1 = words(hi)
            return (
                f"    assert {var}.lo.0 == {lo0}u64 && {var}.lo.1 == {lo1}u64 && "
                f"{var}.hi.0 == {hi0}u64 && {var}.hi.1 == {hi1}u64"
            )

        lines = [
            'test "wide struct operations" {',
            f"    let x = {literal('Wide2', xlo, xhi)}",
            f"    let y = {literal('Wide2', ylo, yhi)}",
            "    let sum = add(x, y)",
            check256("sum", (x + y) & mask),
            "    let bits = bitops(x, y)",
        ]
        bit_lo = xlo | ylo
        bit_hi = (~xhi) & ((1 << 128) - 1)
        lines.append(check256("bits", bit_lo + (bit_hi << 128)))
        for shift in [1, 63, 64, 65, 127, 128, 129, 191, 255]:
            lines.append(f"    let down{shift} = shr(x, {shift}u32)")
            lines.append(check256(f"down{shift}", x >> shift))
        mul_cases = [
            (0, 0),
            (1, u128_max := (1 << 128) - 1),
            ((1 << 64) - 1, (1 << 64) - 1),
            (1 << 64, 1 << 64),
            (u128_max, 2),
            (u128_max, u128_max),
            (0x8123456789ABCDEFEDCBA98765432110, 0xFEDCBA98765432100123456789ABCDEF),
        ]
        for index, (mx, my) in enumerate(mul_cases):
            mx0, mx1 = words(mx)
            my0, my1 = words(my)
            expected = (mx * my) & u128_max
            overflow = mx * my > u128_max
            ex0, ex1 = words(expected)
            lines.append(f"    let mul{index} = unsigned_wide_mul(({mx0}u64, {mx1}u64), ({my0}u64, {my1}u64))")
            lines.append(f"    assert mul{index}.0.0 == {ex0}u64 && mul{index}.0.1 == {ex1}u64 && mul{index}.1 == {str(overflow).lower()}")
            lines.append(f"    let cm{index} = unsigned_checked_mul(({mx0}u64, {mx1}u64), ({my0}u64, {my1}u64))")
            lines.append(f"    assert cm{index}.is_some() == {str(not overflow).lower()}")
            lines.append(f"    let cmv{index} = cm{index}.unwrap_or((0u64, 0u64))")
            if not overflow:
                lines.append(f"    assert cmv{index}.0 == {ex0}u64 && cmv{index}.1 == {ex1}u64")
        add_cases = [
            (u128_max, 0, True),
            (u128_max, 1, False),
            ((1 << 64) - 1, 1, True),
            ((1 << 127), (1 << 127) - 1, True),
        ]
        for index, (ax, ay, ok) in enumerate(add_cases):
            ax0, ax1 = words(ax)
            ay0, ay1 = words(ay)
            expected = ax + ay
            ex0, ex1 = words(expected)
            lines.append(f"    let ca{index} = unsigned_checked_add(({ax0}u64, {ax1}u64), ({ay0}u64, {ay1}u64))")
            lines.append(f"    assert ca{index}.is_some() == {str(ok).lower()}")
            lines.append(f"    let cav{index} = ca{index}.unwrap_or((0u64, 0u64))")
            if ok:
                lines.append(f"    assert cav{index}.0 == {ex0}u64 && cav{index}.1 == {ex1}u64")
            lines.append(f"    let cs{index} = unsigned_checked_sub(({ax0}u64, {ax1}u64), ({ay0}u64, {ay1}u64))")
            sub_ok = ax >= ay
            lines.append(f"    assert cs{index}.is_some() == {str(sub_ok).lower()}")
            lines.append(f"    let csv{index} = cs{index}.unwrap_or((0u64, 0u64))")
            if sub_ok:
                sx0, sx1 = words(ax - ay)
                lines.append(f"    assert csv{index}.0 == {sx0}u64 && csv{index}.1 == {sx1}u64")
        def signed_bits(value):
            return value % (1 << 128)
        def wide_input(value):
            low, high = words(signed_bits(value))
            return f"({low}u64, {high}u64)"
        signed_mul_cases = [
            (0, 0), (1, (1 << 127) - 1), (-1, (1 << 127) - 1),
            (1 << 64, 1 << 64), (-(1 << 64), 1 << 64),
            (-(1 << 127), -1), (-(1 << 127), 1),
            ((1 << 100) + 3, -((1 << 27) + 5)),
        ]
        for index, (mx, my) in enumerate(signed_mul_cases):
            raw = mx * my
            expected = signed_bits(raw)
            ex0, ex1 = words(expected)
            overflow = raw < -(1 << 127) or raw > (1 << 127) - 1
            lines.append(f"    let sm{index} = signed_wide_mul({wide_input(mx)}, {wide_input(my)})")
            lines.append(f"    assert sm{index}.0.0 == {ex0}u64 && sm{index}.0.1 == {ex1}u64 && sm{index}.1 == {str(overflow).lower()}")
        for index, value in enumerate([0, 1, -1, (1 << 127) - 1, -(1 << 127) + 1]):
            expected = abs(value)
            ex0, ex1 = words(expected)
            lines.append(f"    let ab{index} = signed_abs({wide_input(value)})")
            lines.append(f"    assert ab{index}.0 == {ex0}u64 && ab{index}.1 == {ex1}u64")
        diff_cases = [
            (0, 1),
            (1, 0),
            (-(1 << 127), (1 << 127) - 1),
            (-5, 7),
        ]
        for index, (dx, dy) in enumerate(diff_cases):
            expected = abs(dx - dy)
            ex0, ex1 = words(expected)
            lines.append(f"    let sd{index} = signed_diff({wide_input(dx)}, {wide_input(dy)})")
            lines.append(f"    assert sd{index}.0 == {ex0}u64 && sd{index}.1 == {ex1}u64")
        for index, (dx, dy) in enumerate([(0, 1), (u128_max, 0), ((1 << 64) - 1, 1 << 64)]):
            expected = abs(dx - dy)
            ex0, ex1 = words(expected)
            lines.append(f"    let ud{index} = unsigned_diff({wide_input(dx)}, {wide_input(dy)})")
            lines.append(f"    assert ud{index}.0 == {ex0}u64 && ud{index}.1 == {ex1}u64")
        lines.append("}")
        (port / "wide_test.blood").write_text("namespace baport\n\n" + "\n".join(lines) + "\n")
        subprocess.run(["blood", "test"], cwd=port, check=True)
        self.assertEqual(report["blocked"], 0)


    def test_integer_debug_assert_eq_and_negative_cases(self):
        source = self.root / "debug_asserts.rs"
        source.write_text("""
pub fn exact_cast(x: i32) -> f32 {
    debug_assert_eq!(x as f32 as i32, x, "inexact float cast");
    x as f32
}

pub fn float_equality(x: f32) -> f32 {
    debug_assert_eq!(x, x);
    x
}

pub fn dynamic_message(x: i32) -> i32 {
    debug_assert_eq!(x, x, "value {x}");
    x
}
""")
        _, items = self.translate(source, self.root / "assert-port")
        self.assertIsNone(items["exact_cast"]["todo"])
        self.assertIsNone(items["float_equality"]["todo"])
        self.assertIsNone(items["dynamic_message"]["todo"])

    def test_nested_aggregate_constants(self):
        source = self.root / "wide_nested.rs"
        source.write_text("""
#[derive(Clone, Copy)]
pub struct Inner {
    pub lo: u128,
}

#[derive(Clone, Copy)]
pub struct Outer {
    pub lo: u128,
    pub inner: Inner,
}

impl Outer {
    pub const ZERO: Self = Self {
        lo: 0x0123456789abcdeffedcba9876543210,
        inner: Inner { lo: 0xffeeddccbbaa99887766554433221100 },
    };
}

pub fn nested() -> Outer {
    Outer::ZERO
}

pub fn borrowed(x: &u128) -> u128 {
    *x
}
""")
        port = self.root / "negative-port"
        _, items = self.translate(source, port)
        self.assertIsNone(items["nested"]["todo"])
        self.assertIsNone(items["borrowed"]["todo"])
        outer_lo = 0x0123456789abcdeffedcba9876543210
        inner_lo = 0xffeeddccbbaa99887766554433221100
        outer0, outer1 = words(outer_lo)
        inner0, inner1 = words(inner_lo)
        (port / "nested_test.blood").write_text(
            "namespace baport\n\n"
            "test \"nested wide aggregate constant\" {\n"
            "    let x = nested()\n"
            f"    assert x.lo.0 == {outer0}u64 && x.lo.1 == {outer1}u64\n"
            f"    assert x.inner.lo.0 == {inner0}u64 && x.inner.lo.1 == {inner1}u64\n"
            "}\n"
        )
        subprocess.run(["blood", "test"], cwd=port, check=True)
