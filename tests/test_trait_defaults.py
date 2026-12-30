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
class TraitDefaults(unittest.TestCase):
    def test_defaults_overrides_and_moving_receivers(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "defaults.rs"
            port = Path(temporary) / "port"
            source.write_text(r"""
pub trait Shape { fn w(&self) -> i32; fn h(&self) -> i32 { self.w() * 2 } fn area(&self) -> i32 { self.w() * self.h() } fn grow(&mut self, n: i32); fn grow_twice(&mut self, n: i32) -> i32 { self.grow(n); let a = self.w(); self.grow(n + 1); a } }
#[derive(Clone, Copy)] pub struct A { x: i32 }
#[derive(Clone, Copy)] pub struct B { x: i32, y: i32 }
impl Shape for A { fn w(&self) -> i32 { self.x } fn grow(&mut self, n: i32) { self.x += n; } }
impl Shape for B { fn w(&self) -> i32 { self.x + 1 } fn h(&self) -> i32 { self.y } fn grow(&mut self, n: i32) { self.y -= n; self.x += 1; } }
pub fn total<S: Shape>(s: &S) -> i32 { s.area() + s.h() }
pub fn dflt(n: i32) -> i32 { let a = A { x: n % 50 }; let b = B { x: n % 20, y: 3 }; a.area() * 1000 + b.area() + a.h() + total(&a) + total(&b) }
pub fn mutate(n: i32) -> i32 { let mut a = A { x: n % 50 }; let mut b = B { x: n % 20, y: 3 }; let r = a.grow_twice(2) * 100 + b.grow_twice(5); r + a.w() * 7 + b.h() * 3 + b.w() }
pub trait Num: Copy { const Z: i32; fn zero() -> Self; fn get(self) -> i32; fn add(self, o: Self) -> Self; fn twice(self) -> Self { self.add(self) } fn start() -> Self { Self::zero().add(Self::zero()) } }
impl Num for i32 { const Z: i32 = 4; fn zero() -> Self { 1 } fn get(self) -> i32 { self } fn add(self, o: Self) -> Self { self + o } }
#[derive(Clone, Copy)] pub struct M(i32);
impl Num for M { const Z: i32 = 9; fn zero() -> Self { M(3) } fn get(self) -> i32 { self.0 } fn add(self, o: Self) -> Self { M(self.0 * 2 + o.0) } fn twice(self) -> Self { M(-self.0) } }
pub fn stat(n: i32) -> i32 { let a: i32 = Num::start(); let b = <M as Num>::start(); let c = M(n % 40).twice().add(M(1)).twice(); a * 100 + b.get() * 10 + c.get() + (n % 9).twice() + <i32 as Num>::Z }
pub trait Src { type Item: Copy; fn next(&mut self) -> Option<Self::Item>; fn second(&mut self) -> Option<Self::Item> { self.next()?; self.next() } fn pair(&mut self) -> (Option<Self::Item>, Option<Self::Item>) { (self.next(), self.next()) } }
pub struct C(i32);
impl Src for C { type Item = i32; fn next(&mut self) -> Option<i32> { if self.0 > 5 { None } else { self.0 += 1; Some(self.0 * 10) } } }
pub fn assoc(n: i32) -> i32 { let mut c = C(n % 7); let s = c.second().unwrap_or(-3); let p = c.pair(); s * 10000 + p.0.unwrap_or(-1) * 100 + p.1.unwrap_or(-2) + c.0 }
pub trait Fallible { fn step(&mut self, n: i32) -> Result<i32, String>; fn run(&mut self, n: i32) -> Result<i32, String> { let a = self.step(n)?; let b = self.step(a)?; Ok(a * 100 + b) } }
pub struct F(i32);
impl Fallible for F { fn step(&mut self, n: i32) -> Result<i32, String> { self.0 += 1; if n % 4 == 3 { Err("bad".to_string()) } else { Ok(n / 2) } } }
pub fn fall(n: i32) -> i32 { let mut f = F(0); let r = match f.run(n % 100) { Ok(v) => v, Err(e) => e.len() as i32 * -7 }; r * 10 + f.0 }
pub fn order(n: i32) -> i32 { let mut i = n % 9; let a = M({ i += 1; i }).add(M({ i *= 2; i })); a.get() * 100 + i }
""")
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "200"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            self.assertEqual(
                report["verified_symbols"], ["dflt", "mutate", "stat", "assoc", "fall", "order"]
            )
            for name in ("area", "total", "second", "pair", "assoc", "fall"):
                self.assertIsNone(todos[name], name)
            (port / "direct.blood").write_text("""
namespace baport

pub struct Extra { x: i32 }

impl BaTrait_Shape for Extra {
    fn w(this: Extra) -> i32 { this.x }
    fn h(this: Extra) -> i32 { this.x + 1 }
    fn area(this: Extra) -> i32 { this.x - 10 }
    fn grow(mut this: Extra, move n: i32) -> () { this.x = this.x + n }
}

test "direct defaults" {
    assert total<A>(A { x: 3 }) == 24
    assert total<B>(B { x: 3, y: 7 }) == 35
    let e = Extra { x: 4 }
    assert area<Extra>(e) == 20
    assert total<Extra>(e) == -1
    let c = C { field0: 4 }
    assert second<i32, C>(mut c).unwrap_or(-1) == 60
    assert second<i32, C>(mut c).unwrap_or(-1) == -1
    assert c.field0 == 6
    c.field0 = 5
    let p = pair<i32, C>(mut c)
    assert p.0.unwrap_or(-1) == 60 && p.1.unwrap_or(-1) == -1
}
""")
            blood = subprocess.run(
                ["blood", "test", "direct defaults"], cwd=port, capture_output=True, text=True
            )
            self.assertEqual(blood.returncode, 0, blood.stdout + blood.stderr)
