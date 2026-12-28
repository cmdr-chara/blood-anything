"""Static dyn packaging at coercion sites.

`&value` coerced to `&dyn Trait` is packaged into the dispatch enum whose
variants are the concrete implementors rustc proves. The enum owns its
payload while the coercion only borrowed the source, so the packaging
copies the contents when that is exact: byte-wise reads for Copy types,
`.clone()` only for non-Copy contents without interior mutability,
without drop glue and with a derived (structural) Clone. Handwritten
Clone implementations are user behavior and stay blocked. Everything else stays blocked or refused.

Pinned behaviors:

- a shared borrow transits two functions and dispatches to two concrete
  implementors with distinct results, executed natively against the Rust
  oracle;
- the coercion inside a generic body monomorphizes: each instance packages
  its concrete implementor with the exact clone, while the parametric
  original stays blocked conservatively;
- a non-Clone implementor whose source stays live after the coercion is
  refused by blood check (use-after-move), never silently miscompiled.
"""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from test_typed import installed  # noqa: E402

SCRIPTS = Path(__file__).parent.parent / "skills" / "blood-anything" / "scripts"

LIB = """pub trait Expect7 {
    fn what(&self) -> u32;
}

#[derive(Clone)]
pub struct Alpha7;
#[derive(Clone)]
pub struct Beta7;
impl Expect7 for Alpha7 {
    fn what(&self) -> u32 { 17 }
}
impl Expect7 for Beta7 {
    fn what(&self) -> u32 { 42 }
}

fn inner7(exp: &dyn Expect7) -> u32 {
    exp.what() + 1
}
fn outer7(exp: &dyn Expect7) -> u32 {
    inner7(exp) * 2
}

pub fn use_alpha() -> u32 {
    let a = Alpha7;
    outer7(&a)
}
pub fn use_beta() -> u32 {
    let b = Beta7;
    outer7(&b)
}

pub fn generic_inner<V: Expect7>(v: &V) -> u32 {
    outer7(v)
}

pub fn use_generic_alpha() -> u32 {
    let a = Alpha7;
    generic_inner(&a)
}
pub fn use_generic_beta() -> u32 {
    let b = Beta7;
    generic_inner(&b)
}
"""

NEGATIVE = """pub trait ExpectN {
    fn what(&self) -> u32;
}
pub struct NoClone { pub x: u32 }
impl ExpectN for NoClone {
    fn what(&self) -> u32 { self.x }
}
fn inner_n(exp: &dyn ExpectN) -> u32 {
    exp.what() + 1
}
pub fn use_noclone() -> u32 {
    let n = NoClone { x: 5 };
    inner_n(&n) + n.x
}
"""

NEGATIVE_EFFECTS = """pub trait ExpectC {
    fn what(&self) -> u32;
}
pub struct EvilClone { pub x: u32 }
impl Clone for EvilClone {
    fn clone(&self) -> Self { EvilClone { x: self.x + 100 } }
}
impl ExpectC for EvilClone {
    fn what(&self) -> u32 { self.x }
}
#[derive(Clone)]
pub struct Dropper { pub x: u32 }
impl Drop for Dropper {
    fn drop(&mut self) { println!("drop"); }
}
impl ExpectC for Dropper {
    fn what(&self) -> u32 { self.x }
}
fn inner_c(exp: &dyn ExpectC) -> u32 {
    exp.what() + 1
}
pub fn use_evil() -> u32 {
    let e = EvilClone { x: 5 };
    inner_c(&e) + e.x
}
pub fn use_dropper() -> u32 {
    let d = Dropper { x: 5 };
    inner_c(&d) + d.x
}
"""

ARGS_LIB = """pub trait ExpectA {
    fn describe(&self, x: u32, y: u32) -> u32;
}
#[derive(Clone)]
pub struct Alpha9 { pub base: u32 }
#[derive(Clone)]
pub struct Beta9 { pub base: u32 }
impl ExpectA for Alpha9 {
    fn describe(&self, x: u32, y: u32) -> u32 { self.base + x * y }
}
impl ExpectA for Beta9 {
    fn describe(&self, x: u32, y: u32) -> u32 { self.base + x + y }
}
fn dispatch_a(exp: &dyn ExpectA, x: u32) -> u32 {
    exp.describe(x, x + 1)
}
pub fn use_a() -> u32 {
    let a = Alpha9 { base: 100 };
    dispatch_a(&a, 3)
}
pub fn use_b() -> u32 {
    let b = Beta9 { base: 100 };
    dispatch_a(&b, 3)
}
"""


