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
use std::collections::BTreeMap;

#[derive(Debug)]
pub struct Pair {
    pub text: String,
    pub ch: char,
    pub num: u32,
}

pub fn debug_values(s: &str, c: char, x: u32) -> String {
    format!("{:?}|{:?}|{:?}", s, c, x)
}

pub fn debug_record(s: &str, c: char, x: u32) -> String {
    format!("{:?}", Pair { text: s.to_string(), ch: c, num: x })
}

pub fn debug_option(s: Option<&str>, c: Option<char>) -> String {
    format!("{:?}|{:?}", s, c)
}

pub fn debug_result(value: Result<&str, u32>, other: Result<char, u32>) -> String {
    format!("{:?}|{:?}", value, other)
}

pub fn debug_result_nested(value: Result<(Option<&str>, ()), u32>) -> String {
    format!("{:?}", value)
}

pub fn debug_result_effect(x: u32) -> (usize, String) {
    let mut calls = 0usize;
    let text = format!("{:?}", { calls += 1; if x == 0 { Ok((Some("x"), ())) } else { Err(x) } });
    (calls, text)
}

pub fn debug_literals() -> String {
    format!("{:?}|{:?}|{:?}", "a\n'", 'é', 7)
}

pub fn debug_effect(s: &str, c: char) -> (usize, String) {
    let mut calls = 0usize;
    let text = format!("{:?}|{:?}", { calls += 1; s }, { calls += 1; c });
    (calls, text)
}

pub fn debug_sequences(words: Vec<String>, bytes: &[u8], pair: (Vec<u8>, [u8; 2])) -> String {
    format!("{:?}|{:?}|{:?}", words, bytes, pair)
}

pub fn debug_sequence_effect(words: Vec<String>) -> (usize, String) {
    let mut calls = 0usize;
    let text = format!("{:?}", { calls += 1; words });
    (calls, text)
}

pub fn debug_sequence_reuse(words: Vec<String>) -> (usize, String) {
    let text = format!("{:?}", words);
    (words.len(), text)
}

#[derive(Debug)]
pub struct SeqRecord {
    items: Vec<String>,
    bytes: [u8; 2],
}
pub fn debug_seq_record(s: String) -> String {
    format!("{:?}", SeqRecord { items: vec!["x".to_string(), s], bytes: [4, 250] })
}

#[derive(Debug)]
pub struct CloneEffect(pub u8);
impl Clone for CloneEffect {
    fn clone(&self) -> CloneEffect {
        CloneEffect(self.0 + 1)
    }
}
pub fn debug_without_clone(values: Vec<CloneEffect>) -> String {
    format!("{values:?}")
}

pub fn debug_bad_interior(values: Vec<std::cell::Cell<u8>>) -> String {
    format!("{values:?}")
}

pub struct MapPair(pub u32, pub u32);
impl core::fmt::Debug for MapPair {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut map = f.debug_map();
        map.entry(&1u32, &self.0);
        map.entry(&2u32, &self.1);
        map.finish()
    }
}
pub fn debug_map_values(a: u32, b: u32) -> String {
    format!("{:?}", MapPair(a, b))
}

pub struct EmptyMap;
impl core::fmt::Debug for EmptyMap {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut map = f.debug_map();
        map.finish()
    }
}
pub fn debug_map_empty() -> String {
    format!("{:?}", EmptyMap)
}

pub struct ReassignedMap;
impl core::fmt::Debug for ReassignedMap {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut map = f.debug_map();
        map = f.debug_map();
        map.entry(&1u32, &2u32);
        map.finish()
    }
}
pub fn debug_map_reassigned() -> String {
    format!("{:?}", ReassignedMap)
}

pub struct ForwardMap(pub BTreeMap<String, u32>);
impl core::fmt::Debug for ForwardMap {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(&self.0, f)
    }
}

pub struct MethodMap(pub BTreeMap<String, u32>);
impl core::fmt::Debug for MethodMap {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.0.fmt(f)
    }
}

fn ordered_input() -> BTreeMap<String, u32> {
    let mut values = BTreeMap::new();
    values.insert("z".to_string(), 3);
    values.insert("a\n".to_string(), 2);
    values.insert("z".to_string(), 4);
    values
}

pub fn debug_tree_map() -> String {
    format!("{:?}", ordered_input())
}

pub fn debug_tree_forward() -> String {
    format!("{:?}", ForwardMap(ordered_input()))
}

pub fn debug_tree_method() -> String {
    format!("{:?}", MethodMap(ordered_input()))
}

#[derive(Debug)]
pub enum Branch {
    Leaf(u32),
    Split { left: Box<Branch>, right: Box<Branch> },
}

pub fn debug_branch(node: &Branch) -> String {
    format!("{:?}", node)
}

pub struct Manual(pub u32);
impl core::fmt::Debug for Manual {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match f.write_str("Manual(") {
            core::result::Result::Ok(val) => val,
            core::result::Result::Err(err) => return core::result::Result::Err(err),
        };
        match write!(f, "{}", self.0) {
            core::result::Result::Ok(val) => val,
            core::result::Result::Err(err) => return core::result::Result::Err(err),
        };
        f.write_str(")")
    }
}
pub fn debug_manual_propagation(x: u32) -> String {
    format!("{:?}", Manual(x))
}

pub fn debug_bad_tree_cell() -> String {
    let mut values = BTreeMap::new();
    values.insert("x".to_string(), std::cell::Cell::new(1u8));
    format!("{values:?}")
}

pub fn debug_bad_tree_clone() -> String {
    let mut values = BTreeMap::new();
    values.insert("x".to_string(), CloneEffect(1));
    format!("{values:?}")
}

