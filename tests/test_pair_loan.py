"""Scoped edits of EitherOrBoth payloads, with Rust checking the final variant."""

from pathlib import Path
import subprocess
import tempfile
import unittest

from test_key_table import ITERTOOLS, itertools_oracle, native, translate
from test_typed import installed

ORACLE = """
use itertools::EitherOrBoth::{self, *};

fn first(x: &mut i32) -> i32 { *x += 3; *x - 1 }
fn second(y: &mut u8) -> i32 { *y += 4; 2 * i32::from(*y) }
fn both(x: &mut i32, y: &mut u8) -> i32 {
    *x -= i32::from(*y);
    *y += 5;
    *x + i32::from(*y)
}

#[derive(Copy, Clone)]
struct Slot<T> { value: T, accessed: u32 }
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
static SEQUENCE: AtomicU32 = AtomicU32::new(0);
impl<T> std::ops::Deref for Slot<T> {
    type Target = T;
    fn deref(&self) -> &T {
        let n = SEQUENCE.load(SeqCst);
        SEQUENCE.store(n * 10 + self.accessed, SeqCst);
        &self.value
    }
}
impl<T> std::ops::DerefMut for Slot<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.accessed += 1;
        &mut self.value
    }
}


fn main() {
    let inputs: [EitherOrBoth<i32, u8>; 3] = [Left(-32), Right(6), Both(2, 7)];
    for (index, input) in inputs.into_iter().enumerate() {
        for method in 0..8 {
            let mut item = input;
            let mut calls = 0;
            let result = match method {
                0 => first(item.insert_left(11)),
                1 => second(item.insert_right(14)),
                2 => first(item.left_or_insert(11)),
                3 => second(item.right_or_insert(14)),
                4 => first(item.left_or_insert_with(|| { calls += 1; 11 })),
                5 => second(item.right_or_insert_with(|| { calls += 1; 14 })),
                6 => { let (x, y) = item.insert_both(11, 14); both(x, y) }
                _ => match item.as_mut() {
                    Left(x) => first(x),
                    Right(y) => second(y),
                    Both(x, y) => both(x, y),
                }
            };
            let (variant, a, b) = match item {
                Left(x) => ("Left", x, 0),
                Right(y) => ("Right", 0, y),
                Both(x, y) => ("Both", x, y),
            };
            println!("{index} {method} {result} {calls} {variant} {a} {b}");
        }
        let mut wrapped = input.map_left(|value| Slot { value, accessed: 1 })
            .map_right(|value| Slot { value, accessed: 2 });
        SEQUENCE.store(0, SeqCst);
        let before = match wrapped.as_deref() {
            Left(x) => *x, Right(y) => i32::from(*y), Both(x, y) => *x + i32::from(*y),
        };
        let reads = SEQUENCE.swap(0, SeqCst);
        let result = match wrapped.as_deref_mut() {
            Left(x) => first(x),
            Right(y) => second(y),
            Both(x, y) => both(x, y),
        };
        let (x, y, a, b) = match wrapped {
            Left(x) => (x.value, 0, x.accessed, 0),
            Right(y) => (0, y.value, 0, y.accessed),
            Both(x, y) => (x.value, y.value, x.accessed, y.accessed),
        };
        println!("project {index} {before} {reads} {result} {x} {y} {a} {b}");
    }
}
"""

VISITORS = """
@derive(Copy)
struct TestSlot<T> { value: T, accessed: u32 }
fn accessFirst(mut v: TestSlot<i32>, f: (mut i32) -> i32) -> i32 {
    v.accessed += 1
    f(mut v.value)
}
fn accessSecond(mut v: TestSlot<u8>, f: (mut u8) -> i32) -> i32 {
    v.accessed += 1
    f(mut v.value)
}
fn editFirst(mut x: i32) -> i32 { x += 3; x - 1 }
fn editSecond(mut y: u8) -> i32 { y += 4; 2 * y.to_i32() }
fn editBoth(mut x: i32, mut y: u8) -> i32 {
    x -= y.to_i32()
    y += 5
    x + y.to_i32()
}
"""

INPUTS = ("Left { field0: -32 }", "Right { field0: 6 }", "Both { field0: 2, field1: 7 }")
METHODS = (
    ("insert_left", "11i32, editFirst"),
    ("insert_right", "14u8, editSecond"),
    ("left_or_insert", "11i32, editFirst"),
    ("right_or_insert", "14u8, editSecond"),
    ("left_or_insert_with", "{ () -> i32 => { CHECK 11i32 } }, editFirst"),
    ("right_or_insert_with", "{ () -> u8 => { CHECK 14u8 } }, editSecond"),
    ("insert_both", "11i32, 14u8, editBoth"),
    ("as_mut", "editFirst, editSecond, editBoth"),
)