def crate_toml(name):
    return f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n'


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class DynStaticDispatch(unittest.TestCase):
    def translate(self, root, name, source):
        (root / f"{name}/src").mkdir(parents=True)
        (root / f"{name}/Cargo.toml").write_text(crate_toml(name))
        (root / f"{name}/src/lib.rs").write_text(source)
        port = root / "out"
        subprocess.run(
            [sys.executable, SCRIPTS / "ba.py", "translate", "--rustc",
             root / f"{name}/Cargo.toml", port],
            check=True, stdout=subprocess.DEVNULL,
        )
        return port

    def test_transitive_dispatch_executes(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = self.translate(root, "dst", LIB)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for name in ["use_alpha", "use_beta",
                         "use_generic_alpha", "use_generic_beta"]:
                self.assertIsNone(functions[name]["todo"], name)
            # The parametric original cannot name a variant for a type
            # parameter and stays blocked; its instances package exactly.
            self.assertIsNotNone(functions["generic_inner"]["todo"])
            text = (port / "port.blood").read_text()
            self.assertIn("generic_inner__Alpha7", text)
            self.assertIn("DynExpect7.AsAlpha7((v).clone())", text)

            (root / "dst/examples").mkdir(exist_ok=True)
            (root / "dst/examples/oracle.rs").write_text(
                "fn main() {\n"
                "    println!(\"{} {} {} {}\", dst::use_alpha(), dst::use_beta(),\n"
                "        dst::use_generic_alpha(), dst::use_generic_beta());\n"
                "}\n"
            )
            oracle = subprocess.check_output(
                ["cargo", "run", "--quiet", "--example", "oracle"],
                cwd=root / "dst", text=True,
            ).split()
            self.assertEqual(oracle, ["36", "86", "36", "86"])
            test = (
                "namespace baport\n\ntest \"dyn static dispatch\" {\n"
                f"    assert use_alpha() == {oracle[0]}u32\n"
                f"    assert use_beta() == {oracle[1]}u32\n"
                f"    assert use_generic_alpha() == {oracle[2]}u32\n"
                f"    assert use_generic_beta() == {oracle[3]}u32\n"
                "}\n"
            )
            (port / "dyn_test.blood").write_text(test)
            env = dict(**os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--db", str(root / "db-check")],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertIn("ok: check", check.stdout + check.stderr)
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(root / "db-test")],
                cwd=port, capture_output=True, text=True, env=env,
            )
            output = run.stdout + run.stderr
            self.assertIn("passed=1", output)
            self.assertIn("failed=0", output)



    def test_multi_arg_dispatch_executes(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = self.translate(root, "darg", ARGS_LIB)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["use_a"]["todo"])
            self.assertIsNone(functions["use_b"]["todo"])
            test = (
                "namespace baport\n\ntest \"dyn args\" {\n"
                "    assert use_a() == 112u32\n"
                "    assert use_b() == 107u32\n"
                "}\n"
            )
            (port / "a_test.blood").write_text(test)
            env = dict(**os.environ, BLOOD_NO_VERDICT_CACHE="1")
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(root / "db-test")],
                cwd=port, capture_output=True, text=True, env=env,
            )
            output = run.stdout + run.stderr
            self.assertIn("passed=1", output)
            self.assertIn("failed=0", output)

    def test_effectful_clone_and_drop_stay_blocked(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = self.translate(root, "dneg2", NEGATIVE_EFFECTS)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            # A handwritten Clone can change the value, so packaging it
            # would not reproduce the borrowed contents; a Drop makes the
            # extra copy observable. Both callers stay blocked.
            self.assertIsNotNone(functions["use_evil"]["todo"])
            self.assertIsNotNone(functions["use_dropper"]["todo"])

    def test_non_clone_borrow_stays_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = self.translate(root, "dneg", NEGATIVE)
            env = dict(**os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--db", str(root / "db-check")],
                cwd=port, capture_output=True, text=True, env=env,
            )
            output = check.stdout + check.stderr
            # Moving the still-borrowed source would be unsound; blood
            # check refuses the use-after-move instead of miscompiling.
            self.assertIn("use_after_move", output)
            self.assertNotIn("ok: check", output)


if __name__ == "__main__":
    unittest.main()
