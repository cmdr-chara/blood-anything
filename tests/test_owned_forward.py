"""Exercise a dependency forwarding a nominal input to a method-generic visitor."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

CLI = Path(__file__).resolve().parents[1] / "skills/blood-anything/scripts/ba.py"
DEP = """
pub struct Packet { pub text: String }
pub trait Source { fn size(self) -> u32; }
impl Source for Packet {
    #[inline]
    fn size(self) -> u32 { self.text.len() as u32 }
}
pub trait Sink {
    type Item;
    fn accept<T: Source>(self, item: T) -> Result<Self::Item, u32>;
}
impl Packet {
    #[inline]
    pub fn new(text: String) -> Self { Packet { text } }
    pub fn deliver<V: Sink>(self, v: V) -> Result<V::Item, u32> { v.accept(self) }
    pub fn checked<V: Sink>(self, tag: &'static str, v: V) -> Result<V::Item, u32> {
        assert!(!tag.is_empty());
        v.accept(self)
    }
}
"""
APP = """
use dep::{Packet, Source, Sink};
#[derive(Clone, Copy)]
pub struct Size;
impl Sink for Size {
    type Item = u32;
    fn accept<T: Source>(self, item: T) -> Result<u32, u32> {
        let n = item.size();
        if n == 0 { Err(77) } else { Ok(n) }
    }
}
pub fn send<V: Sink>(text: String, v: V) -> Result<V::Item, u32> {
    Packet::new(text).deliver(v)
}
pub fn checked<V: Sink>(text: String, tag: &'static str, v: V) -> Result<V::Item, u32> {
    Packet::new(text).checked(tag, v)
}
pub fn caller(text: String) -> Result<u32, u32> { send(text, Size) }
"""
MAIN = """
fn main() {
    for text in ["key", "é", ""] {
        for result in [app::send(text.into(), app::Size), app::caller(text.into())] {
            println!("{:?}", result);
        }
    }
}
"""
BLOOD = """
namespace baport
impl BaTrait_dep_Sink<u32> for Size {}
impl BaForward_send_accept<Ext_dep__Packet, std.Result<u32, u32>> for Size {
    fn invoke(move visitor: Size, move input: Ext_dep__Packet) -> std.Result<u32, u32> {
        match (try Size_accept__dep__Packet(visitor, move input)) {
            .Ok(n) => .Ok(n), .Err(e) => .Err(e.value)
        }
    }
}
"""


@unittest.skipUnless(shutil.which("blood"), "requires native Blood")
class OwnedForward(unittest.TestCase):
    def test_dependency_dispatch(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            for name, source in (("dep", DEP), ("app", APP)):
                folder = root / name
                (folder / "src").mkdir(parents=True)
                manifest = f'[package]\nname="{name}"\nversion="0.1.0"\nedition="2021"\n'
                if name == "app":
                    manifest += '[dependencies]\ndep={path="../dep"}\n'
                (folder / "Cargo.toml").write_text(manifest)
                (folder / "src/lib.rs").write_text(source)
            subprocess.run([sys.executable, CLI, "translate", "--rustc",
                            root / "app/Cargo.toml", port], check=True, stdout=subprocess.PIPE)
            source = (port / "port.blood").read_text()
            self.assertIn("// TODO checked ", source)
            self.assertNotIn("BaForward_checked", source)
            (root / "app/src/main.rs").write_text(MAIN)
            oracle = subprocess.check_output(["cargo", "+nightly-2026-10-01", "run", "--quiet"],
                                             cwd=root / "app", text=True).splitlines()
            self.assertEqual(oracle[::2], oracle[1::2])
            tests = [BLOOD]
            for text, expected in zip(("key", "é", ""), oracle[::2], strict=True):
                kind, number = expected.rstrip(")").split("(")
                pattern = f".Ok({number})" if kind == "Ok" else f".Err(e) if e.value == {number}"
                for call in (f'send<u32, Size>(move "{text}", move Size {{}})',
                             f'send__Size(move "{text}", Size {{}})', f'caller(move "{text}")'):
                    tests.append(f"""
test "forward {len(tests)}" {{
    let result = try {call}
    assert match result {{ {pattern} => true, _ => false }}
}}
""")
            (port / "forward_test.blood").write_text("\n".join(tests))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            for command in (["check", "--json", "--all-errors"], ["test", "--engine", "native"]):
                run = subprocess.run(["blood", *command], cwd=port, env=env,
                                     text=True, capture_output=True)
                output = run.stdout + run.stderr
                self.assertEqual(run.returncode, 0, output)
                if command[0] == "check":
                    self.assertTrue(json.loads(run.stdout)["ok"], output)
            self.assertIn("executed=9 passed=9 failed=0", output, output)
