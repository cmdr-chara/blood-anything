"""Scoped edits of EitherOrBoth payloads, with Rust checking the final variant."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_key_table import ITERTOOLS, native, translate
from test_typed import TOOLCHAIN, installed

ORACLE = """
use itertools::EitherOrBoth::{self, *};

fn first(x: &mut i32) -> i32 { *x += 3; *x - 1 }
fn second(y: &mut u8) -> i32 { *y += 4; 2 * i32::from(*y) }
fn both(x: &mut i32, y: &mut u8) -> i32 {
    *x -= i32::from(*y);
    *y += 5;
    *x + i32::from(*y)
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
    }
}
"""

VISITORS = """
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


def comparison(line, names):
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
            for method, _ in METHODS:
                self.assertIn(method, names)

            (root / "Cargo.toml").write_text(
                '[package]\nname="pair_oracle"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nitertools={{path={json.dumps(str(ITERTOOLS.resolve()))}}}\n'
            )
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(ORACLE)
            lines = subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet", "--offline"], cwd=root, text=True
            ).splitlines()
            self.assertEqual(len(lines), len(METHODS) * len(INPUTS))
            native(self, out, VISITORS + "".join(comparison(line, names) for line in lines), len(lines))

    def test_volatile_transfer_and_extra_effects(self):
        source = (ITERTOOLS / "src/either_or_both.rs").read_text()
        # Isolate the same methods, change one raw load and add a visible effect
        # before forwarding the two mutable references.
        part = (
            "use EitherOrBoth::*;\n"
            + source[source.index("#[derive("):source.index("    /// If `Left`, or")]
            + source[source.index("    pub fn as_mut"):source.index("    /// Converts from `&EitherOrBoth<A, B>` to `EitherOrBoth<&_, &_>`")]
            + source[source.index("    pub fn left_or_insert("):source.index("impl<T> EitherOrBoth")]
        )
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
            for name in ("as_mut", "insert_right", "right_or_insert_with", "right_or_insert"):
                self.assertIsNone(todo[name], name)
            for name in ("insert_left", "left_or_insert_with", "left_or_insert", "insert_both", "escape"):
                self.assertTrue(todo[name], name)
            subprocess.run(["blood", "check", "--all-errors"], cwd=root / "port", check=True)
