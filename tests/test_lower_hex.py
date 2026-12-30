import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
use core::fmt;

pub trait Word: Copy { fn bits(self) -> u32; }
impl Word for u32 { fn bits(self) -> u32 { self } }

pub struct Wrap<T>(pub T);

impl<T: Word> fmt::LowerHex for Wrap<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "u{:x}", self.0.bits())
    }
}
impl fmt::LowerHex for Wrap<i32> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "i{:x}", self.0)
    }
}
impl<T: Word> fmt::LowerHex for Wrap<(T, T)> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({:x}, {:x})", Wrap(self.0.0), Wrap(self.0.1))
    }
}
impl<T: Word> fmt::LowerHex for Wrap<(T, i32)> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({:x}, {:x})", Wrap(self.0.0), Wrap(self.0.1))
    }
}

pub fn mixed(t: u32, i: i32) -> String { format!("{:x}", Wrap((t, i))) }
pub fn pair(a: u32, b: u32) -> String { format!("{:x}", Wrap((a, b))) }
pub fn borrowed(w: &Wrap<i32>) -> String { format!("{w:x}") }

fn bump(n: &mut i32) -> Wrap<i32> { *n += 1; Wrap(*n) }
pub fn once() -> String {
    let mut n = 9;
    format!("{0:x}/{0:x}/{1:x}", bump(&mut n), bump(&mut n))
}

pub fn padded(w: &Wrap<i32>) -> String { format!("{w:08x}") }
pub struct Fail;
impl fmt::LowerHex for Fail {
    fn fmt(&self, _f: &mut fmt::Formatter<'_>) -> fmt::Result { Err(fmt::Error) }
}
pub fn failed() -> String { format!("{:x}", Fail) }
"""


ORACLE = r'''
fn main() {
    println!("namespace baport");
    for (a, b, n) in [(0u32, 15u32, -1i32), (u32::MAX, 16, i32::MIN), (32, 255, 0)] {
        println!("test \"lower hex {a}\" {{");
        println!("    let x = Wrap<u32> {{ field0: {a} }}");
        println!("    let p = Wrap<(u32, u32)> {{ field0: ({a}, {b}) }}");
        println!("    let m = Wrap<(u32, i32)> {{ field0: ({a}, {n}) }}");
        println!("    assert Wrap_T__fmt<u32>(x) == \"{:x}\"", Wrap(a));
        println!("    assert Wrap__T__T___fmt<u32>(p) == {:?}", pair(a, b));
        println!("    assert Wrap__T__i32___fmt<u32>(m) == {:?}", mixed(a, n));
        println!("    assert pair({a}, {b}) == {:?}", pair(a, b));
        println!("    assert mixed({a}, {n}) == {:?}", mixed(a, n));
        println!("    assert borrowed(Wrap<i32> {{ field0: {n} }}) == {:?}", borrowed(&Wrap(n)));
        println!("    assert once() == {:?}", once());
        println!("}}");
    }
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class LocalLowerHex(unittest.TestCase):
    def test_forwarded_helper_and_wrapper_bound(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "forward.rs"
            port = Path(tmp) / "port"
            source.write_text(r"""
use std::fmt;
pub struct Wrap<T>(pub T);
fn helper(n: &i32, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    if *n == 0 { return f.write_str("zero"); }
    write!(f, "[{:x}]", n)
}
impl fmt::LowerHex for Wrap<(i32, i32)> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        helper(&self.0.0, f)?;
        helper(&self.0.1, f)
    }
}
impl<T> fmt::Display for Wrap<T> where Wrap<T>: fmt::LowerHex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::LowerHex::fmt(self, f)
    }
}
pub fn show(n: i32) -> String { format!("{}", Wrap((n, 0))) }
""")
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["blocked"], 0)
            (port / "forward_test.blood").write_text("""
namespace baport
test "forwarding through helper and concrete tuple" {
    let x = Wrap<(i32, i32)> { field0: (0, -1) }
    assert Wrap_T__fmt<(i32, i32)>(x, Wrap__i32__i32___fmt) == "zero[ffffffff]"
    assert show(255) == "[ff]zero"
}
""")
            subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_nested_generic_formatters(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "values.rs"
            source.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            blocked = {f["name"] for f in report["functions"] if f["todo"]}
            self.assertEqual(blocked, {"padded", "Fail_fmt", "failed"})

            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE)
            binary = root / ("oracle.exe" if sys.platform == "win32" else "oracle")
            subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", binary], check=True
            )
            (port / "hex_test.blood").write_bytes(subprocess.check_output([binary]))
            subprocess.run(["blood", "test"], cwd=port, check=True)
