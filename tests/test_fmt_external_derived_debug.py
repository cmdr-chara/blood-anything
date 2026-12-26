import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

DEP = r'''
#[derive(Clone, Debug)]
pub struct ExtNamed {
    pub len: usize,
    pub which: Box<[bool]>,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct ExtTuple(pub usize, pub Box<[bool]>);

#[derive(Clone, Debug)]
pub struct ExtUnit;

#[derive(Debug)]
pub struct ExtNoClone {
    pub r#type: usize,
    pub which: Box<[bool]>,
}

pub fn make(len: usize, text: String) -> ExtNamed {
    ExtNamed { len, which: vec![true, false, len % 2 == 1].into_boxed_slice(), text }
}

pub struct Manual(pub usize);
#[automatically_derived]
impl core::fmt::Debug for Manual {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "manual{}", self.0)
    }
}

pub struct GenericManual<T>(pub usize, pub T);
impl<T> core::fmt::Debug for GenericManual<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "generic{}", self.0)
    }
}

pub struct Ignoring(pub usize);
impl core::fmt::Debug for Ignoring {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "ignored")
    }
}

pub struct Twice(pub usize);
impl core::fmt::Debug for Twice {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Write::write_fmt(f, format_args!("{}{}", self.0, self.0))
    }
}

pub struct StaticManual;
impl core::fmt::Debug for StaticManual {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "static")
    }
}

pub struct ManualText<'a>(pub &'a str);
impl<'a> core::fmt::Debug for ManualText<'a> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "text{}", self.0)
    }
}

pub struct Branchy(pub usize);
impl core::fmt::Debug for Branchy {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        if self.0 == 0 { write!(f, "zero") } else { write!(f, "n{}", self.0) }
    }
}

pub struct Matchy(pub usize);
impl core::fmt::Debug for Matchy {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self.0 {
            0 => write!(f, "zero"),
            1 => write!(f, "one"),
            _ => write!(f, "n{}", self.0),
        }
    }
}

pub struct PartialWrite(pub usize);
impl core::fmt::Debug for PartialWrite {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        if self.0 == 0 { write!(f, "zero") } else { Ok(()) }
    }
}

pub struct MultiWrite(pub usize);
impl core::fmt::Debug for MultiWrite {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "a")?;
        write!(f, "{}", self.0)
    }
}

#[derive(Debug)]
pub struct CloneEffect(pub u8);
impl Clone for CloneEffect {
    fn clone(&self) -> CloneEffect {
        CloneEffect(self.0 + 1)
    }
}

#[derive(Debug)]
pub struct Interior(pub std::cell::Cell<u8>);
'''

APP = r'''
use depfmt::{Branchy, CloneEffect, ExtNamed, ExtTuple, ExtUnit, GenericManual, Interior, Manual, ManualText, MultiWrite, StaticManual, Matchy, PartialWrite, Ignoring, Twice};

pub fn named(x: ExtNamed) -> String {
    format!("{x:?}")
}

pub fn tuple(x: ExtTuple) -> String {
    format!("{x:?}")
}

pub fn unit(x: ExtUnit) -> String {
    format!("{x:?}")
}

pub fn no_clone(x: depfmt::ExtNoClone) -> String {
    format!("{x:?}")
}

pub fn reuse(x: ExtNamed) -> (usize, String) {
    let text = format!("{x:?}");
    (x.len, text)
}

pub fn effect(len: usize) -> (usize, String) {
    let mut calls = 0usize;
    let text = format!("{:?}", { calls += 1; ExtNamed { len, which: vec![true, false, len % 2 == 1].into_boxed_slice(), text: "eff".to_string() } });
    (calls, text)
}

pub fn literal() -> String {
    format!("{:?}", ExtTuple(3, vec![true, false].into_boxed_slice()))
}

pub fn manual(x: Manual) -> String {
    format!("{x:?}")
}

pub fn ignore_effect() -> (usize, String) {
    let mut calls = 0usize;
    let text = format!("{:?}", { calls += 1; Ignoring(9) });
    (calls, text)
}

pub fn twice_effect() -> (usize, String) {
    let mut calls = 0usize;
    let text = format!("{:?}", { calls += 1; Twice(8) });
    (calls, text)
}

pub fn manual_static() -> String {
    format!("{:?}", StaticManual)
}

pub fn manual_text(x: ManualText<'_>) -> String {
    format!("{x:?}")
}

pub fn manual_literal() -> String {
    format!("{:?}", Manual(3))
}

pub fn manual_effect() -> (usize, String) {
    let mut calls = 0usize;
    let text = format!("{:?}", { calls += 1; Manual(8) });
    (calls, text)
}

pub fn manual_generic<T>(x: GenericManual<T>) -> String {
    format!("{x:?}")
}

pub fn generic_u32() -> String {
    manual_generic(GenericManual(5, 1u32))
}

pub fn matchy(x: Matchy) -> String {
    format!("{x:?}")
}

pub fn partial_write(x: PartialWrite) -> String {
    format!("{x:?}")
}

pub fn branchy(x: Branchy) -> String {
    format!("{x:?}")
}

pub fn multi_write(x: MultiWrite) -> String {
    format!("{x:?}")
}

pub fn bad_clone(x: CloneEffect) -> String {
    format!("{x:?}")
}

pub fn interior(x: Interior) -> String {
    format!("{x:?}")
}
'''

