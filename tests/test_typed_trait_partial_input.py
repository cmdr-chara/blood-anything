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
}

impl<'a> Rec<'a> {
    pub fn new() -> Rec<'a> {
        Rec { level: 1, args: format_args!(""), line: Some(4) }
    }
    pub fn with_level(level: u32) -> Rec<'static> {
        Rec { level, args: format_args!(""), line: Some(4) }
    }
}

pub trait Sink {
    fn put(&self, r: &Rec<'_>);
}

pub struct Tape { pub expect: u32 }
impl Sink for Tape {
    fn put(&self, r: &Rec<'_>) {
        if r.level != self.expect { panic!("bad tape level") }
        if r.line != Some(4) { panic!("bad tape line") }
    }
}

pub struct Other { pub expect: u32 }
impl Sink for Other {
    fn put(&self, r: &Rec<'_>) {
        if r.level != self.expect { panic!("bad other level") }
        if r.line != Some(4) { panic!("bad other line") }
    }
}

impl<T> Sink for &'_ T where T: ?Sized + Sink {
    fn put(&self, r: &Rec<'_>) { (**self).put(r) }
}

pub fn forward<T: Sink + ?Sized>(logger: &T, r: &Rec<'_>) {
    <&T as Sink>::put(&logger, r)
}

pub struct Bad;
impl Sink for Bad {
    fn put(&self, r: &Rec<'_>) { let _ = &r.args; }
}


pub struct Inner { pub n: u32 }
pub struct CellRec<'a> {
    pub state: std::cell::RefCell<Inner>,
    args: fmt::Arguments<'a>,
}
impl<'a> CellRec<'a> {
    pub fn read(&self) -> u32 { self.state.borrow().n }
}
pub trait CellSink {
    fn put_cell(&self, r: &CellRec<'_>);
}
impl<T> CellSink for &'_ T where T: ?Sized + CellSink {
    fn put_cell(&self, r: &CellRec<'_>) { (**self).put_cell(r) }
}

pub trait MutSink {
    fn touch(&self, r: &mut Rec<'_>);
}
pub struct MutTape;
impl MutSink for MutTape {
    fn touch(&self, r: &mut Rec<'_>) { r.level += 1; }
}
pub fn forward_mut<T: MutSink + ?Sized>(logger: &T, r: &mut Rec<'_>) {
    logger.touch(r)
}
'''

ORACLE = SOURCE + r'''
fn main() {
    let mut effects = 0u32;
    {
        let record = { effects += 1; Rec::with_level(9) };
        forward::<Tape>(&{ effects += 1; Tape { expect: 9 } }, &record);
    }
    {
        let record = { effects += 1; Rec::with_level(7) };
        forward::<Other>(&{ effects += 1; Other { expect: 7 } }, &record);
    }
    assert_eq!(effects, 4);

    let tape = Tape { expect: 9 };
    let other = Other { expect: 7 };
    let rec9 = Rec::with_level(9);
    let rec7 = Rec::with_level(7);
    <&Tape as Sink>::put(&&tape, &rec9);
    <&Other as Sink>::put(&&other, &rec7);
    Tape::put(&tape, &rec9);
    Other::put(&other, &rec7);
}
'''


@unittest.skipUnless(installed(), "pinned rust toolchain or blood is unavailable")
class TypedTraitPartialInput(unittest.TestCase):
    def test_shared_partial_input_in_trait_dispatch(self):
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

            src = root / "partial_trait.rs"
            src.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, src, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "Tape_put",
                "Other_put",
                "_T_put",
                "forward",
                "Rec__a__new",
                "Rec__a__with_level",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertIn("unavailable field Rec.args", items["Bad_put"]["todo"])
            self.assertIsNotNone(items["_T_put_cell"]["todo"])
            self.assertIsNotNone(items["forward_mut"]["todo"])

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

test "shared partial input in trait dispatch" {
    let effects = 0u32
    _T_put<Tape>({ effects += 1u32; Tape { expect: 9 } }, { effects += 1u32; Rec__a__with_level(9) })
    _T_put<Other>({ effects += 1u32; Other { expect: 7 } }, { effects += 1u32; Rec__a__with_level(7) })
    assert effects == 4u32

    let tape = Tape { expect: 9 }
    let other = Other { expect: 7 }
    let rec9 = Rec__a__with_level(9)
    let rec7 = Rec__a__with_level(7)
    _T_put<Tape>(tape, rec9)
    _T_put<Other>(other, rec7)
    forward<Tape>(tape, rec9)
    forward<Other>(other, rec7)
    Tape_put(tape, rec9)
    Other_put(other, rec7)
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            self.assertIn("executed=1 passed=1", result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
