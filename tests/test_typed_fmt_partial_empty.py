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
use std::fmt;

#[derive(Clone)]
pub struct Rec<'a> {
    pub level: u32,
    args: fmt::Arguments<'a>,
    pub line: Option<u32>,
    hidden: Option<*const u32>,
}

pub struct Bld<'a> { rec: Rec<'a> }

impl<'a> Rec<'a> {
    pub fn new() -> Rec<'a> {
        Rec { level: 3, args: format_args!(""), line: None, hidden: None }
    }
}

impl<'a> Bld<'a> {
    pub fn new() -> Bld<'a> { Bld { rec: Rec::new() } }
    pub fn level(&mut self, x: u32) -> &mut Bld<'a> { self.rec.level = x; self }
    pub fn line(&mut self, x: Option<u32>) -> &mut Bld<'a> { self.rec.line = x; self }
    pub fn build(&self) -> Rec<'a> { self.rec.clone() }
}

pub struct Gen<'a, T> { pub value: T, args: fmt::Arguments<'a> }
impl<'a, T> Gen<'a, T> {
    pub fn new(value: T) -> Gen<'a, T> { Gen { value, args: format_args!("") } }
}
pub fn make_gen<T>(value: T) -> Gen<'static, T> { Gen::new(value) }

pub fn nonempty<'a>() -> Rec<'a> {
    Rec { level: 1, args: format_args!("x"), line: None, hidden: None }
}
pub fn hole<'a>(x: &'a u32) -> u32 {
    let r = Rec { level: 1, args: format_args!("{}", x), line: None, hidden: None };
    r.level
}
'''

ORACLE = SOURCE + r'''
fn main() {
    let mut b = Bld::new();
    b.level(2).line(Some(7));
    let r = b.build();
    assert_eq!(r.level, 2);
    assert_eq!(r.line, Some(7));
    assert_eq!(r.args.to_string(), "");
    assert_eq!(make_gen(5u64).value, 5);
    assert_eq!(hole(&9), 1);
}
'''

MANUAL = SOURCE.replace("#[derive(Clone)]\npub struct Rec", "pub struct Rec") + r'''
impl Clone for Rec<'_> {
    fn clone(&self) -> Self {
        if self.level == u32::MAX {
            std::process::abort();
        }
        Rec { level: self.level, args: format_args!(""), line: self.line, hidden: None }
    }
}
'''
ADVERSARIAL = r'''
use std::fmt;

pub struct Effect(());
impl Clone for Effect {
    fn clone(&self) -> Self {
        if std::hint::black_box(false) {
            std::process::abort();
        }
        Effect(())
    }
}

#[derive(Clone)]
pub struct HiddenRec<'a> {
    pub level: u32,
    hidden: (fmt::Arguments<'a>, Effect, Option<*const u32>),
}
pub struct HiddenBld<'a> { rec: HiddenRec<'a> }
impl<'a> HiddenRec<'a> {
    pub fn new() -> HiddenRec<'a> {
        HiddenRec { level: 1, hidden: (format_args!(""), Effect(()), None) }
    }
}
impl<'a> HiddenBld<'a> {
    pub fn new() -> HiddenBld<'a> { HiddenBld { rec: HiddenRec::new() } }
    pub fn build(&self) -> HiddenRec<'a> { self.rec.clone() }
}

pub fn ctor_effect<'a>() -> u32 {
    let mut n = 0u32;
    let _r = HiddenRec { level: 1, hidden: (format_args!(""), ({ n += 1; Effect })(()), None) };
    n
}
pub fn arg_effect<'a>() -> u32 {
    let mut n = 0u32;
    let _r = HiddenRec { level: 1, hidden: (format_args!(""), Effect({ n += 1; () }), None) };
    n
}