ORACLE = r'''
use depfmt::{make, ExtTuple, ExtUnit, Manual, ManualText, GenericManual, StaticManual, Branchy, Matchy};
fn main() {
    println!("{}", app::named(make(7, "a\n'é".to_string())));
    println!("{}", app::tuple(ExtTuple(9, vec![false, true].into_boxed_slice())));
    println!("{}", app::unit(ExtUnit));
    println!("{}", app::no_clone(depfmt::ExtNoClone { r#type: 2, which: vec![true].into_boxed_slice() }));
    let reuse = app::reuse(make(4, "keep".to_string()));
    println!("{}|{}", reuse.0, reuse.1);
    let effect = app::effect(5);
    println!("{}|{}", effect.0, effect.1);
    println!("{}", app::literal());
    println!("{}", app::manual(Manual(42)));
    println!("{}", app::manual_literal());
    let me = app::manual_effect();
    println!("{}|{}", me.0, me.1);
    println!("{}", app::manual_generic(GenericManual(5, true)));
    println!("{}", app::manual_text(ManualText("é🦀")));
    let ie = app::ignore_effect();
    println!("{}|{}", ie.0, ie.1);
    let te = app::twice_effect();
    println!("{}|{}", te.0, te.1);
    println!("{}", app::manual_static());
    println!("{}", app::branchy(Branchy(0)));
    println!("{}", app::branchy(Branchy(4)));
    println!("{}", app::matchy(Matchy(1)));
    println!("{}", app::matchy(Matchy(7)));
}
'''


def blood_string(text: str) -> str:
    out = []
    for c in text:
        code = ord(c)
        if c == "\\":
            out.append("\\\\")
        elif c == '"':
            out.append('\\"')
        elif c == "\n":
            out.append("\\n")
        elif c == "\t":
            out.append("\\t")
        elif c == "\r":
            out.append("\\r")
        elif code < 32 or code in (0x7F, 0x85, 0x200B, 0x2028, 0x2029):
            out.append(f"\\u{{{code:x}}}")
        else:
            out.append(c)
    return '"' + "".join(out) + '"'


def installed():
    return shutil.which("blood")


