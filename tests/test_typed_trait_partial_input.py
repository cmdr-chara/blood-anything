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
use std::cell::Cell;
use std::fmt;

#[derive(Clone)]
pub struct Rec<'a> {
    pub level: u32,
    args: fmt::Arguments<'a>,
    pub line: Option<u32>,
    hidden: Option<*const u32>,
}

impl<'a> Rec<'a> {
    pub fn new() -> Rec<'a> {
        Rec { level: 1, args: format_args!(""), line: Some(4), hidden: None }
    }
    pub fn with_level(level: u32) -> Rec<'static> {
        Rec { level, args: format_args!(""), line: Some(4), hidden: None }
    }
    pub fn with_parts(level: u32, line: Option<u32>) -> Rec<'static> {
        Rec { level, args: format_args!(""), line, hidden: None }
    }
}

pub trait Sink {
    fn put(&self, r: &Rec<'_>) -> u32;
}

pub struct Tape { pub expect: u32 }
impl Sink for Tape {
    fn put(&self, r: &Rec<'_>) -> u32 {
        if r.line != Some(4) { return 0; }
        if r.level != self.expect { return 1; }
        1000 + self.expect * 10 + r.level
    }
}

pub struct Other { pub expect: u32 }
impl Sink for Other {
    fn put(&self, r: &Rec<'_>) -> u32 {
        if r.line != Some(4) { return 0; }
        if r.level != self.expect { return 1; }
        2000 + self.expect * 10 + r.level
    }
}

impl<T> Sink for &'_ T where T: ?Sized + Sink {
    fn put(&self, r: &Rec<'_>) -> u32 { (**self).put(r) }
}

pub fn forward<T: Sink + ?Sized>(logger: &T, r: &Rec<'_>) -> u32 {
    <&T as Sink>::put(&logger, r)
}

pub fn ordered_tape(order: &mut u32) -> u32 {
    let result = forward::<Tape>(
        &{ *order = *order * 10 + 1; Tape { expect: 9 } },
        &{ *order = *order * 10 + 2; Rec::with_parts(9, Some(4)) },
    );
    *order = *order * 10 + 3;
    result * 1000 + *order
}

pub fn ordered_error_tape(order: &mut u32) -> u32 {
    let result = forward::<Tape>(
        &{ *order = *order * 10 + 1; Tape { expect: 9 } },
        &{ *order = *order * 10 + 2; Rec::with_parts(8, Some(4)) },
    );
    *order = *order * 10 + 3;
    result * 1000 + *order
}

pub struct Bad;
impl Sink for Bad {
    fn put(&self, r: &Rec<'_>) -> u32 { let _ = &r.hidden; 0 }
}

#[derive(Clone)]
pub struct Child<'a> {
    pub n: u32,
    args: fmt::Arguments<'a>,
    hidden: Option<*const u32>,
}
impl<'a> Child<'a> {
    pub fn new() -> Child<'a> { Child { n: 2, args: format_args!(""), hidden: None } }
}

#[derive(Clone)]
pub struct NestedRec<'a> {
    pub child: Option<Child<'a>>,
    args: fmt::Arguments<'a>,
    hidden: Option<*const u32>,
}
impl<'a> NestedRec<'a> {
    pub fn new() -> NestedRec<'a> {
        NestedRec { child: Some(Child::new()), args: format_args!(""), hidden: None }
    }
}

