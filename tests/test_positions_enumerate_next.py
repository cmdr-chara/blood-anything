import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from tests.fold_witness import streamed

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
CHECKOUT = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", ROOT.parent / "clones" / "itertools"))


def installed():
    return shutil.which("blood") and shutil.which("rustup")


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


STANDALONE = r"""
pub struct Pos<I, F> {
    pub iter: std::iter::Enumerate<I>,
    pub f: F,
}
impl<I, F> Pos<I, F>
where
    I: Iterator,
    F: FnMut(I::Item) -> bool,
{
    pub fn next_pos(&mut self) -> Option<usize> {
        let f = &mut self.f;
        self.iter.find_map(|(count, val)| if f(val) { Some(count) } else { None })
    }
}

#[derive(Clone, Copy)]
pub struct Wheel { pub index: u64, pub end: u64 }
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.index >= self.end { None } else {
            let at = self.index;
            self.index += 1;
            Some(at + 1)
        }
    }
}

pub fn drive(end: u64) -> u64 {
    let mut p = Pos { iter: Wheel { index: 0, end }.enumerate(), f: |x: u64| x > 2 };
    let mut s = 0u64;
    for _ in 0..4 {
        match p.next_pos() {
            Some(i) => s = s * 100 + i as u64,
            None => s = s * 100 + 99,
        }
    }
    s
}
"""

ORACLE_TAIL = r"""
fn main() {
    for end in [0u64, 2, 5, 9] {
        println!("{end}:{}", drive(end));
    }
}
"""

OVERRIDE = r"""
#![feature(try_trait_v2)]
use std::ops::Try;

pub struct Pos<I, F> {
    pub iter: std::iter::Enumerate<I>,
    pub f: F,
}
impl<I, F> Pos<I, F>
where
    I: Iterator,
    F: FnMut(I::Item) -> bool,
{
    pub fn next_pos(&mut self) -> Option<usize> {
        let f = &mut self.f;
        self.iter.find_map(|(count, val)| if f(val) { Some(count) } else { None })
    }
}

#[derive(Clone, Copy)]
pub struct Jump(pub u32);
impl Iterator for Jump {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        self.0 += 1;
        if self.0 > 4 { None } else { Some(self.0) }
    }
    fn try_fold<B, F, R>(&mut self, init: B, mut f: F) -> R
    where
        F: FnMut(B, u32) -> R,
        R: Try<Output = B>,
    {
        self.0 += 42;
        f(init, self.0)
    }
}

#[derive(Clone, Copy)]
pub struct Step(pub u32, pub u32);
impl Iterator for Step {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.0 >= self.1 { None } else { self.0 += 1; Some(self.0) }
    }
}

pub fn drive_pos<I, F>(iter: I, f: F) -> u64
where
    I: Iterator,
    F: FnMut(I::Item) -> bool,
{
    let mut p = Pos { iter: iter.enumerate(), f };
    p.next_pos().map(|i| i as u64).unwrap_or(99)
}
pub fn gt2(x: u32) -> bool { x > 2 }
pub fn jump_pos() -> u64 {
    drive_pos(Jump(0), gt2)
}
pub fn step_pos() -> u64 {
    drive_pos(Step(0, 4), gt2)
}

pub fn pick<I: Iterator<Item=u32>>(it: &mut std::iter::Enumerate<I>) -> Option<usize> {
    it.find_map(|(index, item)| if item > 2 { Some(index) } else { None })
}
pub fn pick_via<I: Iterator<Item=u32>>(it: &mut std::iter::Enumerate<I>) -> Option<usize> {
    pick(it)
}
pub fn pick_jump(it: &mut std::iter::Enumerate<Jump>) -> Option<usize> { pick_via(it) }
pub fn pick_step(it: &mut std::iter::Enumerate<Step>) -> Option<usize> { pick_via(it) }

pub struct Frame<I> { pub iter: std::iter::Enumerate<I> }
pub fn reduce<I: Iterator<Item=u32>>(frame: Frame<I>) -> u64 {
    frame.iter.fold(7u64, |acc, (index, value)| acc * 100 + index as u64 * 10 + value as u64)
}
pub fn relay<I: Iterator<Item=u32>>(frame: Frame<I>) -> u64 { reduce(frame) }
pub fn reduce_step(frame: Frame<Step>) -> u64 { relay(frame) }
pub struct Alternate;
impl Iterator for Alternate {
    type Item = u32;
    fn next(&mut self) -> Option<u32> { None }
    fn fold<B, F: FnMut(B, u32) -> B>(self, init: B, mut f: F) -> B { f(init, 42) }
}
pub fn reduce_alt(frame: Frame<Alternate>) -> u64 { relay(frame) }
"""

