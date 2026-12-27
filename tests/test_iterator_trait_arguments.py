import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

SOURCE = r"""
pub trait Stamp<T> {
    type Mark;
    fn stamp(&mut self, val: T) -> Self::Mark;
    fn width(&self) -> usize;
}
#[derive(Clone, Copy)]
pub struct Cursor { pub start: i32, pub end: i32 }
impl Iterator for Cursor {
    type Item = i32;
    fn size_hint(&self) -> (usize, Option<usize>) { ((self.end - self.start) as usize, None) }
    fn next(&mut self) -> Option<i32> {
        if self.start >= self.end { return None; }
        self.start += 1;
        Some(self.start)
    }
}
impl DoubleEndedIterator for Cursor {
    fn next_back(&mut self) -> Option<i32> {
        if self.start >= self.end { return None; }
        self.end -= 1;
        Some(self.end + 1)
    }
}
#[derive(Clone, Copy)]
pub struct Counter { pub n: i32 }
impl Stamp<i32> for Counter {
    type Mark = i64;
    fn stamp(&mut self, val: i32) -> i64 {
        self.n += 1;
        (val * 10 + self.n) as i64
    }
    fn width(&self) -> usize { self.n as usize }
}
pub struct Both<I, S> { pub inner: I, pub op: S }
impl<I: Iterator, S: Stamp<I::Item>> Both<I,S> {
    pub fn take(&mut self) -> Option<S::Mark> {
        self.inner.next().map(|x| self.op.stamp(x))
    }
    pub fn width(&self) -> usize { self.op.width() + self.inner.size_hint().0 }
}
impl<I: DoubleEndedIterator, S: Stamp<I::Item>> Both<I,S> {
    pub fn back(&mut self) -> Option<S::Mark> {
        self.inner.next_back().map(|x| self.op.stamp(x))
    }
}
pub fn front(x: &mut Both<Cursor,Counter>) -> Option<i64> { x.take() }
pub fn rear(x: &mut Both<Cursor,Counter>) -> Option<i64> { x.back() }
pub fn length(x: &Both<Cursor,Counter>) -> usize { x.width() }
pub fn ambiguous<I, S>(i: &mut I, s: &mut S) -> Option<<S as Stamp<I::Item>>::Mark>
where I: Iterator, S: Stamp<I::Item> + Stamp<i16> {
    i.next().map(|v| s.stamp(v))
}
"""

ORACLE = r"""
fn main() {
    let mut x = Both { inner: Cursor { start: -2, end: 1 }, op: Counter { n: 4 } };
    println!("{}", length(&x));
    println!("{}", front(&mut x).unwrap());
    println!("{}", rear(&mut x).unwrap());
    println!("{}", front(&mut x).unwrap());
    assert_eq!(rear(&mut x), None);
    assert_eq!(front(&mut x), None);
    println!("{} {} {}", x.inner.start, x.inner.end, x.op.n);
}
"""

WITNESSES = r"""
impl BaTrait_Stamp<i32, i64> for Counter {
    fn stamp_T(mut arg0: Self, move arg1: i32) -> i64 {
        arg0.n += 1
        (arg1 * 10 + arg0.n).to_i64()
    }
    fn width_T(arg0: Self) -> u64 { arg0.n.to_u64() }
}

pub struct Manual { state: Cursor }
impl BaTrait_std_iter_Iterator<i32> for Manual {
    fn next(mut arg0: Self) -> Option<i32> {
        Cursor_next(mut arg0.state)
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        Cursor_size_hint(arg0.state)
    }
}
impl BaTrait_std_iter_DoubleEndedIterator<i32> for Manual {
    fn next_back(mut arg0: Self) -> Option<i32> {
        Cursor_next_back(mut arg0.state)
    }
}
"""


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("rustup")
    and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires Blood and the pinned rustc-dev nightly",
)
class IteratorTraitArguments(unittest.TestCase):
    def test_item_as_trait_input_and_distinct_associated_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "sample.rs"
            port = root / "port"
            source.write_text(SOURCE)
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(
                [f["name"] for f in report["functions"] if f["todo"]], ["ambiguous"]
            )
            self.assertEqual(len(report["instances"]), 3)
            self.assertFalse(any(f["todo"] for f in report["instances"]))

            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE)
            subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", root / "oracle"],
                check=True,
            )
            width, first, last, middle, start, end, count = subprocess.check_output(
                [root / "oracle"], text=True
            ).split()
            cases = [
                ("generic", "Cursor", "Both_I__S__{}", "<i32, Cursor, i64, Counter>"),
                ("manual", "Manual", "Both_I__S__{}", "<i32, Manual, i64, Counter>"),
                ("specialized", "Cursor", "Both_I__S__{}__Cursor_Counter", ""),
                ("caller", "Cursor", "{}", ""),
            ]
            with (port / "port.blood").open("a") as out:
                out.write(WITNESSES)
                for label, cursor, template, suffix in cases:
                    value = "Cursor { start: -2, end: 1 }"
                    state = "x.inner"
                    if cursor == "Manual":
                        value = "Manual { state: " + value + " }"
                        state += ".state"
                    names = ("width", "take", "back") if label != "caller" else (
                        "length", "front", "rear"
                    )
                    size, front, rear = [template.format(name) + suffix for name in names]
                    out.write(f"""
test "{label} preserves item and receiver state" {{
    let x = Both<{cursor}, Counter> {{ inner: {value}, op: Counter {{ n: 4 }} }}
    assert {size}(x) == {width}u64
    assert {front}(mut x) == Option<i64>.Some({first})
    assert {rear}(mut x) == Option<i64>.Some({last})
    assert {front}(mut x) == Option<i64>.Some({middle})
    assert {rear}(mut x) == Option<i64>.None
    assert {front}(mut x) == Option<i64>.None
    assert {state}.start == {start}
    assert {state}.end == {end}
    assert x.op.n == {count}
}}
""")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "store"],
                cwd=port,
                env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
                capture_output=True,
                text=True,
            )
            log = result.stdout + result.stderr
            self.assertEqual(result.returncode, 0, log)
            self.assertIn("executed=4", log)
            self.assertIn("passed=4", log)
