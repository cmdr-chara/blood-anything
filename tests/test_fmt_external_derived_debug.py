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

#[derive(Debug)]
pub struct CloneEffect(pub u8);
impl Clone for CloneEffect {
    fn clone(&self) -> CloneEffect {
        CloneEffect(self.0 + 1)
    }
}

#[derive(Debug)]
pub struct Interior(pub std::cell::Cell<u8>);

pub struct Bytes<'a>(pub &'a [u8]);
impl core::fmt::Debug for Bytes<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "first={}", self.0[0])
    }
}
'''

APP = r'''
use depfmt::{CloneEffect, ExtNamed, ExtTuple, ExtUnit, Interior, Manual};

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

pub fn bad_clone(x: CloneEffect) -> String {
    format!("{x:?}")
}

pub fn interior(x: Interior) -> String {
    format!("{x:?}")
}

pub struct Record<'a> { pub data: &'a [u8], pub offsets: Vec<u64> }
struct View<'a> { record: &'a Record<'a> }
impl core::fmt::Debug for View<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("View")
            .field("bytes", &depfmt::Bytes(self.record.data))
            .field("offsets", &self.record.offsets)
            .finish()
    }
}
impl core::fmt::Debug for Record<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{:?}", View { record: self })
    }
}
pub fn inspect(x: &Record<'_>) -> String { format!("{x:?}") }
'''

ORACLE = r'''
use depfmt::{make, ExtTuple, ExtUnit};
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
    println!("{}", app::inspect(&app::Record { data: &[255, 0], offsets: vec![1, 3] }));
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
            self.assertEqual(len(oracle), 8)

            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ("named", "tuple", "unit", "no_clone", "reuse", "effect", "literal"):
                self.assertIsNone(items[name]["todo"], name)
            for name in ("manual", "bad_clone", "interior"):
                self.assertIsNotNone(items[name]["todo"], name)
            self.assertIsNone(items["inspect"]["todo"], items["inspect"]["todo"])
            self.assertEqual(items["inspect"]["needs"], ["BaDebug_Ext_depfmt__Bytes"])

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
                'priv layer Render: BaDebug_Ext_depfmt__Bytes {',
                '    fn render(value: Ext_depfmt__Bytes) -> str {',
                '        assert value.field0 == [255u8, 0u8]',
                '        "first=255".clone()',
                '    }',
                '}',
                'test "external derived debug oracle" {',
                '    assert named(Ext_depfmt__ExtNamed { len: 7u64, which: [true, false, true], text: "a\\n\'é" }) == ' + blood_string(oracle[0]),
                '    assert tuple(Ext_depfmt__ExtTuple { field0: 9u64, field1: [false, true] }) == ' + blood_string(oracle[1]),
                '    assert unit(Ext_depfmt__ExtUnit {  }) == ' + blood_string(oracle[2]),
                '    assert no_clone(Ext_depfmt__ExtNoClone { r#type: 2u64, which: [true] }) == ' + blood_string(oracle[3]),
                '    assert reuse(Ext_depfmt__ExtNamed { len: 4u64, which: [true, false, false], text: "keep" }) == (4u64, ' + blood_string(reuse_text) + ')',
                '    assert effect(5u64) == (1u64, ' + blood_string(effect_text) + ')',
                '    assert literal() == ' + blood_string(oracle[6]),
                '    let record = Record { data: [255u8, 0u8], offsets: [1u64, 3u64].to_vec() }',
                '    provide { Render } { assert inspect(record) == ' + blood_string(oracle[7]) + ' }',
                '    assert record.offsets.len() == 2u64',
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