OVERRIDE_ORACLE = r"""
fn main() {
    println!("step:{}", step_pos());
    println!("jump:{}", jump_pos());
    assert_eq!(pick_jump(&mut Jump(0).enumerate()), Some(0));
    let mut it = Step(0, 4).enumerate();
    for _ in 0..3 {
        println!("pick:{}", pick_step(&mut it).unwrap_or(99));
    }
    assert_eq!(reduce_alt(Frame { iter: Alternate.enumerate() }), 742);
    for start in [0, 2, 4] {
        let mut iter = Step(0, 4).enumerate();
        for _ in 0..start { iter.next(); }
        println!("reduce:{start}:{}", reduce_step(Frame { iter }));
    }
}
"""

REVERSE = OVERRIDE + r"""
use std::iter::Enumerate;

impl DoubleEndedIterator for Step {
    fn next_back(&mut self) -> Option<u32> {
        if self.0 >= self.1 { return None; }
        self.1 -= 1;
        Some(self.1 + 1)
    }
}
impl ExactSizeIterator for Step {
    fn len(&self) -> usize { (self.1 - self.0) as usize }
}
impl DoubleEndedIterator for Jump {
    fn next_back(&mut self) -> Option<u32> { None }
    fn try_rfold<B, F, R>(&mut self, init: B, mut f: F) -> R
    where F: FnMut(B, u32) -> R, R: Try<Output=B> { f(init, 42) }
}
impl ExactSizeIterator for Jump {
    fn len(&self) -> usize { 1 }
}
impl DoubleEndedIterator for Alternate {
    fn next_back(&mut self) -> Option<u32> { None }
    fn rfold<B, F: FnMut(B, u32) -> B>(self, init: B, mut f: F) -> B { f(init, 42) }
}
impl ExactSizeIterator for Alternate {
    fn len(&self) -> usize { 1 }
}
pub fn back<I: DoubleEndedIterator<Item=u32> + ExactSizeIterator>(it: &mut Enumerate<I>) -> Option<usize> {
    it.by_ref().rev().find_map(|(index, item)| if item % 2 == 0 { Some(index) } else { None })
}
pub fn via<I: DoubleEndedIterator<Item=u32> + ExactSizeIterator>(it: &mut Enumerate<I>) -> Option<usize> {
    back(it)
}
pub fn back_jump(it: &mut Enumerate<Jump>) -> Option<usize> { via(it) }
pub fn back_step(it: &mut Enumerate<Step>) -> Option<usize> { via(it) }
pub fn reverse<I: DoubleEndedIterator<Item=u32> + ExactSizeIterator>(frame: Frame<I>) -> u64 {
    frame.iter.rfold(7u64, |acc, (index, value)| acc * 100 + index as u64 * 10 + value as u64)
}
pub fn pass<I: DoubleEndedIterator<Item=u32> + ExactSizeIterator>(frame: Frame<I>) -> u64 {
    reverse(frame)
}
pub fn reverse_step(frame: Frame<Step>) -> u64 { pass(frame) }
pub fn reverse_alt(frame: Frame<Alternate>) -> u64 { pass(frame) }
"""

REVERSE_ORACLE = r"""
fn main() {
    assert_eq!(back_jump(&mut Jump(0).enumerate()), Some(0));
    assert_eq!(reverse_alt(Frame { iter: Alternate.enumerate() }), 742);
    for end in [0, 1, 2, 5, 6, 7] {
        for start in [0, 1, 3] {
            let mut iter = Step(0, end).enumerate();
            for _ in 0..start { iter.next(); }
            let folded = reverse_step(Frame { iter: iter.clone() });
            print!("{end} {start} {folded}");
            for _ in 0..5 { print!(" {}", back_step(&mut iter).unwrap_or(99)); }
            println!();
        }
    }
}
"""

