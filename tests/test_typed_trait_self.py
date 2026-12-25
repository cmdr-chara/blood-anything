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
pub fn usestatic(n: i32) -> i32 {
    match <Small as StaticFallible>::matched_static(Small(0, 0), n) { Ok(v) => v, Err(e) => e.0 }
}
""")
        report, functions = self.translate(
            source, self.root / "port", "--verify", "--edges"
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
