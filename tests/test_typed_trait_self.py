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


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedTraitSelf(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {f["rust"]: f for f in report["functions"]}

    def test_trait_self_operations_and_projection(self):
        source = self.root / "traits.rs"
        source.write_text("""
#[derive(Copy, Clone)]
pub struct Small(pub i32, pub u8);
pub struct E(pub i32);

pub trait Double: Copy {
    fn value(&self) -> i32;
    fn make(x: i32) -> Self;
    fn doubled(&self) -> Self { Self::make(self.value().wrapping_mul(2)) }
    fn plus(&self, n: i32) -> i32 { self.value().wrapping_add(n) }
    fn early(&self, n: i32) -> i32 {
        if n < 0 { return 0 }
        self.value().wrapping_add(n)
    }
}
impl Double for Small {
    fn value(&self) -> i32 { self.0 }
    fn make(x: i32) -> Self { Small(x, 0) }
}

pub trait Pixelish: Copy {
    type Part: Copy;
    fn first_part(&self) -> Self::Part;
    fn pair_part(&self) -> (Self::Part, Self::Part) {
        let x = self.first_part();
        (x, x)
    }
    fn optional_part(&self) -> Option<Self::Part> { Some(self.first_part()) }
}
impl Pixelish for Small {
    type Part = u8;
    fn first_part(&self) -> u8 { self.1 }
}

pub trait Bump: Copy {
    fn bump(&mut self) -> i32;
    fn twice_bump(&mut self) -> i32 { self.bump().wrapping_mul(10).wrapping_add(self.bump()) }
}
impl Bump for Small {
    fn bump(&mut self) -> i32 { self.0 = self.0.wrapping_add(1); self.0 }
}

pub trait Ordered: Copy {
    fn recorded(&self, x: i32, y: i32) -> i32;
    fn ordered_args(&self, state: &mut i32) -> i32 {
        self.recorded({ *state = (*state).wrapping_add(1); *state }, { *state = (*state).wrapping_mul(3); *state })
    }
}
impl Ordered for Small {
    fn recorded(&self, x: i32, y: i32) -> i32 { x.wrapping_mul(10).wrapping_add(y) }
}

pub trait Fallible: Copy {
    fn read_positive(&self) -> Result<i32, E>;
    fn plus_positive(&self, n: i32) -> Result<i32, E> { Ok(self.read_positive()?.wrapping_add(n)) }
}
impl Fallible for Small {
    fn read_positive(&self) -> Result<i32, E> {
        if self.0 < 0 { Err(E(7)) } else { Ok(self.0) }
    }
}

pub trait FallibleMut: Copy {
    fn change(&mut self, x: i32) -> Result<i32, E>;
    fn twice(&mut self, x: i32) -> Result<i32, E> {
        let a = self.change(x)?;
        let b = self.change(x.wrapping_add(1))?;
        Ok(a.wrapping_add(b))
    }
}
impl FallibleMut for Small {
    fn change(&mut self, x: i32) -> Result<i32, E> {
        self.0 = self.0.wrapping_add(10);
        if x == -1 { Err(E(self.0)) } else { Ok(self.0.wrapping_add(x)) }
    }
}

pub trait StaticFallible: Copy {
    fn read_static(dummy: Self, x: i32) -> Result<i32, E>;
    fn matched_static(dummy: Self, x: i32) -> Result<i32, E> {
        match Self::read_static(dummy, x) {
            Ok(v) => Ok(v),
            Err(e) => Err(e),
        }
    }
}
impl StaticFallible for Small {
    fn read_static(_dummy: Self, x: i32) -> Result<i32, E> {
        if x < 0 { Err(E(9)) } else { Ok(x) }
    }
}

pub trait StaticNoSelf: Copy {
    fn read_number(x: i32) -> Result<i32, E>;
    fn matched_number(x: i32) -> Result<i32, E> {
        match Self::read_number(x) {
            Ok(v) => Ok(v),
            Err(e) => Err(e),
        }
    }
}
impl StaticNoSelf for Small {
    fn read_number(x: i32) -> Result<i32, E> {
        if x < 0 { Err(E(9)) } else { Ok(x) }
    }
}

pub fn useplus(n: i32) -> i32 { Small(n, 0).plus(2) }
pub fn usedouble(n: i32) -> i32 { Small(n, 0).doubled().0 }
pub fn useearly(n: i32) -> i32 { Small(n, 3).early(n) }
pub fn usepair(n: u8) -> u8 { let (a, b) = Small(0, n).pair_part(); a.wrapping_add(b) }
pub fn usemut(n: i32) -> i32 { let mut x = Small(n, 0); x.twice_bump() }
pub fn useorder(n: i32) -> i32 { let mut s = n; Small(0, 0).ordered_args(&mut s).wrapping_mul(100).wrapping_add(s) }
pub fn usefallible(n: i32) -> i32 {
    match Small(n, 0).plus_positive(2) { Ok(v) => v, Err(e) => e.0 }
}
pub fn indirect<T: FallibleMut>(mut value: T, x: i32) -> (i32, T) {
    let first = match value.twice(x) { Ok(v) => v, Err(e) => e.0 };
    (first, value)
}
pub fn usefalliblemut(n: i32, x: i32) -> (i32, i32) {
    let (first, value) = indirect(Small(n, 0), x);
    (first, value.0)
}
pub fn usestatic(n: i32) -> i32 {
    match <Small as StaticFallible>::matched_static(Small(0, 0), n) { Ok(v) => v, Err(e) => e.0 }
}
""")
        report, functions = self.translate(
            source, self.root / "port", "--verify", "--edges"
        )
        oracle_source = self.root / "oracle.rs"
        oracle_source.write_text("""
#[path = "traits.rs"]
mod imp;
fn main() {
    for x in [0, -1, -2] {
        println!("{:?}", imp::usefalliblemut(3, x));
    }
}
""")
        oracle_bin = self.root / "oracle-bin"
        subprocess.run(
            ["rustc", "+" + TOOLCHAIN, "--edition=2021", oracle_source, "-o", oracle_bin],
            check=True,
            capture_output=True,
            text=True,
        )
        oracle = subprocess.run([oracle_bin], check=True, capture_output=True, text=True)
        self.assertEqual(
            oracle.stdout.splitlines(),
            ["(37, 23)", "(13, 13)", "(23, 23)"],
        )
        self.assertCountEqual(
            report["verified_symbols"],
            [
                "useplus",
                "usedouble",
                "useearly",
                "usepair",
                "usemut",
                "useorder",
                "usefallible",
                "usestatic",
            ],
        )
        self.assertEqual(
            functions["StaticNoSelf::matched_number"]["todo"],
            "uninferable static trait operation",
        )
        for rust in [
            "Double::doubled",
            "Double::plus",
            "Double::early",
            "Pixelish::pair_part",
            "Pixelish::optional_part",
            "Bump::twice_bump",
            "Ordered::ordered_args",
            "Fallible::plus_positive",
            "FallibleMut::twice",
            "StaticFallible::matched_static",
        ]:
            self.assertIsNone(functions[rust]["todo"], rust)
        port = self.root / "port"
        (port / "trait_self_test.blood").write_text("""namespace baport
impl BaTrait_std_clone_Clone for Small { }
test "generic trait Self bodies" {
    assert plus<Small>(Small { field0: 3, field1: 0 }, 2) == 5
    assert doubled<Small>(Small { field0: 3, field1: 0 }).field0 == 6
    assert early<Small>(Small { field0: 3, field1: 0 }, -1) == 0
    assert early<Small>(Small { field0: 3, field1: 0 }, 4) == 7
    assert pair_part<u8, Small>(Small { field0: 0, field1: 5 }) == (5, 5)
    assert optional_part<u8, Small>(Small { field0: 0, field1: 5 }) == .Some(5)
    let bumped: Small = Small { field0: 3, field1: 0 }
    assert twice_bump<Small>(mut bumped) == 45
    assert bumped.field0 == 5
    let state: i32 = 2
    assert ordered_args<Small>(Small { field0: 0, field1: 0 }, mut state) == 39
    assert state == 9
    assert plus_positive<Small>(Small { field0: 3, field1: 0 }, 2)? == 5
    assert match (try plus_positive<Small>(Small { field0: -3, field1: 0 }, 2)) {
        .Ok(_) => 0, .Err(e) => e.value.field0
    } == 7
    assert matched_static<Small>(Small { field0: 0, field1: 0 }, 3)? == 3
    assert match (try matched_static<Small>(Small { field0: 0, field1: 0 }, -1)) {
        .Ok(_) => 0, .Err(e) => e.value.field0
    } == 9
    assert usefalliblemut(3, 0) == (37, 23)
    assert usefalliblemut(3, -1) == (13, 13)
    assert usefalliblemut(3, -2) == (23, 23)
    let fm: Small = Small { field0: 3, field1: 0 }
    assert twice<Small>(mut fm, 0)? == 37
    assert fm.field0 == 23
    let fmerr: Small = Small { field0: 3, field1: 0 }
    assert match (try twice<Small>(mut fmerr, -2)) {
        .Ok(_) => 0, .Err(e) => e.value.field0
    } == 23
    assert fmerr.field0 == 23
    let direct = indirect<Small>(Small { field0: 3, field1: 0 }, 0)
    assert direct.0 == 37 && direct.1.field0 == 23
}
""")
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_trait_type_parameters_and_untyped_conversion_literal(self):
        source = self.root / "trait_parameters.rs"
        source.write_text("""
pub trait Convert<Component> {
    fn convert(component: Component) -> Self;
}
impl Convert<u8> for u16 {
    fn convert(component: u8) -> Self { component as u16 }
}
pub fn convert<S, T>(x: S) -> T
where
    T: Convert<S>,
{
    T::convert(x)
}
pub fn zero<T: From<u8>>() -> T { T::from(0) }
pub fn negative<T: From<i8>>() -> T { T::from(-1) }
pub fn suffixed<T: From<u8>>() -> T { T::from(2u8) }
pub fn direct(x: u8) -> u16 { convert::<u8, u16>(x).wrapping_add(zero::<u16>()) }
pub fn direct_literals() -> i32 { negative::<i8>() as i32 + suffixed::<u16>() as i32 }
""")
        report, functions = self.translate(
            source, self.root / "port", "--verify", "--edges"
        )
        self.assertEqual(report["verified_symbols"], ["direct", "direct_literals"])
        self.assertIsNone(functions["convert"]["todo"])
        self.assertIsNone(functions["zero"]["todo"])
        self.assertIsNone(functions["negative"]["todo"])
        self.assertIsNone(functions["suffixed"]["todo"])
        port = self.root / "port"
        (port / "trait_parameter_test.blood").write_text("""namespace baport
impl BaTrait_Convert<u8> for u16 {
    fn convert_Component(move arg0: u8) -> u16 { arg0.to_u16() }
}
impl BaTrait_std_convert_From<u8> for u16 {
    fn from_T(move arg0: u8) -> u16 { arg0.to_u16() }
}
impl BaTrait_std_convert_From<i8> for i8 {
    fn from_T(move arg0: i8) -> i8 { arg0 }
}
test "trait type parameter witnesses" {
    assert convert<u8, u16>(move 7u8) == 7u16
    assert zero<u16>() == 0u16
    assert negative<i8>() == -1i8
    assert suffixed<u16>() == 2u16
}
""")
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_nested_self_operation_translates_and_runs(self):
        source = self.root / "nested.rs"
        source.write_text("""
#[derive(Copy, Clone)]
pub struct Small(pub i32);
pub trait Maybe: Copy {
    fn maybe_self(&self) -> Option<Self>;
    fn forwarded(&self) -> Option<Self> { self.maybe_self() }
}
impl Maybe for Small {
    fn maybe_self(&self) -> Option<Self> { Some(*self) }
}
""")
        _, functions = self.translate(source, self.root / "port")
        self.assertIsNone(functions["Maybe::forwarded"]["todo"])
        port = self.root / "port"
        (port / "nested_self_test.blood").write_text("""namespace baport
test "nested Self operation forwards to the implementer" {
    assert match forwarded<Small>(Small { field0: 3 }) {
        .Some(v) => v.field0 == 3,
        .None => false,
    }
}
""")
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
