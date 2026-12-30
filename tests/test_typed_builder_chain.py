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


SOURCE = r'''
pub struct B { x: u32, y: u32 }
impl B {
    pub fn new() -> B { B { x: 0, y: 0 } }
    pub fn x(&mut self, x: u32) -> &mut B { self.x = x; self }
    pub fn y(&mut self, y: u32) -> &mut B { self.y = y; self }
    pub fn build(&self) -> u32 { self.x * 100 + self.y * 10 }
}
pub fn chain(a: u32, b: u32) -> u32 {
    let mut n = 1u32;
    B::new().x({ n += 1; a }).y({ n *= 10; b }).build() + n
}
pub fn literal() -> u32 { B::new().x(3).y(4).build() }
pub fn local(mut b: B) -> u32 { b.x(3).y(4).build() }
pub fn nested() -> u32 { B::new().x(B::new().y(2).build() % 10).y(3).build() }
pub fn receiver_effect(a: u32, b: u32) -> u32 {
    let mut n = 1u32;
    { n += 2; B::new() }.x({ n *= 3; a }).y({ n += 4; b }).build() + n
}
pub fn two_chains() -> u32 {
    let mut b = B::new();
    b.x(3).y(4).build() + b.x(5).y(6).build()
}

pub trait Sink {
    fn enabled(&self, metadata: u32) -> bool;
    fn flush(&self);
}
pub fn generic_enabled<L: Sink>(logger: L, x: u32) -> bool {
    logger.enabled(B::new().x(x).y(2).build())
}

pub struct M<'a> { pub target: &'a str, pub level: u32 }
impl<'a> Clone for M<'a> {
    fn clone(&self) -> M<'a> { M { target: self.target, level: self.level } }
}
pub struct T<'a> { m: M<'a> }
impl<'a> T<'a> {
    pub fn new() -> T<'a> { T { m: M { target: "", level: 0 } } }
    pub fn level(&mut self, level: u32) -> &mut T<'a> { self.m.level = level; self }
    pub fn target(&mut self, target: &'a str) -> &mut T<'a> { self.m.target = target; self }
    pub fn build(&self) -> M<'a> { self.m.clone() }
}
pub fn text(target: &str) -> u32 {
    let m = T::new().level(2).target(target).build();
    m.target.len() as u32 + m.level
}
'''

ORACLE = SOURCE + r'''
struct Tape;
impl Sink for Tape {
    fn enabled(&self, metadata: u32) -> bool { metadata == 320 }
    fn flush(&self) {}
}
fn main() {
    assert_eq!(chain(3, 4), 360);
    assert_eq!(literal(), 340);
    assert_eq!(local(B::new()), 340);
    assert_eq!(nested(), 30);
    assert_eq!(receiver_effect(3, 4), 353);
    assert_eq!(two_chains(), 900);
    assert_eq!(text("abc"), 5);
    assert_eq!(text("é🦀"), 8);
    assert_eq!(text(""), 2);
    assert!(generic_enabled(Tape, 3));
    assert!(!generic_enabled(Tape, 2));
}
'''

NEGATIVE = r'''
pub struct B { x: u32 }
impl B {
    pub fn new() -> B { B { x: 0 } }
    pub fn x(&mut self, x: u32) -> &mut B { self.x = x; self }
    pub fn build(&self) -> u32 { self.x }
    pub fn field(&mut self) -> &mut u32 { &mut self.x }
}
pub fn projection() -> u32 { *B::new().field() }

pub struct D { x: u32 }
impl D {
    pub fn new() -> D { D { x: 0 } }
    pub fn x(&mut self, x: u32) -> &mut D { self.x = x; self }
    pub fn build(&self) -> u32 { self.x }
}
impl Drop for D { fn drop(&mut self) {} }
pub fn drop_chain() -> u32 { D::new().x(2).build() }

pub struct C { x: std::cell::Cell<u32> }
impl C {
    pub fn new() -> C { C { x: std::cell::Cell::new(0) } }
    pub fn x(&mut self, x: u32) -> &mut C { self.x.set(x); self }
    pub fn build(&self) -> &std::cell::Cell<u32> { &self.x }
}
pub fn interior() -> u32 { C::new().x(3).build().get() }
'''


@unittest.skipUnless(installed(), "pinned rust toolchain or blood is unavailable")
class TypedBuilderChain(unittest.TestCase):
    def test_temporary_builder_chain_preserves_one_owner(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "builders.rs"
            source.write_text(SOURCE)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            binary = root / "oracle-bin"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", binary],
                check=True,
            )
            subprocess.run([binary], check=True)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["chain", "literal", "local", "nested", "receiver_effect", "two_chains", "generic_enabled", "text"]:
                self.assertIsNone(items[name]["todo"], items[name]["todo"])
            blood = (port / "port.blood").read_text()
            self.assertIn("B_x(mut baLoanTemp", blood)
            self.assertIn("B_y(mut baLoanTemp", blood)
            self.assertIn("T__a__level(mut baLoanTemp", blood)
            self.assertIn("T__a__target(mut baLoanTemp", blood)
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            trait = re.search(r"pub trait (BaTrait_Sink)", blood).group(1)
            (port / "behavior.blood").write_text(f'''namespace baport

struct Tape {{ marker: u64 }}
impl {trait} for Tape {{
    fn enabled(arg0: Self, move arg1: u32) -> bool {{
        arg1 == 320
    }}
}}

test "builder chains preserve shared temporary state" {{
    assert chain(3, 4) == 360
    assert literal() == 340
    assert local(B_new()) == 340
    assert nested() == 30
    assert receiver_effect(3, 4) == 353
    assert two_chains() == 900
    assert text("abc") == 5
    assert text("é🦀") == 8
    assert text("") == 2
    assert generic_enabled<Tape>(move Tape {{ marker: 0 }}, 3)
    assert !generic_enabled<Tape>(move Tape {{ marker: 0 }}, 2)
}}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            db = root / "native" / "native.db"
            db.parent.mkdir()
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(db)],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout + result.stderr)

    def test_drop_projection_and_interior_mutability_stay_blocked(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "negative.rs"
            source.write_text(NEGATIVE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertTrue(items["projection"]["todo"])
            self.assertTrue(items["drop_chain"]["todo"])
            self.assertTrue(items["interior"]["todo"])
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])


if __name__ == "__main__":
    unittest.main()