pub fn debug_float(x: f64) -> String {
    format!("{x:?}")
}
'''

RUNNER = r'''
extern crate sample;
fn main() {
    let s = "a'\"\\\n\t\r\u{0}\u{7}é\u{301}\u{200d}\u{200b}🦀";
    let c = '\0';
    println!("{}", sample::debug_values(s, c, 42));
    println!("{}", sample::debug_record(s, c, 42));
    println!("{}", sample::debug_option(Some(s), Some(c)));
    println!("{}", sample::debug_option(None, None));
    println!("{}", sample::debug_literals());
    println!("{}", sample::debug_result(Ok(s), Err(9)));
    println!("{}", sample::debug_result(Err(7), Ok('x')));
    println!("{}", sample::debug_result_nested(Ok((Some(s), ()))));
    println!("{}", sample::debug_result_nested(Err(11)));
    let result_effect = sample::debug_result_effect(1);
    println!("{}|{}", result_effect.0, result_effect.1);
    let effect = sample::debug_effect(s, c);
    println!("{}|{}", effect.0, effect.1);
    println!("{}", sample::debug_sequences(vec![s.to_string(), "é".to_string()], &[0, 10, 97], (vec![1, 255], [2, 3])));
    let sequence_effect = sample::debug_sequence_effect(vec!["x".to_string(), s.to_string()]);
    println!("{}|{}", sequence_effect.0, sequence_effect.1);
    let sequence_reuse = sample::debug_sequence_reuse(vec!["one".to_string(), s.to_string()]);
    println!("{}|{}", sequence_reuse.0, sequence_reuse.1);
    println!("{}", sample::debug_seq_record(s.to_string()));
    println!("{}", sample::debug_map_values(5, 7));
    println!("{}", sample::debug_map_empty());
    println!("{}", sample::debug_tree_map());
    println!("{}", sample::debug_tree_forward());
    println!("{}", sample::debug_tree_method());
    println!("{}", sample::debug_manual_propagation(42));
    println!("{}", sample::debug_without_clone(vec![sample::CloneEffect(2), sample::CloneEffect(255)]));
    use sample::Branch::*;
    let tree = Split { left: Box::new(Leaf(0)), right: Box::new(Leaf(u32::MAX)) };
    println!("{}", sample::debug_branch(&tree));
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
    return shutil.which("rustc") and shutil.which("blood")


@unittest.skipUnless(installed(), "requires rustc and Blood")
class FormatDebugText(unittest.TestCase):
    def test_numeric_parse_errors_keep_the_original_kind(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            source = root / "lib.rs"
            source.write_text(r'''
#[derive(Debug)]
pub enum Failure {
    Int(std::num::ParseIntError),
    Float(std::num::ParseFloatError),
}
#[derive(Debug)]
pub enum Wrapped {
    Error(Failure),
}
pub fn explain(error: &Failure) -> String {
    match error {
        Failure::Int(e) => format!("{e}: {e:?}"),
        Failure::Float(e) => format!("{e}: {e:?}"),
    }
}
pub fn caller(error: &Failure) -> String { explain(error) }
pub fn outer(error: &Failure) -> String { caller(error) }
''')
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertFalse([f["name"] for f in report["functions"] if f["todo"]])
            runner = root / "main.rs"
            runner.write_text(source.read_text() + r'''
fn main() {
    for error in [
        Failure::Int("".parse::<u8>().unwrap_err()),
        Failure::Int("z".parse::<u8>().unwrap_err()),
        Failure::Int("256".parse::<u8>().unwrap_err()),
        Failure::Int("-129".parse::<i8>().unwrap_err()),
        Failure::Int("0".parse::<std::num::NonZeroU8>().unwrap_err()),
        Failure::Float("".parse::<f64>().unwrap_err()),
        Failure::Float("z".parse::<f32>().unwrap_err()),
    ] {
        let text = outer(&error);
        let debug = format!("{error:?}");
        println!("{text}|{debug}|{:?}", Wrapped::Error(error));
    }
}
''')
            subprocess.run(["rustc", runner, "-o", root / "runner"], check=True)
            expected = subprocess.check_output([root / "runner"], text=True).splitlines()
            cases = [("Int", kind) for kind in ("Empty", "InvalidDigit", "PosOverflow", "NegOverflow", "Zero")]
            cases.extend([("Float", "Empty"), ("Float", "Invalid")])
            tests = ["namespace baport"]
            for (variant, kind), line in zip(cases, expected, strict=True):
                message, debug, wrapped = map(blood_string, line.split("|"))
                error = f"Ext_std__num__Parse{variant}Error {{ kind: .{kind} }}"
                tests.append(f'test "{variant} {kind}" {{')
                tests.append(f"    let e = Failure.{variant} {{ field0: {error} }}")
                for function in ("explain", "caller", "outer"):
                    tests.append(f"    assert {function}(e) == {message}")
                tests.append(f"    assert Failure_fmt_debug(e) == {debug}")
                tests.append("    let w = Wrapped.Error { field0: e }")
                tests.append(f"    assert Wrapped_fmt_debug(w) == {wrapped}")
                tests.append(f"    assert Wrapped_fmt_debug(w) == {wrapped}")
                tests.append("}")
            (port / "failure_test.blood").write_text("\n".join(tests) + "\n")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(["blood", "check", "--db", root / "check.db"], cwd=port, env=env, check=True)
            output = subprocess.check_output(
                ["blood", "test", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, text=True,
            )
            self.assertIn("listed=0 picked=7 executed=7 passed=7 failed=0 skipped=0 refused=0", output)

    def test_borrowed_tuple_fields_with_struct_debug_bounds(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            source = root / "lib.rs"
            source.write_text(r'''
use std::fmt::{self, Debug};
#[derive(Debug)]
pub struct Record<T> { pub id: u32, pub inner: Option<T> }
pub enum Status<T> { One(usize, Record<T>), Two(Record<T>, Record<T>) }
impl<T> Debug for Status<T> where Record<T>: Debug {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::One(k, p) => f.debug_tuple("One").field(k).field(p).finish(),
            Self::Two(p, q) => f.debug_tuple("Two").field(p).field(q).finish(),
        }
    }
}
pub fn show<T: Debug>(value: &Status<T>) -> String { format!("{value:?}") }
pub fn direct(value: &Status<u32>) -> String { show(value) }
pub fn indirect(value: &Status<u32>) -> String { direct(value) }

pub enum Reused<T> { Both(Record<T>) }
impl<T> Debug for Reused<T> where Record<T>: Debug {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Both(p) => f.debug_tuple("Both").field(p).field(p).finish(),
        }
    }
}
pub struct Manual<T>(pub T);
#[automatically_derived]
impl<T> Debug for Manual<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str("custom") }
}
pub enum Hidden<T> { Item(Manual<T>) }
impl<T> Debug for Hidden<T> where Manual<T>: Debug {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Item(p) => f.debug_tuple("Item").field(p).finish(),
        }
    }
}
''')
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            blocked = {f["name"] for f in report["functions"] if f["todo"]}
            self.assertEqual(blocked, {"Reused_T__fmt_debug", "Hidden_T__fmt_debug"})
            runner = root / "main.rs"
            runner.write_text(source.read_text() + r'''
fn main() {
    for n in [0, 1, 127, u32::MAX] {
        let a = || Record { id: n, inner: Some(u32::MAX - n) };
        let b = Record { id: 7, inner: None };
        for value in [Status::One(n as usize, a()), Status::Two(b, a())] {
            println!("{}", indirect(&value));
        }
    }
}
''')
            subprocess.run(["rustc", runner, "-o", root / "runner"], check=True)
            expected = subprocess.check_output([root / "runner"], text=True).splitlines()
            self.assertEqual(len(expected), 8)
            tests = ["namespace baport"]
            for i, n in enumerate([0, 1, 127, 2**32 - 1]):
                a = f"Record<u32> {{ id: {n}u32, inner: .Some({2**32 - 1 - n}u32) }}"
                b = "Record<u32> { id: 7u32, inner: .None }"
                for j, (variant, first) in enumerate([("One", f"{n}u64"), ("Two", b)]):
                    text = blood_string(expected[2 * i + j])
                    tests.append(f'test "debug {variant} {i}" {{')
                    tests.append(f"    let v = Status<u32>.{variant} {{ field0: {first}, field1: {a} }}")
                    for name in ("Status_T__fmt_debug<u32>", "Status_T__fmt_debug__u32",
                                 "show<u32>", "show__u32", "direct", "indirect"):
                        tests.append(f"    assert {name}(v) == {text}")
                    tests.append("}")
            (port / "behavior.blood").write_text("\n".join(tests) + "\n")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(["blood", "check", "--db", root / "check.db"], cwd=port, env=env, check=True)
            output = subprocess.check_output(
                ["blood", "test", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, text=True,
            )
            self.assertIn("listed=0 picked=8 executed=8 passed=8 failed=0 skipped=0 refused=0", output)

    def test_local_debug_struct_across_match_arms(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            port = root / "port"
            source.write_text(r'''
use core::fmt::{self, Debug};
pub struct Sample<T> {
    pub pair: Option<T>,
    pub partial: bool,
}
impl<T: Debug> Debug for Sample<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut b = f.debug_struct("Sample");
        match &self.pair {
            Some(x) => {
                b.field("value", x);
            }
            None => {}
        }
        if self.partial {
            b.finish_non_exhaustive()
        } else {
            b.finish()
        }
    }
}
pub fn show<T: Debug>(x: &Sample<T>) -> String {
    format!("{x:?}")
}
pub fn forward<T: Debug>(x: &Sample<T>) -> String {
    show(x)
}
pub fn concrete(x: &Sample<i32>) -> String {
    forward(x)
}
pub fn outer(x: &Sample<i32>) -> String {
    concrete(x)
}
pub fn cell_case(x: &Sample<core::cell::Cell<u32>>) -> String {
    forward(x)
}
pub struct Alias;
impl Debug for Alias {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut b = f.debug_struct("Alias");
        let a = &mut b;
        a.field("x", &42);
        b.finish()
    }
}
pub struct Reb;
impl Debug for Reb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut b = f.debug_struct("Reb");
        b.field("x", &42);
        b = f.debug_struct("Alt");
        b.finish()
    }
}
pub struct Count(pub u32);
impl Debug for Count {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut n = self.0;
        let mut b = f.debug_struct("Count");
        b.field("first", &{
            if n == 0 {
                return Ok(());
            }
            n += 3;
            n
        })
        .field("second", &{
            n *= 5;
            n
        });
        b.field("last", &n);
        b.finish()
    }
}
#[derive(Debug)]
pub struct HasDrop(pub u32);
impl Drop for HasDrop {
    fn drop(&mut self) {
        self.0 += 1;
    }
}
pub fn drop_case(x: &Sample<HasDrop>) -> String {
    forward(x)
}
#[derive(Copy, Debug)]
pub struct Manual(pub u32);
impl Clone for Manual {
    fn clone(&self) -> Self {
        Manual(self.0 + 1)
    }
}
pub fn clone_case(x: &Sample<Manual>) -> String {
    forward(x)
}
pub fn floats(x: &Sample<f64>) -> String {
    forward(x)
}
''')
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            blocked = {item["name"] for item in report["functions"] if item["todo"]}
            for name in ("cell_case", "Alias_fmt_debug", "Reb_fmt_debug", "drop_case"):
                self.assertIn(name, blocked)

            runner = root / "main.rs"
            runner.write_text(source.read_text() + r'''
fn main() {
    for partial in [false, true] {
        for pair in [None, Some(-7i32)] {
            println!("{}", outer(&Sample { pair, partial }));
        }
    }
    println!("{}", floats(&Sample { pair: Some(-0.0), partial: true }));
    println!("{:?}", Count(4));
    println!("{:?}", Count(0));
    println!("{}", clone_case(&Sample { pair: Some(Manual(17)), partial: false }));
}
''')
            subprocess.run(["rustc", "--edition=2024", runner, "-o", root / "oracle"], check=True)
            expected = iter(map(blood_string, subprocess.check_output(
                [root / "oracle"], text=True
            ).splitlines()))
            cases = ["namespace baport"]
            for partial in ("false", "true"):
                for pair in ("None", "Some(-7i32)"):
                    text = next(expected)
                    cases.append(f'test "local struct {partial} {pair}" {{')
                    cases.append(f"    let x = Sample<i32> {{ pair: Option<i32>.{pair}, partial: {partial} }}")
                    for fn in ("Sample_T__fmt_debug", "show", "forward"):
                        cases.append(f"    assert {fn}<i32>(x) == {text}")
                        cases.append(f"    assert {fn}__i32(x) == {text}")
                    cases.append(f"    assert concrete(x) == {text}")
                    cases.append(f"    assert outer(x) == {text}")
                    cases.append("}")
            floating, counter, early, manual = expected
            cases.append(f'''test "debug float and ordered field expressions" {{
    let x = Sample<f64> {{ pair: Option<f64>.Some(-0.0f64), partial: true }}
    assert Sample_T__fmt_debug<f64>(x) == {floating}
    assert Sample_T__fmt_debug__f64(x) == {floating}
    assert floats(x) == {floating}
    assert Count_fmt_debug(Count {{ field0: 4u32 }}) == {counter}
    assert Count_fmt_debug(Count {{ field0: 0u32 }}) == {early}
    let y = Sample<Manual> {{ pair: Option<Manual>.Some(Manual {{ field0: 17u32 }}), partial: false }}
    assert Sample_T__fmt_debug__Manual(y) == {manual}
    assert clone_case(y) == {manual}
}}''')
            (port / "builder_test.blood").write_text("\n".join(cases) + "\n")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(["blood", "check", "--db", root / "check.db"], cwd=port, check=True, env=env)
            output = subprocess.check_output(
                ["blood", "test", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, text=True,
            )
            self.assertIn("listed=0 picked=5 executed=5 passed=5 failed=0 skipped=0 refused=0", output)

    def test_integer_range_debug_uses_current_bounds_once(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            source = root / "lib.rs"
            source.write_text(r'''
use std::ops::Range;

#[derive(Debug)]
pub struct Cursor<T> { pub tag: T, pub left: Range<usize> }
pub fn render<T: core::fmt::Debug>(tag: T, left: Range<usize>) -> String {
    format!("{:?}", Cursor { tag, left })
}
pub fn caller(tag: u8) -> String { render(tag, 3..8) }
pub struct Label(pub Range<i32>);
impl core::fmt::Debug for Label {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.0.fmt(f)
    }
}
pub fn repeated() -> (usize, String) {
    let mut calls = 0usize;
    let text = format!("{0:?}|{0:?}", { calls += 1; calls as i32 }..{ calls *= 3; calls as i32 });
    (calls, text)
}
pub fn reversed() -> String { format!("{:?}", 9..3) }
pub fn nested(r: Option<Range<i16>>) -> String { format!("{r:?}") }
pub fn limits(r: &Range<u64>, s: Range<i64>) -> String { format!("{r:?}|{s:?}") }
pub fn indexed(values: &[usize]) -> String { format!("{:?}", values[0]..values[1]) }
pub fn tuple_pair(r: (usize, usize)) -> String { format!("{r:?}") }
pub fn wide(r: Range<u128>) -> String { format!("{r:?}") }
pub fn alternate(r: Range<u32>) -> String { format!("{r:#?}") }
mod other {
    pub struct Range { pub start: usize, pub end: usize }
    impl core::fmt::Debug for Range {
        fn fmt(&self, _: &mut core::fmt::Formatter<'_>) -> core::fmt::Result { panic!("manual") }
    }
}
pub fn custom(r: other::Range) -> String { format!("{r:?}") }
''')
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            blocked = {f["name"] for f in report["functions"] if f["todo"]}
            self.assertTrue({"wide", "alternate", "custom"} <= blocked)
            runner = root / "main.rs"
            runner.write_text(source.read_text() + r'''
fn main() {
    println!("{}", caller(7));
    println!("{:?}", Label(-2..0));
    println!("{}", render(Label(-2..0), 3..8));
    let (calls, text) = repeated();
    println!("{calls}");
    println!("{text}");
    println!("{}", reversed());
    println!("{}", nested(Some(i16::MIN..i16::MAX)));
    println!("{}", limits(&(0..u64::MAX), i64::MIN..i64::MAX));
    println!("{}", tuple_pair((3, 8)));
    assert!(std::panic::catch_unwind(|| indexed(&[3])).is_err());
}
''')
            subprocess.run(["rustc", runner, "-o", root / "runner"], check=True)
            oracle = subprocess.run([root / "runner"], check=True, capture_output=True, text=True)
            cursor, label, tagged, calls, repeated, reversed_range, nested, limits, pair = oracle.stdout.splitlines()
            (port / "behavior.blood").write_text(f'''namespace baport
impl BaTrait_std_fmt_Debug for Label {{
    fn debug_text(value: Self) -> str {{ Label_fmt_debug(value) }}
}}
test "integer range debug preserves type and evaluation order" {{
    assert repeated() == ({calls}u64, "{repeated}")
    assert reversed() == "{reversed_range}"
    let bounds: Option<(i16, i16)> = .Some((-32767i16 - 1i16, 32767i16))
    assert nested(move bounds) == "{nested}"
    let signed = (-9223372036854775807i64 - 1i64, 9223372036854775807i64)
    assert limits((0, 18446744073709551615u64), move signed) == "{limits}"
    assert tuple_pair((3, 8)) == "{pair}"
}}
test "integer range field in generic and specialized debug" {{
    let entry = Cursor<u8> {{ tag: 7, left: (3, 8) }}
    assert Cursor_T__fmt_debug<u8>(entry) == "{cursor}"
    assert Cursor_T__fmt_debug__u8(entry) == "{cursor}"
    assert render<u8>(move 7u8, move (3, 8)) == "{cursor}"
    assert render__u8(7, move (3, 8)) == "{cursor}"
    assert caller(7) == "{cursor}"
    let label = Label {{ field0: (-2, 0) }}
    assert Label_fmt_debug(label) == "{label}"
    assert render<Label>(move label, move (3, 8)) == "{tagged}"
}}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            (port / "panic.blood").write_text('''namespace baport
test "missing upper bound traps" {
    assert indexed([3u64]) == "3..3"
}
''')
            checked = subprocess.check_output(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check"],
                cwd=port, env=env,
            )
            self.assertEqual(json.loads(checked)["diagnostics"], [])
            output = subprocess.check_output(
                ["blood", "test", "behavior.blood", "--engine", "native", "--json", "--db", root / "native"],
                cwd=port, env=env,
            )
            trap = subprocess.run(
                ["blood", "test", "panic.blood", "--engine", "native", "--json", "--db", root / "trap"],
                cwd=port, env=env, capture_output=True,
            )
            self.assertNotEqual(trap.returncode, 0)
            negative = json.loads(trap.stdout)
            self.assertIn("blood trap: bounds_check", negative["choices"][0]["observation"]["detail"])
            for result, passed, failed in [(json.loads(output), 2, 0), (negative, 0, 1)]:
                self.assertEqual(result["passed"], passed)
                self.assertEqual(result["failed"], failed)
                for key in ("picked", "executed"):
                    self.assertEqual(result[key], passed + failed, key)
                for key in ("listed", "cached", "skipped", "refused", "omitted"):
                    self.assertEqual(result[key], 0, key)

    def test_debug_witness_for_parameters_and_nested_fields(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            source = root / "lib.rs"
            source.write_text(r'''
#[derive(Debug)]
pub struct Record<T> { pub item: T, pub previous: Option<T> }
#[derive(Debug)]
pub struct Parts<T, U>(pub T, pub U);
#[derive(Debug)]
pub struct Wrapper<T>(pub Parts<T, Vec<i32>>, pub Parts<T, Vec<bool>>);
#[derive(Debug)]
pub struct Bad<T>(pub Parts<T, Vec<std::cell::Cell<i32>>>);
#[derive(Debug)]
pub struct History<T>(pub std::collections::LinkedList<T>);
pub fn history<T: core::fmt::Debug>(h: &History<T>) -> String { format!("{h:?}") }
pub fn recent(h: &History<i32>) -> String { history(h) }
pub fn recent_outer(h: &History<i32>) -> String { recent(h) }
pub struct Manual<T>(pub T);
impl<T> core::fmt::Debug for Manual<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result { f.write_str("manual") }
}
pub fn read<T: core::fmt::Debug>(w: &Wrapper<T>) -> String { format!("{w:?}") }
pub fn direct(w: &Wrapper<u32>) -> String { read(w) }
pub fn relay(w: &Wrapper<u32>) -> String { direct(w) }
pub fn show<T: core::fmt::Debug>(x: &T) -> String { format!("{:?}", x) }
pub fn forward<T: core::fmt::Debug>(x: &T) -> String { show(x) }
pub fn number(x: i32) -> String { forward(&x) }
pub fn boolean(x: bool) -> String { forward(&x) }
pub fn record(x: i32) -> String { format!("{:?}", Record {item: x, previous: Some(7)}) }
pub fn float(x: f32) -> String { forward(&x) }
pub fn double(x: f64) -> String { forward(&x) }
''')
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            self.assertRegex(
                (port / "port.blood").read_text(),
                r"// TODO <Bad<T> as std::fmt::Debug>::fmt .*unsupported Debug witness",
            )
            runner = root / "main.rs"
            runner.write_text(source.read_text() + r'''
fn main() {
    println!("{}", number(i32::MIN));
    println!("{}", boolean(false));
    println!("{}", record(-23));
    println!("{}", show(&u64::MAX));
    println!("{}", float(2.0));
    println!("{}", double(1e16));
    let w = Wrapper(Parts(17u32, vec![i32::MIN, 0, i32::MAX]), Parts(42, vec![false, true]));
    println!("{}", relay(&w));
    let h = History(std::collections::LinkedList::from([i32::MIN, 1, i32::MAX]));
    println!("{}", recent_outer(&h));
    println!("{}", history(&History(std::collections::LinkedList::from([Manual(4)]))));
}
''')
            subprocess.run(["rustc", runner, "-o", root / "runner"], check=True)
            integer, boolean, record, unsigned, floating, exponent, wrapper, history, manual = map(
                blood_string, subprocess.check_output([root / "runner"], text=True).splitlines()
            )
            (port / "behavior.blood").write_text(f'''namespace baport
impl BaTrait_std_fmt_Debug for Manual<i32> {{
    fn debug_text(value: Self) -> str {{ Manual_T__fmt_debug<i32>(value) }}
}}
test "generic debug and concrete dispatch" {{
    let low = -2147483647i32 - 1i32
    assert show<i32>(low) == {integer}
    assert forward<i32>(low) == {integer}
    assert show__i32(low) == {integer}
    assert forward__i32(low) == {integer}
    assert number(low) == {integer}
    assert show<u64>(18446744073709551615u64) == {unsigned}
    assert show<bool>(false) == {boolean}
    assert show__bool(false) == {boolean}
    assert boolean(false) == {boolean}
    assert show<f32>(2.0f32) == {floating}
    assert forward<f32>(2.0f32) == {floating}
    assert show__f32(2.0f32) == {floating}
    assert forward__f32(2.0f32) == {floating}
    assert float(2.0f32) == {floating}
    assert show<f64>(1e16f64) == {exponent}
    assert forward<f64>(1e16f64) == {exponent}
    assert show__f64(1e16f64) == {exponent}
    assert forward__f64(1e16f64) == {exponent}
    assert double(1e16f64) == {exponent}
    let entry = Record<i32> {{ item: -23i32, previous: Option<i32>.Some(7i32) }}
    assert Record_T__fmt_debug<i32>(entry) == {record}
    assert Record_T__fmt_debug__i32(entry) == {record}
    assert record(-23i32) == {record}
    let w = Wrapper<u32> {{
        field0: Parts<u32, Vec<i32>> {{ field0: 17, field1: [low, 0, 2147483647] }},
        field1: Parts<u32, Vec<bool>> {{ field0: 42, field1: [false, true] }}
    }}
    assert Wrapper_T__fmt_debug<u32>(w) == {wrapper}
    assert Wrapper_T__fmt_debug__u32(w) == {wrapper}
    assert read<u32>(w) == {wrapper}
    assert read__u32(w) == {wrapper}
    assert direct(w) == {wrapper}
    assert relay(w) == {wrapper}
    assert show<Vec<i32>>([]) == "[]"
    let h = History<i32> {{ field0: [low, 1, 2147483647] }}
    assert History_T__fmt_debug<i32>(h) == {history}
    assert History_T__fmt_debug__i32(h) == {history}
    assert history<i32>(h) == {history}
    assert history__i32(h) == {history}
    assert recent(h) == {history}
    assert recent_outer(h) == {history}
    let m = History<Manual<i32>> {{ field0: [Manual<i32> {{ field0: 4 }}] }}
    assert history<Manual<i32>>(m) == {manual}
    assert history<Manual<i32>>(m) == {manual}
    assert m.field0[0].field0 == 4
}}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            checked = subprocess.check_output(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port, env=env,
            )
            self.assertEqual(json.loads(checked)["diagnostics"], [])
            output = subprocess.check_output(
                ["blood", "test", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, text=True,
            )
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)

    def test_debug_wrapper_with_a_cycle_uses_the_selected_impl(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            source = root / "lib.rs"
            source.write_text(r'''
use std::iter::Cycle;
#[derive(Debug)]
pub struct Window<I, T> { pub iter: I, pub last: Option<T> }
#[derive(Debug)]
pub struct Rolling<T> { pub inner: Window<Cycle<Cursor>, T>, pub len: usize }
#[derive(Debug,Clone)]
pub struct Cursor(pub u32);
impl Iterator for Cursor {
    type Item = u32;
    fn next(&mut self) -> Option<u32> { self.0 += 1; Some(self.0) }
}
pub fn read<T: std::fmt::Debug>(w: &Rolling<T>) -> String {
    format!("{w:?}")
}
pub fn direct(w: &Rolling<i32>) -> String { read(w) }
pub fn relay(w: &Rolling<i32>) -> String { direct(w) }
pub struct Custom<I>(pub I);
impl<I> std::fmt::Debug for Custom<I> {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("custom") }
}
#[derive(Debug)]
pub struct Wrapped<I>(pub Custom<Cycle<I>>);
''')
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            runner = root / "main.rs"
            runner.write_text(source.read_text() + r'''
fn main() {
    let mut iter = Cursor(10).cycle();
    assert_eq!(iter.next(), Some(11));
    let mut w = Rolling { inner: Window { iter, last: None }, len: 3 };
    println!("{}", relay(&w));
    w.inner.last = Some(i32::MIN);
    println!("{}", relay(&w));
    println!("{:?}", Wrapped(Custom(w.inner.iter)));
}
''')
            subprocess.run(["rustc", runner, "-o", root / "runner"], check=True)
            empty, filled, custom = map(
                blood_string, subprocess.check_output([root / "runner"], text=True).splitlines()
            )
            (port / "behavior.blood").write_text(f'''namespace baport
test "derived wrapper preserves the cycle and calls custom Debug" {{
    let w = Rolling<i32> {{
        inner: Window<Ext_std__iter__Cycle<Cursor>, i32> {{
            iter: Ext_std__iter__Cycle<Cursor> {{
                orig: Cursor {{ field0: 10 }}, iter: Cursor {{ field0: 11 }}
            }},
            last: Option<i32>.None
        }},
        len: 3
    }}
    assert Rolling_T__fmt_debug<i32>(w) == {empty}
    assert read<i32>(w) == {empty}
    w.inner.last = Option<i32>.Some(-2147483647i32 - 1i32)
    assert Rolling_T__fmt_debug<i32>(w) == {filled}
    assert Rolling_T__fmt_debug__i32(w) == {filled}
    assert read<i32>(w) == {filled}
    assert read__i32(w) == {filled}
    assert direct(w) == {filled}
    assert relay(w) == {filled}
    assert w.inner.iter.orig.field0 == 10
    assert w.inner.iter.iter.field0 == 11
    let other = Wrapped<Cursor> {{
        field0: Custom<Ext_std__iter__Cycle<Cursor>> {{ field0: move w.inner.iter }}
    }}
    assert Wrapped_I__fmt_debug<Cursor>(other) == {custom}
}}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(["blood", "check", "--db", root / "check.db"], cwd=port, env=env, check=True)
            output = subprocess.check_output(
                ["blood", "test", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, text=True,
            )
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)

    def test_cell_fields_observe_refcell_borrows_without_consuming_the_payload(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            source = root / "lib.rs"
            source.write_text(r'''
use std::cell::{Cell, RefCell};
#[derive(Debug)]
pub struct State<T> { pub data: RefCell<T>, pub count: Cell<usize> }
pub fn read<T: std::fmt::Debug>(s: &State<T>) -> String { format!("{s:?}") }
pub fn direct(s: &State<i32>) -> String { read(s) }
pub fn relay(s: &State<i32>) -> String { direct(s) }

pub struct Temporary(pub i32);
impl std::fmt::Debug for Temporary {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_tuple("Temporary").field(&RefCell::new(self.0)).finish()
    }
}
''')
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            self.assertRegex(
                (port / "port.blood").read_text(),
                r"// TODO <Temporary as std::fmt::Debug>::fmt .*expected direct cell field",
            )
            runner = root / "main.rs"
            runner.write_text(source.read_text() + r'''
fn main() {
    let s = State { data: RefCell::new(i32::MIN), count: Cell::new(usize::MAX) };
    println!("{}", relay(&s));
    {
        let _reader = s.data.borrow();
        println!("{}", relay(&s));
    }
    {
        let mut writer = s.data.borrow_mut();
        println!("{}", relay(&s));
        *writer = 42;
    }
    println!("{}", relay(&s));
}
''')
            subprocess.run(["rustc", runner, "-o", root / "runner"], check=True)
            expected = subprocess.check_output([root / "runner"], text=True).splitlines()
            self.assertEqual(len(expected), 4)
            calls = ("State_T__fmt_debug<i32>", "State_T__fmt_debug__i32", "read<i32>",
                     "read__i32", "direct", "relay")
            lines = ['namespace baport', 'test "Debug observes the current borrow" {', '''
    let s = State<i32> {
        data: Ext_std__cell__RefCell<i32> {
            borrow: 0i64,
            value: Ext_std__cell__UnsafeCell<i32> { value: -2147483647i32 - 1i32 }
        },
        count: 18446744073709551615u64
    }''']
            for i, flag in enumerate((0, 1, -1, 0)):
                lines.append(f"    s.data.borrow = {flag}i64")
                for call in calls:
                    lines.append(f"    assert {call}(s) == {blood_string(expected[i])}")
                lines.append(f"    assert s.data.borrow == {flag}i64")
                if flag == -1:
                    lines.append("    s.data.value.value = 42i32")
            lines.append("}")
            (port / "cell_test.blood").write_text("\n".join(lines))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(["blood", "check", "--db", root / "check.db"], cwd=port, env=env, check=True)
            output = subprocess.check_output(
                ["blood", "test", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, text=True,
            )
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)

    def test_generic_sequence_debug_uses_element_views(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            source = root / "lib.rs"
            source.write_text(r'''
#[derive(Debug)]
pub struct Color<T>(pub [T; 3]);
pub fn array<T: core::fmt::Debug>(x: &[T; 3]) -> String { format!("{x:?}") }
pub fn slice<T: core::fmt::Debug>(x: &[T]) -> String { format!("{x:?}") }
pub fn vector<T: core::fmt::Debug>(x: &Vec<T>) -> String { format!("{x:?}") }
pub fn forward<T: core::fmt::Debug>(x: &[T; 3]) -> String { array(x) }
pub fn concrete(x: &[i32; 3]) -> String { forward(x) }
pub fn parts(x: &[i32]) -> String { slice(x) }
pub fn owned(x: &Vec<i32>) -> String { vector(x) }
pub fn color(x: &Color<i32>) -> String { format!("{x:?}") }
pub fn float_color(x: &Color<f32>) -> String { format!("{x:?}") }
pub fn float_sequence(x: &[f32; 3]) -> String { forward(x) }
pub fn doubles(x: &[f64]) -> String { slice(x) }
#[derive(Debug)]
pub struct Grid(pub [[f32; 3]; 2]);
pub fn grid(x: &Grid) -> String { format!("{x:?}") }
''')
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            runner = root / "main.rs"
            runner.write_text(source.read_text() + r'''
fn main() {
    let values = [i32::MIN, 0, i32::MAX];
    println!("{}", concrete(&values));
    println!("{}", parts(&values[1..]));
    println!("{}", owned(&values.to_vec()));
    println!("{}", color(&Color(values)));
    println!("{}", slice::<i32>(&[]));
    let floats = [-0.0f32, 1.25, 1e-12];
    println!("{}", float_color(&Color(floats)));
    println!("{}", float_sequence(&floats));
    println!("{}", doubles(&[f64::NEG_INFINITY, f64::NAN, 0.0]));
    println!("{}", grid(&Grid([floats, [f32::NAN, -4.0, 0.0]])));
}
''')
            subprocess.run(["rustc", runner, "-o", root / "runner"], check=True)
            array, tail, vector, color, empty, pixel_text, floats, doubles, grid = map(
                blood_string, subprocess.check_output([root / "runner"], text=True).splitlines()
            )
            (port / "sequence_test.blood").write_text(f'''namespace baport
test "read generic sequences through Debug" {{
    let values: [i32; 3] = [-2147483647i32 - 1i32, 0i32, 2147483647i32]
    assert array<i32>(values) == {array}
    assert array__i32(values) == {array}
    assert forward<i32>(values) == {array}
    assert forward__i32(values) == {array}
    assert concrete(values) == {array}
    let last: Vec<i32> = [0i32, 2147483647i32]
    assert slice<i32>(last) == {tail}
    assert slice__i32(last) == {tail}
    assert parts(last) == {tail}
    assert slice<i32>([]) == {empty}
    let all_values: Vec<i32> = [-2147483647i32 - 1i32, 0i32, 2147483647i32]
    assert vector<i32>(all_values) == {vector}
    assert vector__i32(all_values) == {vector}
    assert owned(all_values) == {vector}
    let pixel = Color<i32> {{ field0: values }}
    assert Color_T__fmt_debug<i32>(pixel) == {color}
    assert Color_T__fmt_debug__i32(pixel) == {color}
    assert color(pixel) == {color}
    let numbers: [f32; 3] = [-0.0f32, 1.25f32, 1.0e-12f32]
    let rgb = Color<f32> {{ field0: numbers }}
    assert Color_T__fmt_debug<f32>(rgb) == {pixel_text}
    assert Color_T__fmt_debug__f32(rgb) == {pixel_text}
    assert float_color(rgb) == {pixel_text}
    assert array<f32>(numbers) == {floats}
    assert array__f32(numbers) == {floats}
    assert forward<f32>(numbers) == {floats}
    assert forward__f32(numbers) == {floats}
    assert float_sequence(numbers) == {floats}
    let special: Vec<f64> = [f64.from_bits(18442240474082181120u64), f64.from_bits(9221120237041090560u64), 0.0f64]
    assert slice<f64>(special) == {doubles}
    assert slice__f64(special) == {doubles}
    assert doubles(special) == {doubles}
    let matrix = Grid {{ field0: [numbers, [f32.from_bits(2143289344u32), -4.0f32, 0.0f32]] }}
    assert Grid_fmt_debug(matrix) == {grid}
    assert grid(matrix) == {grid}
}}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])
            output = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(output.returncode, 0, output.stdout + output.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output.stdout)

    def test_unicode_debug_text_matches_rust(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            port = root / "port"
            source.write_text(SOURCE)
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            blocked = {f["name"]: f["todo"] for f in report["functions"] if f["todo"]}
            self.assertIn("debug_float", report["symbols"])
            self.assertIn("debug_without_clone", report["symbols"])
            self.assertIsNotNone(blocked.get("debug_bad_interior"))
            self.assertIsNotNone(blocked.get("debug_bad_tree_cell"))
            self.assertIsNotNone(blocked.get("debug_bad_tree_clone"))
            self.assertEqual(blocked.get("ReassignedMap_fmt_debug"), "fmt debug method")
            for name in ["debug_values", "debug_record", "debug_option", "debug_result", "debug_result_nested", "debug_result_effect", "debug_literals", "debug_effect", "debug_sequences", "debug_sequence_effect", "debug_sequence_reuse", "debug_seq_record", "debug_map_values", "debug_map_empty", "debug_tree_map", "debug_tree_forward", "debug_tree_method", "debug_manual_propagation"]:
                self.assertIn(name, report["symbols"])

            subprocess.run(
                ["rustc", "--crate-type", "rlib", "--crate-name", "sample", source, "-o", root / "libsample.rlib"],
                check=True,
            )
            runner = root / "runner.rs"
            runner.write_text(RUNNER)
            subprocess.run(
                ["rustc", runner, "--extern", f"sample={root / 'libsample.rlib'}", "-o", root / "runner"],
                check=True,
            )
            oracle = subprocess.check_output([root / "runner"], text=True).splitlines()
            self.assertEqual(len(oracle), 23)

            s = "a'\"" + "\\" + "\n\t\r\x00\x07é\u0301\u200d\u200b🦀"
            bs = blood_string(s)
            lines = [
                "namespace baport",
                "",
                'test "debug text unicode oracle" {',
                f"    let s = {bs}",
                '    assert debug_float(-0.0f64) == "-0.0"',
                f"    assert debug_values(s.clone(), 0u32, 42u32) == {blood_string(oracle[0])}",
                f"    assert debug_record(s.clone(), 0u32, 42u32) == {blood_string(oracle[1])}",
                f"    assert debug_option(.Some(s.clone()), .Some(0u32)) == {blood_string(oracle[2])}",
                f"    assert debug_option(.None, .None) == {blood_string(oracle[3])}",
                f"    assert debug_literals() == {blood_string(oracle[4])}",
                f"    assert debug_result(.Ok(s.clone()), .Err(9u32)) == {blood_string(oracle[5])}",
                f"    assert debug_result(.Err(7u32), .Ok(120u32)) == {blood_string(oracle[6])}",
                f"    assert debug_result_nested(.Ok((.Some(s.clone()), ()))) == {blood_string(oracle[7])}",
                f"    assert debug_result_nested(.Err(11u32)) == {blood_string(oracle[8])}",
                "}",
                "",
            ]
            effect_count, effect_text = oracle[10].split("|", 1)
            self.assertEqual(effect_count, "2")
            lines.insert(-2, f"    assert debug_effect(s.clone(), 0u32) == (2u64, {blood_string(effect_text)})")
            result_count, result_text = oracle[9].split("|", 1)
            self.assertEqual(result_count, "1")
            lines.insert(-2, f"    assert debug_result_effect(1u32) == (1u64, {blood_string(result_text)})")
            lines.insert(-2, f'    assert debug_sequences([s.clone(), "\u00e9"], [0u8, 10u8, 97u8], ([1u8, 255u8], [2u8, 3u8])) == {blood_string(oracle[11])}')
            sequence_count, sequence_text = oracle[12].split("|", 1)
            self.assertEqual(sequence_count, "1")
            lines.insert(-2, f'    assert debug_sequence_effect(["x", s.clone()]) == (1u64, {blood_string(sequence_text)})')
            reuse_count, reuse_text = oracle[13].split("|", 1)
            self.assertEqual(reuse_count, "2")
            lines.insert(-2, f'    assert debug_sequence_reuse(["one", s.clone()]) == (2u64, {blood_string(reuse_text)})')
            lines.insert(-2, f'    assert debug_seq_record(s.clone()) == {blood_string(oracle[14])}')
            lines.insert(-2, f'    assert debug_map_values(5u32, 7u32) == {blood_string(oracle[15])}')
            lines.insert(-2, f'    assert debug_map_empty() == {blood_string(oracle[16])}')
            lines.insert(-2, f'    assert debug_tree_map() == {blood_string(oracle[17])}')
            lines.insert(-2, f'    assert debug_tree_forward() == {blood_string(oracle[18])}')
            lines.insert(-2, f'    assert debug_tree_method() == {blood_string(oracle[19])}')
            lines.insert(-2, f'    assert debug_manual_propagation(42u32) == {blood_string(oracle[20])}')
            lines.insert(-2, '    let values: Vec<CloneEffect> = [CloneEffect { field0: 2 }, CloneEffect { field0: 255 }]')
            lines.insert(-2, f'    assert debug_without_clone(move values) == {blood_string(oracle[21])}')
            lines.insert(-2, '    let tree = Branch.Split { left: std.Box.new(Branch.Leaf(0u32)), right: std.Box.new(Branch.Leaf(4294967295u32)) }')
            for _ in range(2):
                lines.insert(-2, f'    assert debug_branch(tree) == {blood_string(oracle[22])}')
            (port / "behavior.blood").write_text("\n".join(lines))
            subprocess.run(["blood", "check"], cwd=port, check=True)

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            env["BLOOD_DB"] = str(root / "blood-db")
            if os.environ.get("BLOOD_CC"):
                env["BLOOD_CC"] = os.environ["BLOOD_CC"]
            tested = subprocess.run(
                ["blood", "test", "--engine", "native"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(tested.returncode, 0, tested.stdout + tested.stderr)
            self.assertIn("executed=1 passed=1", tested.stdout)


if __name__ == "__main__":
    unittest.main()
