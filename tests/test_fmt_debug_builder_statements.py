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

SOURCE = r'''
pub struct Record(pub u32, pub String);
impl core::fmt::Debug for Record {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut out = f.debug_struct("Record");
        out.field("num", &self.0);
        out.field("text", &self.1);
        out.finish()
    }
}

pub struct Tuple(pub u32, pub u8);
impl core::fmt::Debug for Tuple {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut out = f.debug_tuple("Tuple");
        out.field(&self.0).field(&self.1);
        out.finish()
    }
}

pub struct Empty;
impl core::fmt::Debug for Empty {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut out = f.debug_struct("Empty");
        out.finish()
    }
}

pub struct Inc(pub u32);
impl Clone for Inc {
    fn clone(&self) -> Inc { Inc(self.0 + 1) }
}
impl core::fmt::Debug for Inc {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "inc{}", self.0)
    }
}

pub struct WitA(pub u32);
impl core::fmt::Debug for WitA {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "wa{}", self.0)
    }
}
pub struct WitB(pub u32);
impl core::fmt::Debug for WitB {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "wb{}", self.0)
    }
}

pub struct EffectRecord(pub u32);
impl core::fmt::Debug for EffectRecord {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut mark = 0u32;
        let mut out = f.debug_struct("EffectRecord");
        out.field("first", &{ mark += 1; Inc(self.0).clone() });
        out.field("mark", &mark);
        out.field("second", &{ mark += 10; Inc(self.0 + 10).clone() });
        out.field("final", &mark);
        out.finish()
    }
}

pub struct GenericRecord<T>(pub T);
impl<T: core::fmt::Debug> core::fmt::Debug for GenericRecord<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut out = f.debug_tuple("GenericRecord");
        out.field(&self.0);
        out.finish()
    }
}

pub fn record(x: u32, text: &str) -> String {
    format!("{:?}", Record(x, text.to_string()))
}

pub fn tuple(x: u32, y: u8) -> String {
    format!("{:?}", Tuple(x, y))
}

pub fn empty() -> String {
    format!("{:?}", Empty)
}

pub fn effect(x: u32) -> String {
    format!("{:?}", EffectRecord(x))
}

pub fn generic<T: core::fmt::Debug>(x: T) -> String {
    format!("{:?}", GenericRecord(x))
}

pub struct Reassigned;
impl core::fmt::Debug for Reassigned {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut out = f.debug_struct("Reassigned");
        out = f.debug_struct("Again");
        out.field("x", &1u32);
        out.finish()
    }
}
pub fn reassigned() -> String {
    format!("{:?}", Reassigned)
}
'''

RUNNER = r'''
extern crate sample;
fn main() {
    println!("{}", sample::record(7, "a'é"));
    println!("{}", sample::tuple(9, 250));
    println!("{}", sample::empty());
    println!("{}", sample::effect(2));
    println!("{}", sample::generic(sample::Inc(42)));
    println!("{}", sample::generic(sample::WitA(3)));
    println!("{}", sample::generic(sample::WitB(4)));
}
'''

def blood_string(text: str) -> str:
    out=[]
    for c in text:
        if c=='\\': out.append('\\\\')
        elif c=='"': out.append('\\"')
        elif c=='\n': out.append('\\n')
        elif ord(c)<32: out.append(f'\\u{{{ord(c):x}}}')
        else: out.append(c)
    return '"'+''.join(out)+'"'

def installed():
    return shutil.which('rustc') and shutil.which('blood')

@unittest.skipUnless(installed(), 'requires rustc and Blood')
class FmtDebugBuilderStatements(unittest.TestCase):
    def test_statement_builders_match_rust(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)
            source=root/'lib.rs'; port=root/'port'
            source.write_text(SOURCE)
            subprocess.run([*CLI,source,port],check=True)
            report=json.loads((port/'translation.json').read_text())
            items={x['name']:x for x in report['functions']}
            for name in ('record','tuple','empty','effect','generic'):
                self.assertIsNone(items[name]['todo'],(name,items[name]['todo']))
            self.assertIsNotNone(items['reassigned']['todo'])
            subprocess.run(['rustc','--crate-type','rlib','--crate-name','sample',source,'-o',root/'libsample.rlib'],check=True)
            runner=root/'runner.rs';runner.write_text(RUNNER)
            subprocess.run(['rustc',runner,'--extern',f'sample={root/"libsample.rlib"}','-o',root/'runner'],check=True)
            oracle=subprocess.check_output([root/'runner'],text=True).splitlines()
            self.assertEqual(len(oracle),7)
            checked=subprocess.run(['blood','check','--json','--all-errors','--db',root/'check'],cwd=port,capture_output=True,text=True)
            self.assertEqual(checked.returncode,0,checked.stdout+checked.stderr)
            self.assertTrue(json.loads(checked.stdout)['ok'])
            self.assertNotIn('impl BaTrait_std_fmt_Debug for Reassigned',(port/'port.blood').read_text())
            (port/'behavior.blood').write_text('\n'.join([
                'namespace baport','', 'test "debug statement builders" {',
                f'    assert record(7u32, "a\'é") == {blood_string(oracle[0])}',
                f'    assert tuple(9u32, 250u8) == {blood_string(oracle[1])}',
                f'    assert empty() == {blood_string(oracle[2])}',
                f'    assert effect(2u32) == {blood_string(oracle[3])}',
                f'    assert generic<Inc>(Inc {{ field0: 42u32 }}) == {blood_string(oracle[4])}',
                f'    assert generic<WitA>(WitA {{ field0: 3u32 }}) == {blood_string(oracle[5])}',
                f'    assert generic<WitB>(WitB {{ field0: 4u32 }}) == {blood_string(oracle[6])}',
                '}','']))
            env=dict(os.environ,BLOOD_NO_VERDICT_CACHE='1')
            run=subprocess.run(['blood','test','--engine','native','--db',root/'native.db'],cwd=port,env=env,capture_output=True,text=True)
            self.assertEqual(run.returncode,0,run.stdout+run.stderr)
            self.assertIn('executed=1 passed=1',run.stdout+run.stderr)
            (port/'behavior.blood').write_text('\n'.join([
                'namespace baport','', 'test "unsupported debug witness" {',
                '    assert generic<Reassigned>(Reassigned {  }) == "Reassigned"',
                '}','']))
            negative=subprocess.run(['blood','test','--engine','native','--db',root/'negative.db'],cwd=port,env=env,capture_output=True,text=True)
            self.assertNotEqual(negative.returncode,0,negative.stdout+negative.stderr)
            self.assertIn('no impl of `baport.BaTrait_std_fmt_Debug` for `baport.Reassigned`',negative.stdout+negative.stderr)

if __name__=='__main__':
    unittest.main()
