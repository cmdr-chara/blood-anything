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
class FoldMonomorphization(unittest.TestCase):
    def test_concrete_adapter_fold_specializations_differentially(self):
        source = r"""
pub struct Wrap<I> { pub it: I }
impl<I> Iterator for Wrap<I> where I: Iterator<Item=i32> {
    type Item = i32;
    fn next(&mut self) -> Option<i32> { self.it.next() }
    fn fold<B, F>(self, init: B, f: F) -> B where F: FnMut(B, i32) -> B {
        self.it.fold(init, f)
    }
}
pub struct Counter { seen: i32, end: i32 }
impl Counter { pub fn new(end: i32) -> Self { Self { seen: 0, end } } }
impl Iterator for Counter {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.seen >= self.end { None } else { self.seen += 1; Some(self.seen) }
    }
}
pub struct Jump { seen: i32, end: i32 }
impl Jump { pub fn new(end: i32) -> Self { Self { seen: 0, end } } }
impl Iterator for Jump {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.seen >= self.end { None } else { self.seen += 1; Some(self.seen) }
    }
    fn fold<B, F>(self, init: B, mut f: F) -> B where F: FnMut(B, i32) -> B {
        f(init, 100)
    }
}
pub struct DropCounter { seen: i32, end: i32 }
impl DropCounter { pub fn new(end: i32) -> Self { Self { seen: 0, end } } }
impl Drop for DropCounter { fn drop(&mut self) {} }
impl Iterator for DropCounter {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.seen >= self.end { None } else { self.seen += 1; Some(self.seen) }
    }
}
pub struct NestedDrop { inner: DropCounter }
impl NestedDrop { pub fn new(end: i32) -> Self { Self { inner: DropCounter::new(end) } } }
impl Iterator for NestedDrop {
    type Item = i32;
    fn next(&mut self) -> Option<i32> { self.inner.next() }
}
pub fn usewrap() -> i32 { Wrap { it: Counter::new(3) }.fold(0, |a,x| a+x) }
pub fn usewrap_override() -> i32 { Wrap { it: Jump::new(3) }.fold(0, |a,x| a+x) }
pub fn usewrap_drop() -> i32 { Wrap { it: DropCounter::new(3) }.fold(0, |a,x| a+x) }
pub fn usewrap_nested_drop() -> i32 { Wrap { it: NestedDrop::new(3) }.fold(0, |a,x| a+x) }
pub fn usewrap_closure_drop() -> i32 {
    let dropped = DropCounter::new(0);
    Wrap { it: Counter::new(3) }.fold(0, move |a,x| { let _ = &dropped; a+x })
}
pub fn usewrap_vec_closure_drop() -> i32 {
    let dropped = vec![DropCounter::new(0)];
    Wrap { it: Counter::new(3) }.fold(0, move |a,x| { let _ = &dropped; a+x })
}
pub fn usewrap_effect() -> i32 {
    let mut calls = 0;
    let sum = Wrap { it: Jump::new(3) }.fold(0, |a,x| { calls += 1; a + x });
    sum + 10 * calls
}
pub fn truly_generic<I: Iterator<Item=i32>, B>(it: I, b: B) -> B {
    it.fold(b, |acc, _| acc)
}
"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            input_rs = root / "input.rs"
            input_rs.write_text(source)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, input_rs, port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            for name in [
                "usewrap",
                "usewrap_override",
                "usewrap_effect",
                "Jump_fold",
                "Wrap_I__next",
            ]:
                self.assertIsNone(todos[name], (name, todos[name]))
            self.assertEqual(todos["Wrap_I__fold"], "generic trait operation")
            self.assertIsNotNone(todos["usewrap_drop"])
            self.assertIsNotNone(todos["usewrap_nested_drop"])
            self.assertIsNotNone(todos["usewrap_closure_drop"])
            self.assertIsNotNone(todos["usewrap_vec_closure_drop"])

            oracle = root / "oracle.rs"
            oracle.write_text(
                'include!("input.rs");\nfn main() { println!("{} {} {}", usewrap(), usewrap_override(), usewrap_effect()); }\n'
            )
            binary = root / "oracle"
            compiled = subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", oracle, "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stderr)
            oracle_out = subprocess.check_output([binary], text=True).strip()
            self.assertEqual(oracle_out, "6 100 110")

            with (port / "port.blood").open("a") as output:
                output.write(r"""
test "concrete fold specializations" {
    assert usewrap() == 6
    assert usewrap_override() == 100
    assert usewrap_effect() == 110
    assert Jump_fold<i32>(Jump_new(0), move 0, { (move a: i32, x: i32) -> i32 => (a + x) }) == 100
}
""")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "store"],
                cwd=port,
                capture_output=True,
                text=True,
                env={
                    **dict(**__import__("os").environ),
                    "BLOOD_NO_VERDICT_CACHE": "1",
                },
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1", result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