REAL_ORACLE = r"""
use itertools::Itertools;

fn main() {
    use std::cell::Cell;
    for end in [0u64, 1, 2, 5, 9] {
        for start in [0u64, 1, 3] {
            let calls = Cell::new(0u64);
            let mut it = (0..end as usize).map(|i| i as u64 + 1).positions(|x| {
                calls.set(calls.get() + 1);
                (x + calls.get()) % 3 == 0
            });
            for _ in 0..start { it.next(); }
            let consumed = calls.get();
            println!("init {end} {start} {consumed}");
            let mut hits = 0u64;
            let sum = it.clone().fold(7u64, |acc, i| {
                hits += 1;
                acc * 10 + i as u64
            });
            println!("fold {sum} {hits} {}", calls.get());
            calls.set(consumed);
            let mut reverse = it.clone();
            let mut hits = 0u64;
            let sum = reverse.clone().rfold(7u64, |acc, i| {
                hits += 1;
                acc * 10 + i as u64
            });
            println!("rfold {sum} {hits} {}", calls.get());
            calls.set(consumed);
            for _ in 0..4 {
                let result = reverse.next_back().unwrap_or(99);
                println!("back {result} {}", calls.get());
            }
            calls.set(consumed);
            for _ in 0..4 {
                let result = it.next().unwrap_or(99);
                println!("step {result} {}", calls.get());
            }
        }
    }
}
"""

WITNESS_WHEEL = r"""
@derive(Copy)
pub struct Wheel { pub index: u64, pub end: u64 }
impl BaTrait_std_iter_ExactSizeIterator for Wheel {
    fn len(arg0: Self) -> u64 { arg0.end - arg0.index }
}
impl BaTrait_std_iter_DoubleEndedIterator<u64> for Wheel {
    fn next_back(mut arg0: Self) -> Option<u64> {
        if arg0.index >= arg0.end { Option<u64>.None } else {
            arg0.end -= 1
            Option<u64>.Some(arg0.end + 1)
        }
    }
    fn nth_back(mut arg0: Self, move arg1: u64) -> Option<u64> {
        if arg1 >= arg0.end - arg0.index { arg0.end = arg0.index } else { arg0.end -= arg1 }
        BaTrait_std_iter_DoubleEndedIterator.next_back(mut arg0)
    }
}
impl BaTrait_std_iter_Iterator<u64> for Wheel {
    fn all_G(mut arg0: Self, arg1: (move u64) -> bool) -> bool { loop { match BaTrait_std_iter_Iterator.next(mut arg0) { .Some(v) => { if !arg1(move v) { return false } }, .None => return true } } }

    fn count(move arg0: Self) -> u64 { arg0.end - arg0.index }
    fn item_clone(arg0: u64) -> u64 { arg0 }
    fn item_cmp(arg0: u64, arg1: u64) -> Ext_std__cmp__Ordering { Ext_std__cmp__Ordering.Equal }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<u64> { [] }
    fn item_eq(arg0: u64, arg1: u64) -> bool { arg0 == arg1 }
    fn item_lt(arg0: u64, arg1: u64) -> bool { arg0 < arg1 }
    fn item_ne(arg0: u64, arg1: u64) -> bool { arg0 != arg1 }
    fn last(move arg0: Self) -> Option<u64> { Option<u64>.None }
    fn next(mut arg0: Self) -> Option<u64> {
        if arg0.index >= arg0.end { Option<u64>.None } else {
            let at = arg0.index
            arg0.index += 1
            Option<u64>.Some(at + 1)
        }
    }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<u64> {
        let advanced = arg0.index + arg1
        if advanced < arg0.end { arg0.index = advanced } else { arg0.index = arg0.end }
        BaTrait_std_iter_Iterator.next(mut arg0)
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let n = arg0.end - arg0.index
        (n, Option<u64>.Some(n))
    }
}

"""

WITNESS_GT = r"""
@derive(Copy)
pub struct GtTwo {}
impl BaFnMutV<u64, bool> for GtTwo {
    fn invoke(mut this: Self, move arg0: u64) -> bool { arg0 > 2u64 }
}

"""


STATEFUL = r"""
@derive(Copy)
pub struct Counter { pub calls: u64 }
impl BaFnMutV<u64, bool> for Counter {
    fn invoke(mut this: Self, move arg0: u64) -> bool {
        this.calls += 1
        (arg0 + this.calls) % 3 == 0
    }
}
"""