pub struct Fake<'a> {
    pub level: u32,
    args: fmt::Arguments<'a>,
}
pub struct FakeBld<'a> { rec: Fake<'a> }
impl<'a> Fake<'a> {
    pub fn new() -> Fake<'a> { Fake { level: 1, args: format_args!("") } }
}
#[automatically_derived]
impl Clone for Fake<'_> {
    fn clone(&self) -> Self {
        Fake { level: self.level + 1, args: format_args!("") }
    }
}
impl<'a> FakeBld<'a> {
    pub fn new() -> FakeBld<'a> { FakeBld { rec: Fake::new() } }
    pub fn build(&self) -> Fake<'a> { self.rec.clone() }
}

pub fn clone_elsewhere<'a>(x: &HiddenRec<'a>) -> HiddenRec<'a> { x.clone() }
'''

ADVERSARIAL_ORACLE = ADVERSARIAL + r'''
fn main() {
    assert_eq!(ctor_effect(), 1);
    assert_eq!(arg_effect(), 1);
    assert_eq!(Fake::new().clone().level, 2);
}
'''



@unittest.skipUnless(installed(), "pinned rust toolchain or blood is unavailable")
class TypedFmtPartialEmpty(unittest.TestCase):
    def translate(self, root: Path, name: str, source: str) -> Path:
        src = root / f"{name}.rs"
        src.write_text(source)
        port = root / f"{name}-port"
        subprocess.run([*CLI, src, port], check=True)
        return port

    def test_empty_format_args_state_and_derived_clone(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            binary = root / "oracle-bin"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", binary],
                check=True,
            )
            subprocess.run([binary], check=True)

            port = self.translate(root, "partial", SOURCE)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "Rec__a__new",
                "Bld__a__new",
                "Bld__a__level",
                "Bld__a__line",
                "Bld__a__build",
                "Gen__a__T__new",
                "make_gen",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertIsNone(items["nonempty"]["todo"])
            self.assertIsNotNone(items["hole"]["todo"])

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])
            (port / "behavior.blood").write_text('''namespace baport

test "empty format args state and derived clone" {
    let b = Bld__a__new()
    let ignored_level = Bld__a__level(mut b, 2u32)
    let ignored_line = Bld__a__line(mut b, Option<u32>.Some(7u32))
    let r = Bld__a__build(b)
    assert r.level == 2u32
    assert r.line == Option<u32>.Some(7u32)
    let direct_generic = make_gen<u64>(move 5u64)
    assert direct_generic.value == 5u64
    let nonempty_rec = nonempty()
    assert (nonempty_rec.args.literal) == Option<str>.Some("x")
    assert (nonempty_rec.args.text) == "x"
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout + result.stderr)

    def test_handwritten_clone_is_not_erased(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = self.translate(root, "manual", MANUAL)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNotNone(items["Rec_____clone"]["todo"])
            self.assertIsNotNone(items["Bld__a__build"]["todo"])
            self.assertNotIn("(this.rec).clone()", (port / "port.blood").read_text())
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "manual-check.db"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])


    def test_adversarial_clone_and_constructor_effects_stay_blocked(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            oracle = root / "adversarial-oracle.rs"
            oracle.write_text(ADVERSARIAL_ORACLE)
            binary = root / "adversarial-oracle-bin"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", binary],
                check=True,
            )
            subprocess.run([binary], check=True)

            port = self.translate(root, "adversarial", ADVERSARIAL)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["HiddenRec__a__new"]["todo"])
            self.assertIsNone(items["HiddenBld__a__new"]["todo"])
            self.assertIsNotNone(items["HiddenBld__a__build"]["todo"])
            self.assertIsNotNone(items["clone_elsewhere"]["todo"])
            self.assertIn("construction of omitted partial field", items["ctor_effect"]["todo"])
            self.assertIn("construction of omitted partial field", items["arg_effect"]["todo"])
            self.assertIsNone(items["Fake__a__new"]["todo"])
            self.assertIsNone(items["FakeBld__a__new"]["todo"])
            self.assertIsNotNone(items["FakeBld__a__build"]["todo"])
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "adversarial-check.db"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])


if __name__ == "__main__":
    unittest.main()
