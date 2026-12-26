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

APP = r'''
use std::fmt;

pub struct Chain;

impl fmt::Debug for Chain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut builder = f.debug_struct("Chain");
        builder.field("start", &3).field("end", &5);
        builder.finish()
    }
}

pub struct Tup;

impl fmt::Debug for Tup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut builder = f.debug_tuple("Tup");
        builder.field(&7).field(&9);
        builder.finish()
    }
}

pub struct EmptyStruct;

impl fmt::Debug for EmptyStruct {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EmptyStruct").finish()
    }
}

pub struct Cond(pub bool);

impl fmt::Debug for Cond {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut builder = f.debug_struct("Cond");
        if self.0 {
            builder.field("hit", &true);
        }
        builder.finish()
    }
}

pub struct CondTuple(pub bool);

impl fmt::Debug for CondTuple {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut builder = f.debug_tuple("CondTuple");
        if self.0 {
            builder.field(&4);
        }
        builder.finish()
    }
}

pub struct Effect;

impl fmt::Debug for Effect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut calls = 0u32;
        let mut builder = f.debug_struct("Effect");
        builder.field("a", &{ calls += 1; calls });
        builder.field("b", &{ calls += 1; calls });
        builder.finish()
    }
}


pub struct Repeat;

impl fmt::Debug for Repeat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut builder = f.debug_struct("Repeat");
        builder.field("a", &1);
        builder.finish()?;
        builder.field("b", &2);
        builder.finish()
    }
}


pub struct Unfinished;

impl fmt::Debug for Unfinished {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut builder = f.debug_struct("Unfinished");
        builder.field("x", &1);
        Ok(())
    }
}

pub struct EmptyTuple;

impl fmt::Debug for EmptyTuple {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut builder = f.debug_tuple("");
        builder.field(&8);
        builder.finish()
    }
}

pub struct EmptyTupleTwo;

impl fmt::Debug for EmptyTupleTwo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut builder = f.debug_tuple("");
        builder.field(&8).field(&9);
        builder.finish()
    }
}

pub struct Reassigned;

impl fmt::Debug for Reassigned {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut builder = f.debug_struct("Reassigned");
        builder = f.debug_struct("Other");
        builder.finish()
    }
}


pub struct NonExhaustive;

impl fmt::Debug for NonExhaustive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut builder = f.debug_struct("NonExhaustive");
        builder.field("x", &1);
        builder.finish_non_exhaustive()
    }
}

pub struct DynamicName<'a>(pub &'a str);

impl<'a> fmt::Debug for DynamicName<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct(self.0).finish()
    }
}

pub struct CellValue(pub std::cell::Cell<u8>);

impl fmt::Debug for CellValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut builder = f.debug_struct("CellValue");
        builder.field("cell", &self.0);
        builder.finish()
    }
}

pub fn chain() -> String { format!("{Chain:?}") }
pub fn tup() -> String { format!("{Tup:?}") }
pub fn empty_struct() -> String { format!("{EmptyStruct:?}") }
pub fn cond(x: bool) -> String { format!("{:?}", Cond(x)) }
pub fn cond_tuple(x: bool) -> String { format!("{:?}", CondTuple(x)) }
pub fn effect() -> String { format!("{Effect:?}") }
pub fn repeat() -> String { format!("{Repeat:?}") }
pub fn unfinished() -> String { format!("{Unfinished:?}") }
pub fn empty_tuple() -> String { format!("{EmptyTuple:?}") }
pub fn empty_tuple_two() -> String { format!("{EmptyTupleTwo:?}") }
pub fn pretty() -> String { format!("{Chain:#?}") }
pub fn non_exhaustive() -> String { format!("{NonExhaustive:?}") }
pub fn direct_generic<T: Copy>(x: T) -> (T, String) { (x, chain()) }
pub fn reassigned() -> String { format!("{Reassigned:?}") }
pub fn dynamic_name() -> String { format!("{:?}", DynamicName("Dynamic")) }
pub fn cell_value() -> String { format!("{:?}", CellValue(std::cell::Cell::new(1))) }
'''

ORACLE = r'''
fn main() {
    println!("{}", app::chain());
    println!("{}", app::tup());
    println!("{}", app::empty_struct());
    println!("{}", app::cond(true));
    println!("{}", app::cond(false));
    println!("{}", app::cond_tuple(true));
    println!("{}", app::cond_tuple(false));
    println!("{}", app::effect());
    println!("{}", app::repeat());
    println!("{}", app::unfinished());
    println!("{}", app::empty_tuple());
    println!("{}", app::empty_tuple_two());
    println!("{:?}", app::direct_generic(5u32));
    println!("{:?}", app::direct_generic(6u64));
}
'''


def blood_string(text: str) -> str:
    return json.dumps(text, ensure_ascii=False)


def installed():
    return shutil.which("blood")


@unittest.skipUnless(installed(), "requires Blood")
class DebugBuilderState(unittest.TestCase):
    def test_stateful_debug_builders_match_rust(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app = root / "app"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text('[package]\nname="app"\nversion="0.1.0"\nedition="2021"\n')
            (app / "src/lib.rs").write_text(APP)
            (app / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.check_output(["cargo", "run", "--quiet"], cwd=app, text=True).splitlines()
            self.assertEqual(len(oracle), 14)

            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ("chain", "tup", "empty_struct", "cond", "cond_tuple", "effect", "repeat", "unfinished", "empty_tuple", "empty_tuple_two", "direct_generic"):
                self.assertIsNone(items[name]["todo"], name)
            for name in ("reassigned", "dynamic_name", "cell_value", "pretty", "non_exhaustive"):
                self.assertIsNotNone(items[name]["todo"], name)

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check"], cwd=port,
                capture_output=True, text=True,
            )
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            self.assertTrue(json.loads(checked.stdout)["ok"])

            (port / "behavior.blood").write_text("\n".join([
                "namespace baport",
                "",
                'test "debug builder state oracle" {',
                f'    assert chain() == {blood_string(oracle[0])}',
                f'    assert tup() == {blood_string(oracle[1])}',
                f'    assert empty_struct() == {blood_string(oracle[2])}',
                f'    assert cond(true) == {blood_string(oracle[3])}',
                f'    assert cond(false) == {blood_string(oracle[4])}',
                f'    assert cond_tuple(true) == {blood_string(oracle[5])}',
                f'    assert cond_tuple(false) == {blood_string(oracle[6])}',
                f'    assert effect() == {blood_string(oracle[7])}',
                f'    assert repeat() == {blood_string(oracle[8])}',
                f'    assert unfinished() == {blood_string(oracle[9])}',
                f'    assert empty_tuple() == {blood_string(oracle[10])}',
                f'    assert empty_tuple_two() == {blood_string(oracle[11])}',
                f'    assert direct_generic<u32>(5u32) == (5u32, {blood_string(oracle[0])})',
                f'    assert direct_generic<u64>(6u64) == (6u64, {blood_string(oracle[0])})',
                '}',
                '',
            ]))
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            run = subprocess.run(
                [
                    "blood", "test", "debug builder state oracle",
                    "--engine", "native", "--db", root / "blood-test.db", "--json",
                ],
                cwd=port, env=env, check=False, capture_output=True, text=True,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            result = json.loads(run.stdout)
            self.assertEqual((result["executed"], result["passed"], result["failed"]), (1, 1, 0))


if __name__ == "__main__":
    unittest.main()
