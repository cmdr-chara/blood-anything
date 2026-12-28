import json
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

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
class ClosureInlining(unittest.TestCase):
    def verify(self, source_text, expect_instance=True):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        root = Path(temporary.name)
        source = root / "ci.rs"
        source.write_text(source_text)
        port = root / "port"
        subprocess.run(
            [*CLI, source, port, "--verify"],
            check=True,
            capture_output=True,
            text=True,
        )
        report = json.loads((port / "translation.json").read_text())
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], 32)
        functions = {f["name"]: f["todo"] for f in report["functions"]}
        instances = report.get("instances", [])
        if expect_instance and instances:
            self.assertTrue(
                all(not f.get("todo") for f in instances),
                [f.get("todo") for f in instances],
            )
        return functions

    def todos(self, source_text):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        root = Path(temporary.name)
        source = root / "ci.rs"
        source.write_text(source_text)
        port = root / "port"
        result = subprocess.run(
            [*CLI, source, port],
            capture_output=True,
            text=True,
        )
        if result.returncode != 0 or not (port / "translation.json").exists():
            return None
        report = json.loads((port / "translation.json").read_text())
        return {f["name"]: f["todo"] for f in report["functions"]}

    def test_mut_owner_aliasing_shape_verified(self):
        # The minimal proof shape that closure values cannot express: the
        # callback receives the borrowed receiver itself plus a slice, and
        # its result holds the borrowed data. Whether it is covered by the
        # specialized transport or by instance inlining, the differential
        # verification must hold end to end.
        functions = self.verify("""pub enum Reference<'b, 'c, T: ?Sized> {
    Borrowed(&'b T),
    Copied(&'c T),
}

pub struct Reader<'a> {
    pub slice: &'a [u8],
    pub index: usize,
}

fn ident<'f>(_r: &Reader<'_>, bytes: &'f [u8]) -> Result<&'f [u8], ()> {
    Ok(bytes)
}

impl<'a> Reader<'a> {
    pub fn parse<'s, T, F>(&'s mut self, scratch: &'s mut Vec<u8>, result: F) -> u32
    where
        T: ?Sized + 's,
        F: for<'f> FnOnce(&'s Self, &'f [u8]) -> Result<&'f T, ()>,
    {
        let mut start = self.index;
        loop {
            if self.index == self.slice.len() {
                break;
            }
            match self.slice[self.index] {
                b'"' => {
                    if scratch.is_empty() {
                        let borrowed = &self.slice[start..self.index];
                        self.index += 1;
                        return if result(self, borrowed).is_ok() { 7 } else { 0 };
                    } else {
                        scratch.extend_from_slice(&self.slice[start..self.index]);
                        self.index += 1;
                        return 99;
                    }
                }
                _ => {
                    self.index += 1;
                }
            }
        }
        0u32
    }
}

pub fn probe(x: u32) -> u32 {
    let data = [b'a', b'"', 3, 4, (x % 250) as u8];
    let mut r = Reader { slice: &data, index: 0 };
    let mut scratch = Vec::new();
    r.parse::<[u8], _>(&mut scratch, ident)
}
""")
        self.assertIsNone(functions["probe"])

    def test_inline_evaluation_order_and_failure(self):
        # Arguments evaluate in order before the body; the error channel of
        # the closure result must reach the caller's match.
        functions = self.verify("""
pub fn apply<F>(f: F, x: &u32, y: &u32) -> u32
where
    F: for<'f> FnOnce(&'f u32, &'f u32) -> Result<&'f u32, ()>,
{
    match f(x, y) {
        Ok(v) => *v,
        Err(()) => 1000,
    }
}

pub fn probe(x: u32) -> u32 {
    let a = x % 200;
    let b = x % 100;
    apply(|u: &u32, v: &u32| if *u < *v { Ok(u) } else { Err(()) }, &a, &b)
}
""")
        self.assertIsNone(functions["probe"])
        self.assertIsNone(functions["apply"])

    def test_capture_with_borrowed_output_still_blocked(self):
        # A capturing closure whose output borrows is rejected by both the
        # value transport and the captureless-only instancing: the negative
        # documents the boundary of the current coverage.
        todos = self.todos("""
pub struct Reader {
    index: usize,
}

impl Reader {
    pub fn parse<'s, T, F>(&'s mut self, scratch: &'s [u8], result: F) -> u32
    where
        T: ?Sized + 's,
        F: for<'f> FnOnce(&'s Self, &'f [u8]) -> Result<&'f T, ()>,
    {
        self.index += 1;
        let borrowed = &scratch[..scratch.len().min(4)];
        match result(self, borrowed) {
            Ok(_) => self.index as u32,
            Err(()) => 0,
        }
    }
}

pub fn probe(x: u32) -> u32 {
    let mut reader = Reader { index: (x % 7) as usize };
    let scratch = [(x % 200) as u8, 2, 3, 4, 5];
    let bonus = x % 3;
    reader.parse::<[u8], _>(&scratch, |_r, bytes| {
        if bytes.is_empty() || bonus > 2 { Err(()) } else { Ok(bytes) }
    })
}
""")
        assert todos is not None
        self.assertIsNotNone(todos.get("probe"))

    def test_generic_body_called_directly(self):
        # The generic body itself is also exercised directly, not only
        # through the instance: both dispatch paths must agree.
        functions = self.verify("""
pub fn apply<F>(f: F, x: &u32) -> u32
where
    F: for<'f> FnOnce(&'f u32) -> u32,
{
    f(x) + 1
}

pub fn probe(x: u32) -> u32 {
    apply(|v: &u32| *v % 100, &(x % 200))
}
""", expect_instance=False)
        self.assertIsNone(functions["apply"])
        self.assertIsNone(functions["probe"])

    def test_copy_output_uses_value_transport(self):
        # A Copy-output callback needs no inlining: the closure-value
        # transport already covers it and no instance must be forced.
        functions = self.verify("""
pub fn apply<F>(f: F, x: &u32) -> u32
where
    F: for<'f> FnOnce(&'f u32) -> u32,
{
    f(x)
}

pub fn probe(x: u32) -> u32 {
    apply(|v: &u32| *v % 100, &(x % 200))
}
""", expect_instance=False)
        self.assertIsNone(functions["probe"])

    def test_mutation_inside_inline_body(self):
        # Mutations of owned bindings inside the inlined body must be
        # visible in the result; evaluation order between the argument
        # evaluation and the body matters.
        functions = self.verify("""
pub fn apply<F>(f: F, x: &u32) -> u32
where
    F: for<'f> FnOnce(&'f u32) -> u32,
{
    f(x)
}

pub fn probe(x: u32) -> u32 {
    apply(|v: &u32| {
        let mut acc = *v;
        acc = acc.wrapping_mul(3);
        acc + 7
    }, &(x % 50))
}
""", expect_instance=False)
        self.assertIsNone(functions["probe"])

    def test_zero_sized_argument_effects_preserved(self):
        # A block argument evaluates its statements even though the callee
        # substitution itself is zero-sized: dropping them would lose the
        # division and any panic it can raise.
        functions = self.verify("""
fn ident<'f>(bytes: &'f u32) -> Result<&'f u32, ()> {
    if *bytes < 50 { Ok(bytes) } else { Err(()) }
}

pub fn apply<F>(x: &u32, f: F) -> u32
where
    F: for<'f> FnOnce(&'f u32) -> Result<&'f u32, ()>,
{
    match f(x) {
        Ok(v) => *v,
        Err(()) => 0,
    }
}

pub fn probe(x: u32) -> u32 {
    let v = x % 200;
    apply(&v, {
        let divisor = if x % 7 == 0 { 1 } else { 3 };
        let _trace = x / divisor;
        ident
    })
}
""")
        self.assertIsNone(functions["probe"])

    def test_capturing_sibling_prevents_instancing(self):
        # When one substitution is captureless but a sibling closure
        # captures, instancing cannot inline the capturing callee and must
        # not fire; the value transport still covers the copy shape.
        functions = self.verify("""
pub fn apply<F, G>(f: F, g: G, x: &u32) -> u32
where
    F: for<'f> FnOnce(&'f u32) -> u32,
    G: for<'f> FnOnce(&'f u32) -> u32,
{
    f(x) + g(x)
}

pub fn probe(x: u32) -> u32 {
    let bonus = x % 5;
    apply(|v: &u32| *v % 100, |v: &u32| (*v + bonus) % 100, &(x % 200))
}
""", expect_instance=False)
        self.assertIsNone(functions["probe"])


if __name__ == "__main__":
    unittest.main()
