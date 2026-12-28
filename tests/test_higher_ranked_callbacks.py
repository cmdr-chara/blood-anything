import json
import os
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
class HigherRankedCallbacks(unittest.TestCase):
    def translate(self, source_text, *, verify=False):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        root = Path(temporary.name)
        source = root / "hr.rs"
        source.write_text(source_text)
        port = root / "port"
        result = subprocess.run(
            [*CLI, source, port, *(["--verify"] if verify else [])],
            env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.port = port
        report = json.loads((port / "translation.json").read_text())
        if verify:
            self.assertEqual(report["verified_symbols"], ["probe"])
            self.assertEqual(report["verified_samples"], 32)
        return {f["name"]: f["todo"] for f in report["functions"]}

    def verify(self, source_text):
        return self.translate(source_text, verify=True)

    def test_shared_ref_output_is_owned_snapshot(self):
        # A higher-ranked callback returning a shared reference tied to its
        # input: non-capturing implementations can only name input data or
        # statics, so the owned snapshot copy preserves every observable read.
        todos = self.verify("""
fn ident<'f>(x: &'f u32) -> &'f u32 { x }

pub fn apply<F>(f: F, x: &u32) -> u32
where
    F: for<'f> FnOnce(&'f u32) -> &'f u32,
{
    *f(x)
}

pub fn probe(x: u32) -> u32 {
    apply(ident, &(x % 10)) + apply(|v: &u32| v, &(x % 10))
}
""")
        self.assertIsNone(todos["apply"])
        self.assertIsNone(todos["probe"])

    def test_shared_ref_input_scalar_output(self):
        todos = self.verify("""
fn count(x: &u32) -> u32 { *x + 1 }

pub fn apply<F: FnOnce(&u32) -> u32>(f: F, x: &u32) -> u32 {
    f(x)
}

pub fn probe(x: u32) -> u32 {
    apply(count, &(x % 10)) + apply(|v: &u32| *v + 2, &(x % 10))
}
""")
        self.assertIsNone(todos["apply"])
        self.assertIsNone(todos["probe"])

    def test_slice_roundtrip(self):
        # The parse_str shape in miniature: a byte slice in, a subslice view
        # out, copied through owned snapshots on both sides.
        todos = self.verify("""
fn first<'f>(x: &'f [u8]) -> &'f [u8] { &x[..1.min(x.len())] }

pub fn apply<F>(f: F, x: &[u8]) -> u32
where
    F: for<'f> FnOnce(&'f [u8]) -> &'f [u8],
{
    f(x).len() as u32
}

pub fn probe(x: u32) -> u32 {
    let data = [x as u8, 2, 3];
    apply(first, &data) * 100 + apply(|v: &[u8]| v, &data)
}
""")
        self.assertIsNone(todos["apply"])
        self.assertIsNone(todos["probe"])

    def test_fallible_fn_item_callback_value_abi(self):
        # The fail channel cannot cross a function value: the wrapper
        # captures it into the std.Result value ABI.
        todos = self.verify("""
fn check(x: &u32) -> Result<&u32, ()> { if *x < 100 { Ok(x) } else { Err(()) } }

pub fn apply<F>(f: F, x: &u32) -> u32
where
    F: for<'f> FnOnce(&'f u32) -> Result<&'f u32, ()>,
{
    match f(x) {
        Ok(v) => *v,
        Err(()) => 0,
    }
}

pub fn probe(x: u32) -> u32 {
    apply(check, &(x % 200))
}
""")
        self.assertIsNone(todos["apply"])
        self.assertIsNone(todos["probe"])

    def test_fallible_closure_literal_callback(self):
        todos = self.verify("""
pub fn apply<F>(f: F, x: &u32) -> u32
where
    F: for<'f> FnOnce(&'f u32) -> Result<&'f u32, ()>,
{
    match f(x) {
        Ok(v) => *v,
        Err(()) => 0,
    }
}

pub fn probe(x: u32) -> u32 {
    apply(|v: &u32| if *v < 50 { Ok(v) } else { Err(()) }, &(x % 100))
}
""")
        self.assertIsNone(todos["apply"])
        self.assertIsNone(todos["probe"])

    def test_fallible_callback_propagation_and_tail_return(self):
        todos = self.verify("""
fn choose(x: &u32) -> Result<&u32, u32> {
    if *x < 4 { Ok(x) } else { Err(*x + 70) }
}

pub fn apply<F>(f: F, x: &u32) -> Result<u32, u32>
where
    F: for<'a> FnOnce(&'a u32) -> Result<&'a u32, u32>,
{
    let val = f(x)?;
    Ok(*val + 3)
}

pub fn tail<F>(f: F, x: &u32) -> Result<&u32, u32>
where
    F: for<'a> FnOnce(&'a u32) -> Result<&'a u32, u32>,
{
    f(x)
}

pub fn via<F>(f: F, x: &u32) -> u32
where
    F: for<'a> FnOnce(&'a u32) -> Result<&'a u32, u32>,
{
    match apply(f, x) { Ok(v) => v, Err(e) => e }
}

pub fn probe(x: u32) -> u32 {
    let y = x % 10;
    let a = via(choose, &y);
    let b = via(|v| if *v < 4 { Ok(v) } else { Err(*v + 75) }, &y);
    let c = match tail(choose, &y) { Ok(v) => *v, Err(e) => e };
    10000 * a + 100 * b + c
}
""")
        for name in ("choose", "apply", "tail", "via", "probe"):
            self.assertIsNone(todos[name], name)
        callback = """{ (x: u32) -> std.Result<u32, u32> =>
            if x < 4u32 { std.Result<u32,u32>.Ok(x) }
            else { std.Result<u32,u32>.Err(x + 70u32) } }"""
        lines = ["namespace baport"]
        for x in range(10):
            result = x + 3 if x < 4 else x + 70
            lines.append(f'test "callback {x}" {{')
            for name, expected in [("apply", result), ("tail", x)]:
                success = f"v == {expected}u32" if x < 4 else "false"
                failure = "false" if x < 4 else f"e.value == {result}u32"
                lines.append(f"    let r_{name} = try {name}({callback}, {x}u32)")
                lines.append(f"    assert match r_{name} {{ .Ok(v) => {success}, .Err(e) => {failure} }}")
            lines.append(f"    assert via({callback}, {x}u32) == {result}u32")
            lines.append("}")
        (self.port / "direct_test.blood").write_text("\n".join(lines) + "\n")
        for command in [["check", "--json", "--all-errors"], ["test", "--engine", "native"]]:
            run = subprocess.run(
                ["blood", *command, "--db", self.port.parent / (command[0] + ".db")],
                cwd=self.port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                text=True, capture_output=True,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            if command[0] == "check":
                self.assertEqual(json.loads(run.stdout)["diagnostics"], [])
            else:
                self.assertIn("picked=10 executed=10 passed=10 failed=0 skipped=0 refused=0", run.stdout)

    def test_generic_slice_snapshots(self):
        todos = self.verify("""
pub enum Ref<'a, T: ?Sized> { Original(&'a T), Copy(&'a T) }

fn tail(x: &[u8]) -> Result<&[u8], u32> {
    if x[0] == 0 { Err(42) } else { Ok(&x[1..]) }
}

pub fn call<'a, T: ?Sized, F>(x: &'a [u8], f: F) -> Result<Ref<'a, T>, u32>
where F: for<'f> FnOnce(&'f [u8]) -> Result<&'f T, u32> {
    f(x).map(Ref::Original)
}

pub fn read(x: &[u8], item: bool) -> u32 {
    let result = if item {
        call(x, tail)
    } else {
        call(x, |v| if v[0] == 0 { Err(45) } else { Ok(&v[1..]) })
    };
    match result {
        Ok(Ref::Original(data)) => data.len() as u32 + data[0] as u32,
        Ok(Ref::Copy(data)) => data.len() as u32,
        Err(code) => code,
    }
}

pub fn capture(x: &[u8], code: u32) -> Result<Ref<'_, [u8]>, u32> {
    call(x, |v| if v[0] == 0 { Err(code) } else { Ok(v) })
}

pub fn probe(n: u32) -> u32 {
    let x = [(n % 2) as u8, n as u8, 7];
    read(&x, true) * 1000 + read(&x, false)
}
""")
        for name in ("tail", "call", "read", "probe"):
            self.assertIsNone(todos[name], name)
        self.assertIsNotNone(todos["capture"])

    def test_error_without_clone(self):
        todos = self.verify("""
pub struct Problem { code: Vec<u32> }
fn validate(x: &u32) -> Result<&u32, Problem> {
    if *x < 5 { Ok(x) } else { Err(Problem { code: vec![*x, *x + 30] }) }
}

pub fn read<F>(f: F, x: &u32) -> u32
where F: for<'a> FnOnce(&'a u32) -> Result<&'a u32, Problem>
{
    match f(x) { Ok(y) => *y, Err(e) => e.code[1] }
}

pub fn probe(x: u32) -> u32 {
    read(validate, &(x % 10))
}
""")
        for name in ("validate", "read", "probe"):
            self.assertIsNone(todos[name], name)

    def test_callback_requires_proven_snapshot(self):
        todos = self.translate("""
use std::cell::Cell;
pub fn unrelated<F: for<'a> FnOnce(&'a u32) -> &'static u32>(f: F, x: &u32) -> u32 {
    *f(x)
}
pub fn mutable<F: for<'a> FnOnce(&'a mut u32) -> Result<&'a mut u32, ()>>(f: F, x: &mut u32) {
    if let Ok(y) = f(x) { *y = 42; }
}
pub fn interior<F: for<'a> FnOnce(&'a Cell<u32>) -> &'a Cell<u32>>(f: F, x: &Cell<u32>) -> u32 {
    f(x).get()
}
pub fn apply<F: for<'a> FnOnce(&'a u32) -> Result<&'a u32, u32>>(f: F, x: &u32) -> u32 {
    match f(x) { Ok(v) => *v, Err(e) => e }
}
pub fn capture(x: u32) -> u32 {
    apply(|v| if *v < x { Ok(v) } else { Err(x) }, &x)
}
""")
        self.assertIsNone(todos["apply"])
        for name in ("unrelated", "mutable", "interior", "capture"):
            self.assertIsNotNone(todos[name], name)

    def test_effectful_callback_rejected(self):
        # A callback whose implementation mutates state cannot travel as a
        # function value; the caller must stay blocked.
        todos = self.translate("""
use std::sync::atomic::{AtomicU64, Ordering};
pub static EFFECT: AtomicU64 = AtomicU64::new(0);

fn evil(x: &u32) -> u32 {
    EFFECT.fetch_add(1, Ordering::SeqCst);
    *x
}

pub fn apply<F: FnOnce(&u32) -> u32>(f: F, x: &u32) -> u32 {
    f(x)
}

pub fn probe(x: u32) -> u32 {
    apply(evil, &(x % 10))
}
""")
        self.assertIsNotNone(todos["probe"])


if __name__ == "__main__":
    unittest.main()
