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
use alloc::string::String;

extern crate alloc;

#[derive(Clone)]
pub enum BranchError {
    Pattern { pid: usize, err: u8 },
    Nfa,
    Other,
}

impl core::fmt::Display for BranchError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            BranchError::Pattern { pid, .. } => {
                write!(f, "error parsing pattern {}", pid)
            }
            BranchError::Nfa => write!(f, "error building NFA"),
            BranchError::Other => f.write_str("other error"),
        }
    }
}

pub struct MultiWrite;

impl core::fmt::Display for MultiWrite {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "first")?;
        write!(f, "second")
    }
}

pub struct NoWrite;

impl core::fmt::Display for NoWrite {
    fn fmt(&self, _f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        Ok(())
    }
}

pub struct Manual;

impl alloc::string::ToString for Manual {
    fn to_string(&self) -> String {
        String::from("manual")
    }
}

pub struct Counted(pub std::cell::Cell<usize>);

impl core::fmt::Display for Counted {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.0.set(self.0.get() + 1);
        write!(f, "count {}", self.0.get())
    }
}
'''

APP = r'''
use depfmt::{BranchError, Counted, Manual, MultiWrite, NoWrite};

pub fn convert(err: BranchError) -> String {
    err.to_string()
}

pub fn convert_ref(err: &BranchError) -> String {
    err.to_string()
}

pub fn effect(pid: usize) -> (usize, String) {
    let mut calls = 0usize;
    let text = { calls += 1; BranchError::Pattern { pid, err: 2 } }.to_string();
    (calls, text)
}

pub fn generic_pair<T: Copy>(x: T, err: BranchError) -> (T, String) {
    (x, err.to_string())
}

pub fn multi(x: MultiWrite) -> String {
    x.to_string()
}

pub fn no_write(x: NoWrite) -> String {
    x.to_string()
}

pub fn manual(x: Manual) -> String {
    x.to_string()
}

pub fn counted(x: Counted) -> String {
    x.to_string()
}
'''

ORACLE = r'''
use depfmt::BranchError;
fn main() {
    println!("{}", app::convert(BranchError::Pattern { pid: 3, err: 9 }));
    println!("{}", app::convert(BranchError::Nfa));
    println!("{}", app::convert(BranchError::Other));
    println!("{}", app::convert_ref(&BranchError::Pattern { pid: 4, err: 8 }));
    let effect = app::effect(7);
    println!("{}|{}", effect.0, effect.1);
    println!("{}|{}", app::generic_pair(5u32, BranchError::Nfa).0, app::generic_pair(5u32, BranchError::Nfa).1);
    println!("{}|{}", app::generic_pair(6u64, BranchError::Other).0, app::generic_pair(6u64, BranchError::Other).1);
}
'''


def installed():
    return shutil.which("blood")


@unittest.skipUnless(installed(), "requires Blood")
class ExternalDisplayToString(unittest.TestCase):
    def test_branching_external_display_tostring_matches_rust(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dep = root / "dep"
            app = root / "app"
            (dep / "src").mkdir(parents=True)
            (app / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text(
                '[package]\nname="depfmt"\nversion="0.1.0"\nedition="2021"\n'
            )
            (dep / "src/lib.rs").write_text(DEP)
            (app / "Cargo.toml").write_text(
                '[package]\nname="app"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\ndepfmt={path="../dep"}\n'
            )
            (app / "src/lib.rs").write_text(APP)
            (app / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.check_output(["cargo", "run", "--quiet"], cwd=app, text=True).splitlines()
            self.assertEqual(len(oracle), 7)

            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ("convert", "convert_ref", "effect", "generic_pair"):
                self.assertIsNone(items[name]["todo"], name)
            for name in ("multi", "no_write", "manual", "counted"):
                self.assertIsNotNone(items[name]["todo"], name)

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check"], cwd=port,
                capture_output=True, text=True,
            )
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            self.assertTrue(json.loads(checked.stdout)["ok"])

            def branch_pattern(pid: int, err: int) -> str:
                return f"Ext_depfmt__BranchError.Pattern {{ pid: {pid}u64, err: {err}u8 }}"

            def quoted(text: str) -> str:
                return json.dumps(text)

            (port / "behavior.blood").write_text("\n".join([
                "namespace baport",
                "",
                'test "external display tostring oracle" {',
                f'    assert convert({branch_pattern(3, 9)}) == {quoted(oracle[0])}',
                '    assert convert(Ext_depfmt__BranchError.Nfa) == ' + quoted(oracle[1]),
                '    assert convert(Ext_depfmt__BranchError.Other) == ' + quoted(oracle[2]),
                f'    assert convert_ref({branch_pattern(4, 8)}) == {quoted(oracle[3])}',
                f'    assert effect(7u64) == (1u64, {quoted(oracle[4].split("|", 1)[1])})',
                f'    assert generic_pair<u32>(5u32, Ext_depfmt__BranchError.Nfa) == (5u32, {quoted(oracle[5].split("|", 1)[1])})',
                f'    assert generic_pair<u64>(6u64, Ext_depfmt__BranchError.Other) == (6u64, {quoted(oracle[6].split("|", 1)[1])})',
                '}',
                '',
            ]))
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            run = subprocess.run(
                [
                    "blood", "test", "external display tostring oracle",
                    "--engine", "native", "--db", root / "blood-test.db", "--json",
                ],
                cwd=port, env=env, check=True, capture_output=True, text=True,
            )
            result = json.loads(run.stdout)
            self.assertEqual((result["executed"], result["passed"], result["failed"]), (1, 1, 0))


if __name__ == "__main__":
    unittest.main()