pub trait NestedSink {
    fn put_nested(&self, r: &NestedRec<'_>) -> u32;
}
pub struct Nest;
impl NestedSink for Nest {
    fn put_nested(&self, _r: &NestedRec<'_>) -> u32 { 5 }
}
impl<T> NestedSink for &'_ T where T: ?Sized + NestedSink {
    fn put_nested(&self, r: &NestedRec<'_>) -> u32 { (**self).put_nested(r) }
}
pub fn forward_nested<T: NestedSink + ?Sized>(logger: &T, r: &NestedRec<'_>) -> u32 {
    <&T as NestedSink>::put_nested(&logger, r)
}

pub struct Inner { pub n: u32 }
pub struct CellRec<'a> {
    state: std::cell::RefCell<Vec<Inner>>,
    args: fmt::Arguments<'a>,
    hidden: Option<*const u32>,
}
impl<'a> CellRec<'a> {
    pub fn state_len(&self) -> usize { self.state.borrow().len() }
}
pub trait CellSink {
    fn put_cell(&self, r: &CellRec<'_>);
}
impl<T> CellSink for &'_ T where T: ?Sized + CellSink {
    fn put_cell(&self, r: &CellRec<'_>) { (**self).put_cell(r) }
}

pub trait EffectSink {
    fn effect_put(&self, r: &Rec<'_>) -> u32;
}
pub struct CellTape { pub expect: u32, pub events: Cell<u32> }
impl EffectSink for CellTape {
    fn effect_put(&self, r: &Rec<'_>) -> u32 {
        let n = self.events.get() + 1;
        self.events.set(n);
        self.expect + r.level + n
    }
}
impl<T> EffectSink for &'_ T where T: ?Sized + EffectSink {
    fn effect_put(&self, r: &Rec<'_>) -> u32 { (**self).effect_put(r) }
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

ORACLE_MAIN = r'''
fn main() {
    let mut order = 0u32;
    let ordered = ordered_tape(&mut order);
    assert_eq!(order, 123);
    let mut error_order = 0u32;
    let ordered_error = ordered_error_tape(&mut error_order);
    assert_eq!(error_order, 123);

    let tape = Tape { expect: 9 };
    let other = Other { expect: 7 };
    let rec9 = Rec::with_parts(9, Some(4));
    let rec7 = Rec::with_parts(7, Some(4));
    let wrong_level = Rec::with_parts(8, Some(4));
    let wrong_line = Rec::with_parts(9, None);
    let tape_direct = <&Tape as Sink>::put(&&tape, &rec9);
    let other_direct = <&Other as Sink>::put(&&other, &rec7);
    let tape_specialized = Tape::put(&tape, &rec9);
    let other_specialized = Other::put(&other, &rec7);
    let tape_error = Tape::put(&tape, &wrong_level);
    let other_error = Other::put(&other, &wrong_line);

    let mut effects = 0u32;
    let inline = forward::<Tape>(
        &{ effects = effects * 10 + 1; Tape { expect: 9 } },
        &{ effects = effects * 10 + 2; Rec::with_parts(9, Some(4)) },
    );
    assert_eq!(effects, 12);

    let nested = NestedRec::new();
    let nested_result = forward_nested::<Nest>(&Nest, &nested);

    println!("ordered={ordered}");
    println!("ordered_error={ordered_error}");
    println!("tape_direct={tape_direct}");
    println!("other_direct={other_direct}");
    println!("tape_specialized={tape_specialized}");
    println!("other_specialized={other_specialized}");
    println!("tape_error={tape_error}");
    println!("other_error={other_error}");
    println!("inline={inline}");
    println!("nested={nested_result}");
}
'''


@unittest.skipUnless(installed(), "pinned rust toolchain or blood is unavailable")
class TypedTraitPartialInput(unittest.TestCase):
    def test_shared_partial_input_in_trait_dispatch(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle-bin"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", binary],
                check=True,
            )
            oracle_run = subprocess.run([binary], check=True, capture_output=True, text=True)
            oracle_values = dict(
                line.split("=", 1) for line in oracle_run.stdout.strip().splitlines()
            )
            expected_keys = {
                "ordered", "ordered_error", "tape_direct", "other_direct",
                "tape_specialized", "other_specialized", "tape_error", "other_error",
                "inline", "nested",
            }
            self.assertEqual(set(oracle_values), expected_keys)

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
                "ordered_tape",
                "ordered_error_tape",
                "_T_put_nested",
                "forward_nested",
                "Rec__a__new",
                "Rec__a__with_level",
                "Rec__a__with_parts",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertIn("unavailable field Rec.hidden", items["Bad_put"]["todo"])
            self.assertIsNotNone(items["_T_put_cell"]["todo"])
            self.assertIsNotNone(items["forward_mut"]["todo"])
            self.assertIsNotNone(items["NestedRec__a__new"]["todo"])
            text = (port / "port.blood").read_text()
            self.assertIn("pub struct NestedRecView { child: Option<ChildView>, args: BaFmtArguments }", text)
            self.assertIn("pub struct CellRecView { args: BaFmtArguments, state: Option<u64> }", text)
            self.assertTrue(
                items["_T_put_cell"]["todo"].startswith("unstable snapshot input CellRec"),
                items["_T_put_cell"]["todo"],
            )
            self.assertNotIn("impl BaTrait_EffectSink for CellTape", text)

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])

            v = oracle_values
            behavior = f'''namespace baport

test "partial trait inputs dispatch distinct implementors and preserve effects" {{
    assert ordered_tape(mut 0) == {v["ordered"]}
    assert ordered_error_tape(mut 0) == {v["ordered_error"]}

    let tape = Tape {{ expect: 9 }}
    let other = Other {{ expect: 7 }}
    let rec9 = Rec__a__with_parts(9, Option<u32>.Some(4))
    let rec7 = Rec__a__with_parts(7, Option<u32>.Some(4))
    let wrong_level = Rec__a__with_parts(8, Option<u32>.Some(4))
    let wrong_line = Rec__a__with_parts(9, Option<u32>.None)
    assert _T_put<Tape>(tape, rec9) == {v["tape_direct"]}
    assert _T_put<Other>(other, rec7) == {v["other_direct"]}
    assert forward<Tape>(tape, rec9) == {v["tape_direct"]}
    assert forward<Other>(other, rec7) == {v["other_direct"]}
    assert Tape_put(tape, rec9) == {v["tape_specialized"]}
    assert Other_put(other, rec7) == {v["other_specialized"]}
    assert Tape_put(tape, wrong_level) == {v["tape_error"]}
    assert Other_put(other, wrong_line) == {v["other_error"]}

    let effects = 0u32
    let inline = forward<Tape>(
        {{ effects = effects * 10u32 + 1u32; Tape {{ expect: 9 }} }},
        {{ effects = effects * 10u32 + 2u32; Rec__a__with_parts(9, Option<u32>.Some(4)) }}
    )
    assert inline == {v["inline"]}
    assert effects == 12u32

    let nested = NestedRecView {{ child: Option<ChildView>.Some(ChildView {{ n: 2, args: BaFmtArguments {{ text: "", literal: Option<str>.Some("") }} }}), args: BaFmtArguments {{ text: "", literal: Option<str>.Some("") }} }}
    assert _T_put_nested<Nest>(Nest {{  }}, nested) == {v["nested"]}
    assert forward_nested<Nest>(Nest {{  }}, nested) == {v["nested"]}
}}
'''
            (port / "behavior.blood").write_text(behavior)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