def positions_cases(lines):
    cases = []
    for line in lines:
        kind, *data = line.split()
        if kind == "init":
            end, start, consumed = data
            cases.append([f"""
test "positions end {end} after {start} calls" {{
    let p = Positions<Wheel, Counter> {{
        iter: Ext_std__iter__Enumerate<Wheel> {{
            iter: Wheel {{ index: {consumed}, end: {end} }}, count: {consumed}
        }},
        f: Counter {{ calls: {consumed} }}
    }}
    let rev = p.clone()
"""])
        elif kind in ("fold", "rfold"):
            total, hits, _ = data
            cases[-1].append(f"""
    let {kind}Hits: u64 = 0
    let {kind}Result = adaptors__Positions_I__F__{kind}<u64, Wheel, Counter, u64>(
        move p.clone(), move 7u64,
        {{ (move acc: u64, i: u64) -> u64 => {{ {kind}Hits += 1; acc * 10 + i }} }}
    )
    assert {kind}Result == {total}u64
    assert {kind}Hits == {hits}u64
""")
        elif kind == "back":
            expected, calls = data
            remaining = int(end) - (int(calls) - int(consumed))
            cases[-1].append(f"""
    assert match adaptors__Positions_I__F__next_back<u64, Wheel, Counter>(mut rev) {{
        .Some(i) => i == {expected}u64, .None => {expected}u64 == 99u64
    }}
    assert rev.iter.iter.end == {remaining}u64
    assert rev.iter.count == {consumed}u64
    assert rev.f.calls == {calls}u64
""")
        else:
            expected, calls = data
            cases[-1].append(f"""
    assert match adaptors__Positions_I__F__next<u64, Wheel, Counter>(mut p) {{
        .Some(i) => i == {expected}u64, .None => {expected}u64 == 99u64
    }}
    assert p.iter.iter.index == {calls}u64
    assert p.iter.count == {calls}u64
    assert p.f.calls == {calls}u64
""")
    return "\n".join("".join(case) + "}\n" for case in cases)