def projections(line, names):
    _, index, before, reads, result, x, y, a, b = line.split()
    inputs = (
        "Left { field0: TestSlot<i32> { value: -32, accessed: 1 } }",
        "Right { field0: TestSlot<u8> { value: 6, accessed: 2 } }",
        "Both { field0: TestSlot<i32> { value: 2, accessed: 1 }, field1: TestSlot<u8> { value: 7, accessed: 2 } }",
    )
    final = (
        f".Left {{ field0: l }} => l.value == {x} && l.accessed == {a}",
        f".Right {{ field0: r }} => r.value == {y} && r.accessed == {b}",
        f".Both {{ field0: l, field1: r }} => l.value == {x} && r.value == {y} && l.accessed == {a} && r.accessed == {b}",
    )
    return f"""
test "project slots {index}" {{
    let item = EitherOrBoth<TestSlot<i32>, TestSlot<u8>>.{inputs[int(index)]}
    let seq = std.sync.Atomic.new<u64>(0u64)
    let snapshot = {names['as_deref']}<TestSlot<i32>, TestSlot<u8>, i32, u8>(item,
        {{ (v: TestSlot<i32>) -> i32 => {{ seq.store(seq.load(.Acquire) * 10 + v.accessed.to_u64(), .Release); v.value }} }},
        {{ (v: TestSlot<u8>) -> u8 => {{ seq.store(seq.load(.Acquire) * 10 + v.accessed.to_u64(), .Release); v.value }} }})
    let initial = match snapshot {{
        .Left {{ field0: x }} => x,
        .Right {{ field0: y }} => y.to_i32(),
        .Both {{ field0: x, field1: y }} => x + y.to_i32()
    }}
    assert seq.load(.Acquire) == {reads} && initial == {before}
    let answer = {names['as_deref_mut']}<TestSlot<i32>, TestSlot<u8>, i32, u8, i32>(mut item,
        accessFirst, accessSecond, editFirst, editSecond, editBoth)
    assert answer == {result}
    assert match item {{ {final[int(index)]}, _ => false }}
}}
"""


def comparison(line, names):
    if line.startswith("project "):
        return projections(line, names)
    index, method, result, calls, variant, a, b = line.split()
    name, args = METHODS[int(method)]
    args = args.replace("CHECK", "assert false;" if calls == "0" else "")
    match = {
        "Left": f".Left {{ field0: x }} => x == {a}",
        "Right": f".Right {{ field0: y }} => y == {b}",
        "Both": f".Both {{ field0: x, field1: y }} => x == {a} && y == {b}",
    }[variant]
    return f"""
test "pair {name} case {index}" {{
    let item = EitherOrBoth<i32, u8>.{INPUTS[int(index)]}
    let answer = {names[name]}<i32, u8, i32>(mut item, {args})
    assert answer == {result}
    assert match item {{ {match}, _ => false }}
}}
"""


@unittest.skipUnless(installed() and (ITERTOOLS / "Cargo.toml").is_file(), "requires pinned itertools")
class PairLoanTest(unittest.TestCase):
    def test_scoped_edits(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            out = root / "port"
            report = translate(ITERTOOLS / "Cargo.toml", out)
            names = {}
            prefix = "either_or_both::EitherOrBoth::<A, B>::"
            for f in report["functions"]:
                if f["rust"].startswith(prefix) and f["todo"] is None:
                    names[f["rust"][len(prefix):]] = f["name"]
            for method in [name for name, _ in METHODS] + ["as_deref", "as_deref_mut"]:
                self.assertIn(method, names)

            lines = itertools_oracle(root, ORACLE)
            self.assertEqual(len(lines), (len(METHODS) + 1) * len(INPUTS))
            native(self, out, VISITORS + "".join(comparison(line, names) for line in lines), len(lines))

    def test_volatile_transfer_and_extra_effects(self):
        source = (ITERTOOLS / "src/either_or_both.rs").read_text()
        # Isolate the same methods, change one raw load and add a visible effect
        # before forwarding the two mutable references.
        part = (
            "use EitherOrBoth::*; use std::ops::{Deref, DerefMut};\n"
            + source[source.index("#[derive("):source.index("    /// If `Left`, or")]
            + source[source.index("    pub fn as_mut"):source.index("    /// Convert `EitherOrBoth<A, B>` to")]
            + source[source.index("    pub fn left_or_insert("):source.index("impl<T> EitherOrBoth")]
        )
        part = part.replace("B: DerefMut,\n    {", 'B: DerefMut,\n    { println!("check");')
        part = part.replace("std::ptr::read(", "std::ptr::read_volatile(", 1)
        part = part.replace("*self = Both(left, right);", 'println!("changed"); *self = Both(left, right);')
        part += """
pub fn escape(item: &mut EitherOrBoth<i32, u8>) -> &mut u8 {
    item.insert_right(1)
}
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = root / "lib.rs"
            path.write_text(part)
            report = translate(path, root / "port")
            todo = {f["rust"].split("::")[-1]: f["todo"] for f in report["functions"]}
            for name in ("as_mut", "as_deref", "insert_right", "right_or_insert_with", "right_or_insert"):
                self.assertIsNone(todo[name], name)
            for name in ("insert_left", "left_or_insert_with", "left_or_insert", "insert_both", "as_deref_mut", "escape"):
                self.assertTrue(todo[name], name)
            subprocess.run(["blood", "check", "--all-errors"], cwd=root / "port", check=True)