@unittest.skipUnless(installed(), "requires Blood")
class ExternalDerivedDebug(unittest.TestCase):
    def test_external_derived_structs_match_rust_and_reject_inexact_data(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dep = root / "dep"
            app = root / "app"
            (dep / "src").mkdir(parents=True)
            (app / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text('[package]\nname="depfmt"\nversion="0.1.0"\nedition="2021"\n')
            (dep / "src/lib.rs").write_text(DEP)
            (app / "Cargo.toml").write_text(
                '[package]\nname="app"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\ndepfmt={path="../dep"}\n'
            )
            (app / "src/lib.rs").write_text(APP)
            (app / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.check_output(["cargo", "run", "--quiet"], cwd=app, text=True).splitlines()
            self.assertEqual(len(oracle), 19)

            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ("named", "tuple", "unit", "no_clone", "reuse", "effect", "literal", "manual", "manual_literal", "manual_effect", "manual_generic", "generic_u32", "manual_text", "manual_static", "ignore_effect", "twice_effect", "branchy", "matchy"):
                self.assertIsNone(items[name]["todo"], name)
            for name in ("bad_clone", "interior", "multi_write", "partial_write"):
                self.assertIsNotNone(items[name]["todo"], name)

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check"], cwd=port,
                capture_output=True, text=True,
            )
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            self.assertTrue(json.loads(checked.stdout)["ok"])

            reuse_count, reuse_text = oracle[4].split("|", 1)
            effect_count, effect_text = oracle[5].split("|", 1)
            self.assertEqual((reuse_count, effect_count), ("4", "1"))
            (port / "behavior.blood").write_text("\n".join([
                "namespace baport",
                "",
                'test "external derived debug oracle" {',
                '    assert named(Ext_depfmt__ExtNamed { len: 7u64, which: [true, false, true], text: "a\\n\'é" }) == ' + blood_string(oracle[0]),
                '    assert tuple(Ext_depfmt__ExtTuple { field0: 9u64, field1: [false, true] }) == ' + blood_string(oracle[1]),
                '    assert unit(Ext_depfmt__ExtUnit {  }) == ' + blood_string(oracle[2]),
                '    assert no_clone(Ext_depfmt__ExtNoClone { r#type: 2u64, which: [true] }) == ' + blood_string(oracle[3]),
                '    assert reuse(Ext_depfmt__ExtNamed { len: 4u64, which: [true, false, false], text: "keep" }) == (4u64, ' + blood_string(reuse_text) + ')',
                '    assert effect(5u64) == (1u64, ' + blood_string(effect_text) + ')',
                '    assert literal() == ' + blood_string(oracle[6]),
                '    assert manual(Ext_depfmt__Manual { field0: 42u64 }) == ' + blood_string(oracle[7]),
                '    assert manual_literal() == ' + blood_string(oracle[8]),
                '    assert manual_effect() == (1u64, ' + blood_string(oracle[9].split('|', 1)[1]) + ')',
                '    assert manual_generic<bool>(Ext_depfmt__GenericManual { field0: 5u64, field1: true }) == ' + blood_string(oracle[10]),
                '    assert manual_text(Ext_depfmt__ManualText { field0: "é🦀" }) == ' + blood_string(oracle[11]),
                '    assert ignore_effect() == (1u64, ' + blood_string(oracle[12].split('|', 1)[1]) + ')',
                '    assert twice_effect() == (1u64, ' + blood_string(oracle[13].split('|', 1)[1]) + ')',
                '    assert manual_static() == ' + blood_string(oracle[14]),
                '    assert branchy(Ext_depfmt__Branchy { field0: 0u64 }) == ' + blood_string(oracle[15]),
                '    assert branchy(Ext_depfmt__Branchy { field0: 4u64 }) == ' + blood_string(oracle[16]),
                '    assert matchy(Ext_depfmt__Matchy { field0: 1u64 }) == ' + blood_string(oracle[17]),
                '    assert matchy(Ext_depfmt__Matchy { field0: 7u64 }) == ' + blood_string(oracle[18]),


                '}',
                '',
            ]))
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            db = root / "blood-test.db"
            run = subprocess.run(
                ["blood", "test", "external derived debug oracle", "--engine", "native", "--db", db, "--json"],
                cwd=port, env=env, check=True, capture_output=True, text=True,
            )
            result = json.loads(run.stdout)
            self.assertEqual((result["executed"], result["passed"], result["failed"]), (1, 1, 0))


if __name__ == "__main__":
    unittest.main()