@unittest.skipUnless(installed(), "blood/rustup missing")
class PositionsEnumerateNext(unittest.TestCase):
    def translate(self, source, name="probe"):
        tmp = Path(tempfile.mkdtemp(prefix="ba-positions-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        src = tmp / f"{name}.rs"
        src.write_text(source)
        out = tmp / "port"
        result = subprocess.run(
            CLI + [str(src), str(out)],
            capture_output=True,
            text=True,
            env=blood_env(),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-2000:])
        return out

    def rust_oracle(self, source, tail):
        tmp = Path(tempfile.mkdtemp(prefix="ba-pos-oracle-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        src = tmp / "oracle.rs"
        src.write_text(source + tail)
        binary = tmp / "oracle"
        build = subprocess.run(
            ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", str(src), "-o", str(binary)],
            capture_output=True,
            text=True,
        )
        self.assertEqual(build.returncode, 0, build.stderr[-1500:])
        run = subprocess.run([str(binary)], capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr)
        return run.stdout

    def compare(self, port, source, count):
        test = port / "positions_test.blood"
        test.write_text("namespace baport\n" + source)
        env = blood_env()
        checked = subprocess.check_output(
            ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
            cwd=port, text=True, env=env,
        )
        report = json.loads(checked)
        self.assertTrue(report["ok"])
        self.assertEqual(report["diagnostics"], [])
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port / "native-db", test.name],
            cwd=port, capture_output=True, text=True, env=env,
        )
        output = native.stdout + native.stderr
        self.assertEqual(native.returncode, 0, output)
        self.assertIn(
            f"picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0", output
        )

    def test_cursor_next_direct_generic(self):
        lines = self.rust_oracle(STANDALONE, ORACLE_TAIL).splitlines()
        oracle = dict(line.split(":", 1) for line in lines)
        self.assertEqual(oracle, {"0": "99999999", "2": "99999999", "5": "2030499", "9": "2030405"})
        out = self.translate(STANDALONE)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(items["Pos::<I, F>::next_pos"]["todo"])
        tests = []
        for end in [0, 2, 5, 9]:
            steps = "\n        ".join(
                "match Pos_I__F__next_pos<u64, Wheel, GtTwo>(mut p) { .Some(i) => s = s * 100 + i, .None => s = s * 100 + 99 }"
                for _ in range(4)
            )
            tests.append(f"""
test "positions end {end}" {{
    let p = Pos<Wheel, GtTwo> {{
        iter: Ext_std__iter__Enumerate<Wheel> {{ iter: Wheel {{ index: 0, end: {end} }}, count: 0 }},
        f: GtTwo {{}}
    }}
    let s: u64 = 0
        {steps}
    assert s == {oracle[str(end)]}u64
}}
""")
        self.compare(out, WITNESS_GT + "\n".join(tests), 4)

    def test_override_rejected(self):
        # Concrete callers cannot instantiate the FnMut witness at all
        # (closures and function items alike): the orthogonal concrete
        # callback limitation rejects them before the try_fold
        # obligation is even reached. The generic body must still carry
        # the exact witness signature, and the overriding-try_fold
        # fixture must not translate any further than the plain one.
        oracle = self.rust_oracle(OVERRIDE, OVERRIDE_ORACLE)
        self.assertIn("step:2", oracle)
        self.assertIn("jump:0", oracle)
        out = self.translate(OVERRIDE)
        report = json.loads((out / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(items["Pos::<I, F>::next_pos"]["todo"])
        self.assertEqual(items["drive_pos"]["todo"], "callable generic argument")
        self.assertEqual(items["step_pos"]["todo"], "blocked by drive_pos")
        self.assertEqual(items["jump_pos"]["todo"], "blocked by drive_pos")
        port = (out / "port.blood").read_text()
        signature = next(
            line for line in port.splitlines() if "fn Pos_I__F__next_pos" in line
        )
        self.assertIn("I: BaTrait_std_iter_Iterator<I_Item>", signature)
        self.assertIn("F: BaFnMutV<I_Item, bool>", signature)

        # Without an opaque callback, only Jump's custom reduction blocks
        # specialization, including through the intermediate generic caller.
        self.assertIsNone(items["pick_step"]["todo"])
        self.assertIn("blocked by pick_via__Jump", items["pick_jump"]["todo"])
        instances = {row["name"]: row["todo"] for row in report["instances"]}
        self.assertEqual(instances["pick__Jump"], "iterator try_fold witness")
        self.assertIsNone(instances["pick__Step"])
        answers = re.findall(r"^pick:(\d+)$", oracle, re.M)
        self.assertEqual(answers, ["2", "3", "99"])
        cases = []
        for method in ("pick<Step>", "pick__Step", "pick_via<Step>", "pick_via__Step", "pick_step"):
            steps = "\n".join(
                f"assert match {method}(mut it) {{ .Some(i) => i == {value}u64, "
                f".None => {value}u64 == 99u64 }}"
                for value in answers
            )
            cases.append(f"""
test "{method} through Enumerate" {{
    let it = Ext_std__iter__Enumerate<Step> {{
        iter: Step {{ field0: 0, field1: 4 }}, count: 0
    }}
    {steps}
    assert it.iter.field0 == 4u32
    assert it.count == 4u64
}}
""")
        self.assertIsNotNone(items["reduce_alt"]["todo"])
        self.assertIsNotNone(instances["reduce__Alternate"])
        self.assertIsNone(items["reduce_step"]["todo"])
        reductions = re.findall(r"^reduce:(\d+):(\d+)$", oracle, re.M)
        self.assertEqual(len(reductions), 3)
        for method in ("reduce<Step>", "reduce__Step", "relay<Step>", "relay__Step", "reduce_step"):
            for start, expected in reductions:
                cases.append(f"""
test "{method} after {start} reads" {{
    let frame = Frame<Step> {{
        iter: Ext_std__iter__Enumerate<Step> {{
            iter: Step {{ field0: {start}, field1: 4 }}, count: {start}
        }}
    }}
    assert {method}(move frame) == {expected}u64
}}
""")
        self.compare(out, streamed("Step", "u32") + "\n".join(cases), 20)

    def test_reverse_reductions(self):
        lines = self.rust_oracle(REVERSE, REVERSE_ORACLE).splitlines()
        self.assertEqual(len(lines), 18)
        out = self.translate(REVERSE)
        report = json.loads((out / "translation.json").read_text())
        items = {row["rust"]: row["todo"] for row in report["functions"]}
        instances = {row["name"]: row["todo"] for row in report["instances"]}
        for caller, target in (("back_jump", "back__Jump"), ("reverse_alt", "reverse__Alternate")):
            self.assertIn("blocked by", items[caller])
            self.assertEqual(instances[target], "reverse iterator reduction witness")
        cases = []
        for line in lines:
            end, start, folded, *answers = map(int, line.split())
            count = min(start, end)
            cursor = f"""Ext_std__iter__Enumerate<Step> {{
                iter: Step {{ field0: {count}, field1: {end} }}, count: {count}
            }}"""
            for method in ("back<Step>", "back__Step", "via<Step>", "via__Step", "back_step"):
                steps = "\n".join(
                    f"assert match {method}(mut it) {{ .Some(i) => i == {value}u64, "
                    f".None => {value}u64 == 99u64 }}"
                    for value in answers
                )
                cases.append(f"""
test "{method} end {end} after {start} reads" {{
    let it = {cursor}
    {steps}
    assert it.iter.field1 == {count}u32
    assert it.count == {count}u64
}}
""")
            for method in ("reverse<Step>", "reverse__Step", "pass<Step>", "pass__Step", "reverse_step"):
                cases.append(f"""
test "{method} end {end} after {start} reads" {{
    let frame = Frame<Step> {{ iter: {cursor} }}
    assert {method}(move frame) == {folded}u64
}}
""")
        self.compare(out, "\n".join(cases), 180)

    def test_reverse_length_before_poll(self):
        source = REVERSE.replace(
            "fn len(&self) -> usize { (self.1 - self.0) as usize }",
            "fn len(&self) -> usize { assert!(self.1 == 7); (self.1 - self.0) as usize }",
        )
        oracle = self.rust_oracle(source, r"""
fn main() {
    for end in [0, 7] {
        let first = std::panic::catch_unwind(|| back_step(&mut Step(0, end).enumerate()));
        let sum = std::panic::catch_unwind(|| reverse_step(Frame { iter: Step(0, end).enumerate() }));
        if end == 0 {
            assert!(first.is_err() && sum.is_err());
            println!("panic panic");
        } else {
            println!("{} {}", first.unwrap().unwrap(), sum.unwrap());
        }
    }
}
""")
        self.assertEqual(oracle.splitlines(), ["panic panic", "5 767564534231201"])
        out = self.translate(source)
        port = (out / "port.blood").read_text()
        for symbol in ("back", "back__Step", "reverse", "reverse__Step"):
            body = re.search(rf"^pub fn {symbol}[<(].*?^}}", port, re.M | re.S)[0]
            self.assertEqual(body.count("BaTrait_std_iter_ExactSizeIterator.len("), 1)
            self.assertLess(body.index("ExactSizeIterator.len("), body.index("while true"))
        cases = ["namespace baport"]
        for end in (0, 7):
            for method in ("back<Step>", "back__Step", "back_step", "reverse<Step>",
                           "reverse__Step", "reverse_step"):
                cases.append(f"""
test "{method} len for {end}" {{
    let it = Ext_std__iter__Enumerate<Step> {{
        iter: Step {{ field0: 0, field1: {end} }}, count: 0
    }}
""")
                if method.startswith("back"):
                    cases.append(f"assert match {method}(mut it) {{ .Some(i) => i == 5u64, .None => false }}")
                else:
                    cases.append("let frame = Frame<Step> { iter: it }")
                    cases.append(f"assert {method}(move frame) == 767564534231201u64")
                cases.append("}")
        test = out / "timing_test.blood"
        test.write_text("\n".join(cases))
        checked = subprocess.check_output(
            ["blood", "check", "--json", "--all-errors", "--db", out / "check-db"],
            cwd=out, text=True, env=blood_env(),
        )
        self.assertEqual(json.loads(checked)["diagnostics"], [])
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", out / "native-db", test.name],
            cwd=out, capture_output=True, text=True, env=blood_env(),
        )
        output = native.stdout + native.stderr
        self.assertEqual(native.returncode, 1, output)
        self.assertIn("listed=0 picked=12 executed=12 passed=6 failed=6 skipped=0 refused=0", output)
        self.assertEqual(output.count("assertion_failed in baport:baport.Step_len"), 6)
        self.assertEqual(output.count("len for 0 (depth"), 6)

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_positions_next(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            pins = json.loads((ROOT / "benchmarks/sources.json").read_text())
            head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=CHECKOUT, text=True)
            self.assertEqual(head.strip(), pins["rust-itertools/itertools"])
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="pos-oracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            (root / "oracle/src/main.rs").write_text(REAL_ORACLE)
            oracle_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root / "oracle",
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            observations = oracle_run.stdout.splitlines()
            self.assertEqual(len(observations), 165)

            port = root / "port"
            translated = subprocess.run(
                [*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            key = "<adaptors::Positions<I, F> as std::iter::Iterator>::next"
            self.assertIsNone(items[key]["todo"])
            self.assertIsNone(items["<adaptors::Positions<I, F> as std::iter::Iterator>::fold"]["todo"])

            self.compare(port, WITNESS_WHEEL + streamed("Wheel", "u64") + STATEFUL + positions_cases(observations), 15)
