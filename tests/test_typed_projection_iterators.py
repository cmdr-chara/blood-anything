import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from tests.fold_witness import streamed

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


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedProjectionIterators(unittest.TestCase):
    def test_unrepresentable_reduction_types_stay_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "reductions.rs"
            source.write_text(r"""
pub fn digits<I: Iterator, B, F: FnMut(B, I::Item) -> B>(it: I, init: B, f: F) -> B {
    it.fold(init, f)
}
pub fn reverse<I: DoubleEndedIterator, B, F: FnMut(B, I::Item) -> B>(it: I, init: B, f: F) -> B {
    it.rfold(init, f)
}
pub fn from_iter<I: IntoIterator, B, F: FnMut(B, I::Item) -> B>(it: I, init: B, f: F) -> B {
    it.into_iter().fold(init, f)
}
pub trait Other {
    fn fold<B, F: FnMut(B, i32) -> B>(self, init: B, f: F) -> B;
}
pub fn unrelated<I: Other, B, F: FnMut(B, i32) -> B>(it: I, init: B, f: F) -> B {
    it.fold(init, f)
}
pub fn indirect<I: Iterator, F: FnMut(&I::Item) -> bool>(mut it: I, mut f: F) -> bool {
    it.all(|item| f(&item))
}
pub fn remaining<I: Iterator, F: FnMut(I::Item) -> bool>(mut it: I, f: F) -> Option<I::Item> {
    it.any(f);
    it.next()
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            blocked = {item["name"] for item in report["functions"] if item["todo"]}
            self.assertEqual(
                blocked,
                {"reverse", "unrelated"},
            )
            for name in ("remaining", "indirect", "digits", "from_iter"):
                self.assertIsNone(
                    next(item for item in report["functions"] if item["name"] == name)["todo"]
                )
            with (port / "port.blood").open("a") as output:
                output.write(r"""
pub struct RangeProbe { lo: i32, hi: i32 }
impl BaTrait_std_iter_Iterator<i32> for RangeProbe {

    fn next(mut arg0: Self) -> Option<i32> {
        if arg0.lo >= arg0.hi { return .None }
        let x = arg0.lo
        arg0.lo += 1
        .Some(x)
    }
    fn any_F(mut arg0: Self, arg1: (move i32) -> bool) -> bool {
        let out = false
        loop {
            if arg0.lo >= arg0.hi { break }
            let x = arg0.lo
            arg0.lo += 1
            if arg1(move x) { out = true; break }
        }
        out
    }
}
impl BaTrait_std_iter_IntoIterator<i32, RangeProbe> for RangeProbe {
    fn into_iter(move arg0: Self) -> RangeProbe { arg0 }
}
""" + streamed("RangeProbe", "i32") + r"""
fn append_digit(move a: i32, move b: i32) -> i32 { a * 10 + b }
test "forward fold on iterator and into iterator" {
    assert digits<i32, RangeProbe, i32>(move probe(2), move 1, append_digit) == 1234
    assert from_iter<i32, RangeProbe, RangeProbe, i32>(move probe(3), move 2, append_digit) == 234
}
fn third(move b: i32) -> bool { assert b < 4; b == 3 }
fn probe(lo: i32) -> RangeProbe { RangeProbe { lo: lo, hi: 5 } }
test "virtual any keeps short circuit state" {
    assert remaining<i32, RangeProbe>(move probe(1), third) == Option<i32>.Some(4)
}
""")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "store"],
                cwd=port,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=2", result.stdout + result.stderr)

    def test_local_iterator_reduction_witnesses_differentially(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "reductions.rs"
            source.write_text(r"""
pub struct Defaulted { seen: i32 }
impl Defaulted { pub fn new() -> Self { Self { seen: 0 } } }
impl Iterator for Defaulted {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.seen >= 3 { None } else { self.seen += 1; Some(self.seen) }
    }
}
impl DoubleEndedIterator for Defaulted {
    fn next_back(&mut self) -> Option<i32> {
        if self.seen >= 3 { None } else { self.seen += 1; Some(10 + self.seen) }
    }
}

pub struct Custom { seen: i32 }
impl Custom { pub fn new() -> Self { Self { seen: 0 } } }
impl Iterator for Custom {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.seen >= 3 { None } else { self.seen += 1; Some(self.seen) }
    }
    fn fold<B, F>(self, init: B, mut f: F) -> B
    where F: FnMut(B, Self::Item) -> B {
        f(init, 100)
    }
    fn all<F>(&mut self, _f: F) -> bool
    where F: FnMut(Self::Item) -> bool {
        true
    }
    fn any<F>(&mut self, _f: F) -> bool
    where F: FnMut(Self::Item) -> bool {
        true
    }
}
impl DoubleEndedIterator for Custom {
    fn next_back(&mut self) -> Option<i32> {
        if self.seen >= 3 { None } else { self.seen += 1; Some(10 + self.seen) }
    }
    fn rfold<B, F>(self, init: B, mut f: F) -> B
    where F: FnMut(B, Self::Item) -> B {
        f(init, 200)
    }
}

fn add(a: i32, b: i32) -> i32 { a + b }
fn small(x: i32) -> bool { x < 4 }
fn negative(x: i32) -> bool { x < 0 }
fn hundred(x: i32) -> bool { x == 100 }
pub fn generic_fold<I: Iterator, F: FnMut(i32, I::Item) -> i32>(it: I, init: i32, f: F) -> i32 { it.fold(init, f) }
pub fn generic_all<I: Iterator, F: FnMut(I::Item) -> bool>(mut it: I, f: F) -> bool { it.all(f) }
pub fn generic_any<I: Iterator, F: FnMut(I::Item) -> bool>(mut it: I, f: F) -> bool { it.any(f) }
pub fn generic_rfold<I: DoubleEndedIterator, F: FnMut(i32, I::Item) -> i32>(it: I, init: i32, f: F) -> i32 { it.rfold(init, f) }

pub fn default_fold_case() -> i32 { generic_fold(Defaulted::new(), 5, add) }
pub fn default_all_case() -> i32 { if generic_all(Defaulted::new(), negative) { 1 } else { 0 } }
pub fn default_any_case() -> i32 { if generic_any(Defaulted::new(), small) { 1 } else { 0 } }
pub fn default_rfold_case() -> i32 { generic_rfold(Defaulted::new(), 5, add) }
pub fn custom_fold_case() -> i32 { generic_fold(Custom::new(), 5, add) }
pub fn custom_all_case() -> i32 { if generic_all(Custom::new(), negative) { 1 } else { 0 } }
pub fn custom_any_case() -> i32 { if generic_any(Custom::new(), hundred) { 1 } else { 0 } }
pub fn custom_rfold_case() -> i32 { generic_rfold(Custom::new(), 5, add) }
pub fn effect_fold_case() -> i32 {
    let mut extra = 0;
    let out = generic_fold(Defaulted::new(), 0, |acc, x| {
        extra += x;
        acc + x + extra
    });
    out * 100 + extra
}
""")
            port = root / "port"
            result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            blocked = {item["name"] for item in report["functions"] if item["todo"]}
            self.assertEqual(blocked, set())
            text = (port / "port.blood").read_text()
            self.assertIn("impl BaTrait_std_iter_Iterator<i32> for Defaulted", text)
            self.assertIn("impl BaTrait_std_iter_Iterator<i32> for Custom", text)
            self.assertIn("fn fold_i32_F", text)
            self.assertIn("fn rfold_i32_F", text)
            with (port / "port.blood").open("a") as output:
                output.write(r"""
fn add_move(a: i32, move b: i32) -> i32 { a + b }
fn negative_move(move x: i32) -> bool { x < 0 }
fn hundred_move(move x: i32) -> bool { x == 100 }
test "direct generic reduction invocations" {
    assert generic_fold<i32, Defaulted>(move Defaulted_new(), 5, add_move) == 11
    assert generic_fold<i32, Custom>(move Custom_new(), 5, add_move) == 105
    assert !generic_all<i32, Defaulted>(move Defaulted_new(), negative_move)
    assert generic_all<i32, Custom>(move Custom_new(), negative_move)
    assert !generic_any<i32, Defaulted>(move Defaulted_new(), hundred_move)
    assert generic_any<i32, Custom>(move Custom_new(), hundred_move)
    assert generic_rfold<i32, Defaulted>(move Defaulted_new(), 5, add_move) == 41
    assert generic_rfold<i32, Custom>(move Custom_new(), 5, add_move) == 205
}
""")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-store"],
                cwd=port,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertTrue(json.loads(check.stdout)["ok"])
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "store"],
                cwd=port,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1", result.stdout + result.stderr)

            verify = root / "verify"
            result = subprocess.run(
                [*CLI, source, verify, "--verify", "--count", "1"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((verify / "translation.json").read_text())
            self.assertEqual(report["verified_samples"], 9)
            self.assertCountEqual(
                report["verified_symbols"],
                [
                    "default_fold_case",
                    "default_all_case",
                    "default_any_case",
                    "default_rfold_case",
                    "custom_fold_case",
                    "custom_all_case",
                    "custom_any_case",
                    "custom_rfold_case",
                    "effect_fold_case",
                ],
            )

    def test_try_fold_overrides_are_not_synthesized_as_next_loops(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "tryfold.rs"
            source.write_text(r"""
#![feature(try_trait_v2)]
use std::ops::Try;

pub struct TryCustom { seen: i32 }
impl TryCustom { pub fn new() -> Self { Self { seen: 0 } } }
impl Iterator for TryCustom {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.seen >= 3 { None } else { self.seen += 1; Some(self.seen) }
    }
    fn try_fold<B, F, R>(&mut self, init: B, mut f: F) -> R
    where
        F: FnMut(B, Self::Item) -> R,
        R: Try<Output = B>,
    {
        f(init, 100)
    }
}
fn small(x: i32) -> bool { x < 4 }
fn hundred(x: i32) -> bool { x == 100 }
pub fn generic_all<I: Iterator, F: FnMut(I::Item) -> bool>(mut it: I, f: F) -> bool { it.all(f) }
pub fn generic_any<I: Iterator, F: FnMut(I::Item) -> bool>(mut it: I, f: F) -> bool { it.any(f) }
pub fn generic_find<I: Iterator, P: FnMut(&I::Item) -> bool>(mut it: I, p: P) -> Option<I::Item> { it.find(p) }
fn three(x: &i32) -> bool { *x == 3 }
pub fn try_all_case() -> i32 { if generic_all(TryCustom::new(), small) { 1 } else { 0 } }
pub fn try_any_case() -> i32 { if generic_any(TryCustom::new(), hundred) { 1 } else { 0 } }
pub fn try_ref_all_case() -> i32 {
    let mut custom = TryCustom::new();
    if generic_all(&mut custom, small) { 1 } else { 0 }
}
pub fn inclusive_range_all_case() -> i32 { if generic_all(1..=5, small) { 1 } else { 0 } }
pub fn try_find_case() -> i32 { match generic_find(TryCustom::new(), three) { Some(x) => x, None => 0 } }
pub fn forward_any<I: Iterator<Item = i32>>(it: I) -> bool { generic_any(it, hundred) }
pub fn relay_any<I: Iterator<Item = i32>>(it: I) -> bool { forward_any(it) }
pub fn forward_find<I: Iterator<Item = i32>>(it: I) -> Option<i32> { generic_find(it, three) }
pub fn via_any() -> bool { relay_any(TryCustom::new()) }
pub fn via_find() -> Option<i32> { forward_find(TryCustom::new()) }
pub fn try_fused_all_case() -> i32 {
    let mut fused = TryCustom::new().fuse();
    if fused.all(small) { 1 } else { 0 }
}
""")
            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + r"""
fn main() {
    assert!(via_any());
    assert_eq!(via_find(), None);
    let mut continuing = TryCustom::new().fuse();
    assert!(continuing.all(hundred));
    assert_eq!(continuing.next(), None);
    let mut breaking = TryCustom::new().fuse();
    assert!(!breaking.all(small));
    assert_eq!(breaking.next(), Some(1));
}
""")
            binary = root / "oracle"
            subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition", "2024", oracle, "-o", binary],
                check=True,
                capture_output=True,
            )
            subprocess.run([binary], check=True, capture_output=True)
            port = root / "port"
            result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            text = (port / "port.blood").read_text()
            self.assertNotIn("impl BaTrait_std_iter_Iterator<i32> for TryCustom", text)
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "store"],
                cwd=port,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            report = json.loads(check.stdout)
            self.assertTrue(report["ok"])
            translation = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in translation["functions"]}
            self.assertIsNone(functions["generic_all"]["todo"])
            self.assertIsNone(functions["generic_any"]["todo"])
            self.assertEqual(
                functions["try_all_case"]["todo"], "iterator try_fold witness"
            )
            self.assertEqual(
                functions["try_any_case"]["todo"], "iterator try_fold witness"
            )
            self.assertEqual(
                functions["try_ref_all_case"]["todo"], "iterator try_fold witness"
            )
            self.assertEqual(
                functions["inclusive_range_all_case"]["todo"], "iterator try_fold witness"
            )
            self.assertEqual(
                functions["try_find_case"]["todo"], "iterator try_fold witness"
            )
            self.assertEqual(functions["try_fused_all_case"]["todo"], "fused try_fold override")
            for name in ("forward_any", "relay_any", "forward_find"):
                self.assertIsNone(functions[name]["todo"], name)
            for name in ("via_any", "via_find"):
                self.assertEqual(functions[name]["todo"], "concrete trait witness", name)
            self.assertIn(
                "pub fn generic_all<I_Item: std.Storable, I: BaTrait_std_iter_Iterator<I_Item>>",
                text,
            )
            self.assertIn(
                "pub fn generic_any<I_Item: std.Storable, I: BaTrait_std_iter_Iterator<I_Item>>",
                text,
            )

    def test_fused_generic_wrapper_try_fold_override_is_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "wrapper.rs"
            source.write_text(r"""
#![feature(try_trait_v2)]
use std::ops::Try;
fn small(x: i32) -> bool { x < 2 }
pub struct Wrapper<T> { value: T, seen: i32 }
impl<T> Wrapper<T> { pub fn new(value: T) -> Self { Self { value, seen: 0 } } }
impl<T> Iterator for Wrapper<T> {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.seen >= 3 { None } else { self.seen += 1; Some(self.seen) }
    }
    fn try_fold<B, F, R>(&mut self, init: B, mut f: F) -> R
    where
        F: FnMut(B, Self::Item) -> R,
        R: Try<Output = B>,
    {
        f(init, 100)
    }
}
pub fn fused_wrapper<T>(value: T) -> i32 {
    let mut fused = Wrapper::new(value).fuse();
    let out = fused.all(small);
    if out { return 0 }
    fused.next().unwrap_or(0)
}
""")
            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + r"""
fn main() {
    assert_eq!(fused_wrapper(0u8), 1);
}
""")
            binary = root / "oracle"
            subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition", "2024", oracle, "-o", binary],
                check=True,
                capture_output=True,
            )
            subprocess.run([binary], check=True, capture_output=True)
            port = root / "port"
            result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            translation = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in translation["functions"]}
            self.assertEqual(functions["fused_wrapper"]["todo"], "fused try_fold override")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "store"],
                cwd=port,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertTrue(json.loads(check.stdout)["ok"])




    def test_inline_closures_in_iterator_operations_differentially(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "inline.rs"
            source.write_text(r"""
pub struct Counter { seen: i32, end: i32 }
impl Counter { pub fn new(end: i32) -> Self { Self { seen: 0, end } } }
impl Iterator for Counter {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.seen >= self.end { None } else { self.seen += 1; Some(self.seen) }
    }
}
pub fn indirect<I: Iterator, F: FnMut(&I::Item) -> bool>(mut it: I, mut f: F) -> bool {
    it.all(|item| f(&item))
}
pub fn find_positive<I: Iterator, P: FnMut(&I::Item) -> bool>(mut it: I, p: P) -> Option<I::Item> {
    it.find(p)
}
pub fn all_positive<I: Iterator>(mut it: I) -> bool where I::Item: PartialOrd<i32> {
    it.all(|x| x > 0)
}
pub fn indirect_effect() -> i32 {
    let mut calls = 0;
    let result = indirect(Counter::new(4), |x| { calls += 1; *x < 3 });
    (result as i32) + 10 * calls
}
pub fn find_case() -> i32 {
    match find_positive(Counter::new(4), |x| *x == 3) { Some(x) => x, None => 0 }
}
""")
            oracle = root / "oracle.rs"
            oracle.write_text(
                'include!("inline.rs");\nfn main() { println!("{} {}", indirect_effect(), find_case()); }\n'
            )
            build = subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", oracle, "-o", root / "oracle"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(build.returncode, 0, build.stderr)
            oracle_out = subprocess.check_output([root / "oracle"], text=True).strip()
            self.assertEqual(oracle_out, "30 3")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            with (port / "port.blood").open("a") as output:
                output.write(r"""
test "inline closure operations" {
    assert indirect_effect() == 30
    assert find_case() == 3
    assert indirect<i32, Counter>(Counter_new(4), { (x: i32) -> bool => x < 3 }) == false
    assert find_positive<i32, Counter>(Counter_new(4), { (x: i32) -> bool => x == 3 }) == Option<i32>.Some(3)
}
""")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "store"],
                cwd=port,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1", result.stdout + result.stderr)

    def test_non_iterator_associated_borrowed_outputs_stay_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "pixel.rs"
            source.write_text(r"""
pub trait Pixel: Copy {
    type Subpixel;
    const CHANNEL_COUNT: u8;
    fn channels(&self) -> &[Self::Subpixel];
}
pub struct Layout { pub channels: u8, pub width: u32 }
pub struct FlatSamples<S> { pub samples: S, pub layout: Layout }
impl<'a, T> FlatSamples<&'a [T]> {
    pub fn with_monocolor<P>(pixel: &'a P, width: u32) -> Self
    where P: Pixel<Subpixel = T> {
        FlatSamples {
            samples: pixel.channels(),
            layout: Layout { channels: P::CHANNEL_COUNT, width },
        }
    }
}
""")
            port = root / "port"
            result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            translation = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in translation["functions"]}
            self.assertIn(
                functions["FlatSamples___a__T___with_monocolor"]["todo"],
                {"borrowed trait operation result", "generic trait operation",
                 "generic slice snapshot field"},
            )
            self.assertNotIn("fn FlatSamples___a__T___with_monocolor(", (port / "port.blood").read_text())

    def test_iterator_item_specializations_share_symbolic_next(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "items.rs"
            source.write_text(r"""
use std::io;
pub struct Bytes { left: u8 }
impl Iterator for Bytes {
    type Item = Result<u8, io::Error>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.left == 0 { None } else { self.left -= 1; Some(Ok(self.left)) }
    }
}
pub struct Pairs { left: u8 }
impl Iterator for Pairs {
    type Item = (String, u64);
    fn next(&mut self) -> Option<Self::Item> {
        if self.left == 0 { None } else { self.left -= 1; Some((String::new(), self.left as u64)) }
    }
}
pub fn take_byte<I: Iterator<Item = Result<u8, io::Error>>>(mut iter: I) -> u8 {
    match iter.next() { Some(Ok(x)) => x, _ => 0 }
}
pub fn take_pair<I: Iterator<Item = (String, u64)>>(mut iter: I) -> u64 {
    match iter.next() { Some((_, x)) => x, _ => 0 }
}
pub fn byte_value() -> u8 { take_byte(Bytes { left: 2 }) }
pub fn pair_value() -> u64 { take_pair(Pairs { left: 2 }) }
""")
            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + r"""
fn main() {
    assert_eq!(byte_value(), 1);
    assert_eq!(pair_value(), 1);
    assert_eq!(take_byte(Bytes { left: 2 }), 1);
    assert_eq!(take_pair(Pairs { left: 2 }), 1);
}
""")
            binary = root / "oracle"
            subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition", "2024", oracle, "-o", binary],
                check=True,
                capture_output=True,
            )
            subprocess.run([binary], check=True, capture_output=True)
            port = root / "port"
            result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            text = (port / "port.blood").read_text()
            self.assertIn("fn next(mut arg0: Self) -> Option<Self_Item>", text)
            self.assertIn(
                "impl BaTrait_std_iter_Iterator<std.Result<u8, BaIoError>> for Bytes",
                text,
            )
            self.assertIn("impl BaTrait_std_iter_Iterator<(str, u64)> for Pairs", text)
            with (port / "port.blood").open("a") as output:
                output.write(r"""
test "distinct iterator item specializations dispatch" {
    assert byte_value() == 1u8
    assert pair_value() == 1u64
    assert take_byte(Bytes { left: 2 }) == 1u8
    assert take_pair(Pairs { left: 2 }) == 1u64
}
""")
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "store"],
                cwd=port,
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("executed=1 passed=1", run.stdout + run.stderr)

    def test_projection_operations_hidden_fields_and_clone_witnesses_differentially(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "projection.rs"
            source.write_text(r"""
#[derive(Clone, Copy)]
pub struct Counter { pub left: usize, pub value: u64 }
impl Counter {
    pub fn new(left: usize) -> Self { Self { left, value: 10 } }
}
impl Iterator for Counter {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.left == 0 {
            None
        } else {
            self.left -= 1;
            self.value += 1;
            Some(self.value)
        }
    }
}

pub struct C<I: Iterator> { pub item: Option<I::Item>, pub iter: I }
impl<I, A> Iterator for C<I>
where
    I: Iterator<Item = A>,
    A: Clone,
{
    type Item = A;
    fn next(&mut self) -> Option<A> { self.iter.next() }
}
pub fn c_next_n(left: u64) -> u64 {
    let mut c = C { item: None, iter: Counter::new((left % 4) as usize) };
    match c.next() { Some(x) => x, None => 0 }
}

#[derive(Clone, Copy)]
pub struct OptionCounter { pub left: usize, pub value: u64 }
impl Iterator for OptionCounter {
    type Item = Option<u64>;
    fn next(&mut self) -> Option<Option<u64>> {
        if self.left == 0 {
            None
        } else {
            self.left -= 1;
            self.value += 2;
            Some(Some(self.value))
        }
    }
}
pub struct WhileSome<I> { pub iter: I }
impl<I, A> Iterator for WhileSome<I>
where
    I: Iterator<Item = Option<A>>,
{
    type Item = A;
    fn next(&mut self) -> Option<Self::Item> {
        match self.iter.next() {
            None | Some(None) => None,
            Some(elt) => elt,
        }
    }
}
pub fn whilesome_sum_n(left: u64) -> u64 {
    let mut it = WhileSome { iter: OptionCounter { left: (left % 4) as usize, value: 20 } };
    let mut sum = 0;
    for _ in 0..3 {
        if let Some(x) = it.next() { sum += x; }
    }
    sum
}

pub struct LazyBuffer<I: Iterator> { pub saved: Option<I::Item>, pub iter: I }
pub fn lazy_new<I: Iterator>(iter: I) -> LazyBuffer<I> {
    LazyBuffer { saved: None, iter }
}
pub fn lazy_state_n(left: u64) -> u64 {
    let lazy = lazy_new(Counter::new((left % 4) as usize));
    lazy.iter.left as u64 + lazy.iter.value + u64::from(lazy.saved.is_some())
}

pub struct HeadTail<I: Iterator> { pub head: I::Item, pub tail: I }
impl<I> Clone for HeadTail<I>
where
    I: Clone + Iterator,
    I::Item: Clone,
{
    fn clone(&self) -> Self {
        Self { head: self.head.clone(), tail: self.tail.clone() }
    }
}

pub fn clone_pair<T: Clone>(value: T) -> (T, T) {
    (value.clone(), value)
}
pub fn clone_pair_n(left: u64) -> u64 {
    let (a, b) = clone_pair(left % 5);
    a + b
}

#[derive(Copy)]
pub struct IncClone { pub value: u64, pub cloned: u64 }
impl Clone for IncClone {
    fn clone(&self) -> Self { Self { value: self.value, cloned: self.cloned + 1 } }
}
pub fn clone_pair_inc_n(left: u64) -> u64 {
    let (a, b) = clone_pair(IncClone { value: left % 5, cloned: 0 });
    a.cloned * 100 + b.cloned + a.value
}

pub fn unary_tuple<I: Iterator>(mut iter: I) -> Option<(I::Item,)> {
    match iter.next() {
        Some(x) => Some((x,)),
        None => None,
    }
}
""")
            port = root / "port"
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "10"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            positive = [
                "c_next_n",
                "whilesome_sum_n",
                "lazy_state_n",
                "clone_pair_n",
                "clone_pair_inc_n",
            ]
            for name in positive:
                self.assertIsNone(functions[name]["todo"], name)
            for generic in [
                "C_I__next",
                "WhileSome_I__next",
                "lazy_new",
                "clone_pair",
                "IncClone_clone",
                "HeadTail_I__clone",
            ]:
                self.assertIsNone(functions[generic]["todo"], generic)
            self.assertCountEqual(report["verified_symbols"], positive)
            self.assertEqual(report["verified_samples"], 10 * len(positive))
            self.assertIsNone(functions["unary_tuple"]["todo"])
            check = subprocess.run(
                ["blood", "check"], cwd=port, capture_output=True, text=True
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)


    def test_std_fuse_wraps_and_forwards_iterator_state_differentially(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "fuse.rs"
            source.write_text(r"""
use std::iter::Fuse;

#[derive(Clone, Copy)]
pub struct Counter { pub left: usize, pub value: u64 }
impl Counter {
    pub fn new(left: usize) -> Self { Self { left, value: 10 } }
}
impl Iterator for Counter {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.left == 0 {
            None
        } else {
            self.left -= 1;
            self.value += 1;
            Some(self.value)
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}

pub struct FuseWrap<I: Iterator> { pub iter: Fuse<I> }
impl<I: Iterator> Iterator for FuseWrap<I> {
    type Item = I::Item;
    fn next(&mut self) -> Option<Self::Item> { self.iter.next() }
    fn size_hint(&self) -> (usize, Option<usize>) { self.iter.size_hint() }
}

pub fn fuse_new<I: Iterator>(iter: I) -> FuseWrap<I> {
    FuseWrap { iter: iter.fuse() }
}

pub fn fuse_values_n(left: u64) -> u64 {
    let mut f = fuse_new(Counter::new((left % 3 + 1) as usize));
    let a = f.next().unwrap_or(0);
    let hint = f.size_hint().0 as u64;
    let b = f.next().unwrap_or(0);
    a * 100 + b * 10 + hint
}

pub fn fuse_all_remainder_n(left: u64) -> u64 {
    let mut f = Counter::new((left % 2 + 3) as usize).fuse();
    let all_out = f.all(|x| x < 12);
    if all_out {
        return 0;
    }
    f.next().unwrap_or(0)
}

pub fn fuse_any_remainder_n(left: u64) -> u64 {
    let mut f = Counter::new((left % 2 + 3) as usize).fuse();
    let any_out = f.any(|x| x > 11);
    if !any_out {
        return 0;
    }
    f.next().unwrap_or(0)
}

pub fn fuse_complete_exhausts_n(left: u64) -> u64 {
    let mut f = Counter::new((left % 2 + 1) as usize).fuse();
    if !f.all(|x| x > 0) {
        return 0;
    }
    f.next().unwrap_or(99)
}
""")
            port = root / "port"
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "10"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in [
                "FuseWrap_I__next",
                "FuseWrap_I__size_hint",
                "fuse_new",
                "fuse_values_n",
                "fuse_all_remainder_n",
                "fuse_any_remainder_n",
                "fuse_complete_exhausts_n",
            ]:
                self.assertIsNone(functions[name]["todo"], name)
            self.assertEqual(
                report["verified_symbols"],
                [
                    "fuse_values_n",
                    "fuse_all_remainder_n",
                    "fuse_any_remainder_n",
                    "fuse_complete_exhausts_n",
                ],
            )
            self.assertEqual(report["verified_samples"], 40)
            check = subprocess.run(
                ["blood", "check"], cwd=port, capture_output=True, text=True
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)

    def test_user_std_clone_path_is_not_the_lang_clone_trait(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "fake_clone.rs"
            source.write_text(r"""
pub mod std {
    pub mod clone {
        pub trait Clone {
            fn clone(&self) -> Self;
        }
    }
}

pub fn fake_clone<T: crate::std::clone::Clone>(x: T) -> T {
    x.clone()
}
""")
            port = root / "port"
            result = subprocess.run(
                [*CLI, source, port], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            self.assertEqual(functions["fake_clone"]["todo"], "reserved trait operation")
            self.assertNotIn("BaTrait_std_clone_Clone", (port / "port.blood").read_text())




MPF_DEP_RS = r'''
pub trait Pix: Copy {
    type Sub: Copy;
    const WIDTH: u8;
    fn write(items: &mut [Self::Sub]) -> &mut Self;
    fn write_slice(items: &mut [Self::Sub]) -> &mut [Self] {
        panic!("write_slice not implemented")
    }
    fn inc(&mut self);
}
impl Pix for u16 {
    type Sub = u16;
    const WIDTH: u8 = 1;
    fn inc(&mut self) { *self += 1; }
    fn write(items: &mut [u16]) -> &mut Self { &mut items[0] }
    #[inline]
    fn write_slice(items: &mut [u16]) -> &mut [u16] { items }
}
impl Pix for u8 {
    type Sub = u8;
    const WIDTH: u8 = 1;
    fn inc(&mut self) { *self = self.wrapping_add(1); }
    fn write(items: &mut [u8]) -> &mut Self {
        assert!(items.len() == 1);
        items[0] = items[0].wrapping_add(1);
        assert!(items[0] != 100);
        &mut items[0]
    }
    fn write_slice(items: &mut [u8]) -> &mut [u8] {
        let len = items.len();
        if len != 0 {
            items[len - 1] = items[len - 1].wrapping_add(1);
            assert!(items[len - 1] != 100);
        }
        let keep = len.saturating_sub(1);
        &mut items[..keep]
    }
}
pub struct Px<'a, P: Pix> {
    chunks: std::slice::ChunksExactMut<'a, P::Sub>,
}
impl<'a, P: Pix + 'a> Iterator for Px<'a, P> {
    type Item = &'a mut P;
    fn next(&mut self) -> Option<Self::Item> {
        self.chunks.next().map(|items| P::write(items))
    }
}
pub struct PxForEach<'a, P: Pix> {
    chunks: std::slice::ChunksExactMut<'a, P::Sub>,
}
impl<'a, P: Pix + 'a> Iterator for PxForEach<'a, P> {
    type Item = &'a mut P;
    fn next(&mut self) -> Option<Self::Item> { self.chunks.next().map(|items| P::write(items)) }
    fn for_each<F: FnMut(Self::Item)>(self, mut f: F) {
        let mut this = self;
        let _ = this.next();
        while let Some(item) = this.next() { f(item); }
    }
}
pub struct PxFold<'a, P: Pix> {
    chunks: std::slice::ChunksExactMut<'a, P::Sub>,
}
impl<'a, P: Pix + 'a> Iterator for PxFold<'a, P> {
    type Item = &'a mut P;
    fn next(&mut self) -> Option<Self::Item> { self.chunks.next().map(|items| P::write(items)) }
    fn fold<B, F: FnMut(B, Self::Item) -> B>(mut self, init: B, mut f: F) -> B {
        let mut acc = init;
        let _ = self.next();
        while let Some(item) = self.next() { acc = f(acc, item); }
        acc
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct Pair(pub u8, pub u8);
impl Pair {
    pub fn inc(&mut self) { self.0 = self.0.wrapping_add(1); }
}
impl Pix for Pair {
    type Sub = u8;
    const WIDTH: u8 = 2;
    fn inc(&mut self) { Pair::inc(self); }
    fn write(items: &mut [u8]) -> &mut Self {
        assert!(items.len() == 2);
        unsafe { &mut *(items.as_mut_ptr() as *mut Pair) }
    }
}
pub struct Store<P: Pix> {
    pub data: Vec<P::Sub>,
}
impl<P: Pix> Store<P> {
    pub fn pixels_mut(&mut self) -> Px<'_, P> {
        Px { chunks: self.data.chunks_exact_mut(P::WIDTH as usize) }
    }
    pub fn pixels_override_for_each(&mut self) -> PxForEach<'_, P> {
        PxForEach { chunks: self.data.chunks_exact_mut(P::WIDTH as usize) }
    }
    pub fn pixels_override_fold(&mut self) -> PxFold<'_, P> {
        PxFold { chunks: self.data.chunks_exact_mut(P::WIDTH as usize) }
    }
}

pub struct EnumPx<'a, P: Pix> {
    pixels: Px<'a, P>,
    x: u32,
    y: u32,
    width: u32,
}
impl<'a, P: Pix + 'a> Iterator for EnumPx<'a, P> {
    type Item = (u32, u32, &'a mut P);
    fn next(&mut self) -> Option<Self::Item> {
        if self.x >= self.width {
            self.x = 0;
            self.y += 1;
        }
        let x = self.x;
        let y = self.y;
        self.x += 1;
        self.pixels.next().map(|pixel| (x, y, pixel))
    }
}
pub struct EarlyPixel<'a, P: Pix> {
    pixels: Px<'a, P>,
    x: u32,
    y: u32,
    width: u32,
}
impl<'a, P: Pix + 'a> Iterator for EarlyPixel<'a, P> {
    type Item = (u32, u32, &'a mut P);
    fn next(&mut self) -> Option<Self::Item> {
        let pixel = self.pixels.next();
        if self.x >= self.width {
            self.x = 0;
            self.y += 1;
        }
        let x = self.x;
        let y = self.y;
        self.x += 1;
        pixel.map(|p| (x, y, p))
    }
}
pub struct EnumPxForEach<'a, P: Pix> {
    pixels: Px<'a, P>,
    x: u32,
    y: u32,
    width: u32,
}
impl<'a, P: Pix + 'a> Iterator for EnumPxForEach<'a, P> {
    type Item = (u32, u32, &'a mut P);
    fn next(&mut self) -> Option<Self::Item> {
        if self.x >= self.width {
            self.x = 0;
            self.y += 1;
        }
        let x = self.x;
        let y = self.y;
        self.x += 1;
        self.pixels.next().map(|pixel| (x, y, pixel))
    }
    fn for_each<F: FnMut(Self::Item)>(self, mut f: F) {
        let mut this = self;
        let _ = this.next();
        while let Some(item) = this.next() { f(item); }
    }
}
pub struct EnumPxFold<'a, P: Pix> {
    pixels: Px<'a, P>,
    x: u32,
    y: u32,
    width: u32,
}
impl<'a, P: Pix + 'a> Iterator for EnumPxFold<'a, P> {
    type Item = (u32, u32, &'a mut P);
    fn next(&mut self) -> Option<Self::Item> {
        if self.x >= self.width {
            self.x = 0;
            self.y += 1;
        }
        let x = self.x;
        let y = self.y;
        self.x += 1;
        self.pixels.next().map(|pixel| (x, y, pixel))
    }
    fn fold<B, F: FnMut(B, Self::Item) -> B>(mut self, init: B, mut f: F) -> B {
        let mut acc = init;
        let _ = self.next();
        while let Some(item) = self.next() { acc = f(acc, item); }
        acc
    }
}
pub struct EnumStore<P: Pix> {
    pub data: Vec<P::Sub>,
    pub x: u32,
    pub y: u32,
    pub width: u32,
}
impl<P: Pix> EnumStore<P> {
    pub fn pixels_mut(&mut self) -> Px<'_, P> {
        Px { chunks: self.data.chunks_exact_mut(P::WIDTH as usize) }
    }
    pub fn enum_pixels_mut(&mut self) -> EnumPx<'_, P> {
        let x = self.x;
        let y = self.y;
        let width = self.width;
        EnumPx { pixels: self.pixels_mut(), x, y, width }
    }
    pub fn early_pixel(&mut self) -> EarlyPixel<'_, P> {
        let x = self.x;
        let y = self.y;
        let width = self.width;
        EarlyPixel { pixels: self.pixels_mut(), x, y, width }
    }
    pub fn enum_override_for_each(&mut self) -> EnumPxForEach<'_, P> {
        let x = self.x;
        let y = self.y;
        let width = self.width;
        EnumPxForEach { pixels: self.pixels_mut(), x, y, width }
    }
    pub fn enum_override_fold(&mut self) -> EnumPxFold<'_, P> {
        let x = self.x;
        let y = self.y;
        let width = self.width;
        EnumPxFold { pixels: self.pixels_mut(), x, y, width }
    }
}

#[repr(C)]
#[derive(Copy, Clone)]
pub struct RefPix {
    pub word: u64,
    pub reference: &'static u8,
}
impl Pix for RefPix {
    type Sub = u64;
    const WIDTH: u8 = 2;
    fn inc(&mut self) {}
    fn write(items: &mut [u64]) -> &mut Self {
        assert!(items.len() == 2);
        unsafe { &mut *(items.as_mut_ptr() as *mut Self) }
    }
}
'''

MPF_APP_RS = r'''
use dep::{EnumStore, Pair, Pix, Store};

pub fn map<P: Pix<Sub = u8>, F: FnMut(P) -> P>(store: &mut Store<P>, mut f: F) {
    store.pixels_mut().for_each(|pixel| *pixel = f(*pixel));
}
pub fn map_caller<P: Pix<Sub = u8>, F: FnMut(P) -> P>(store: &mut Store<P>, f: F) {
    map(store, f);
}

pub fn map_enum<P: Pix<Sub = u8>, F: FnMut(u32, u32, P) -> P>(store: &mut EnumStore<P>, mut f: F) {
    store.enum_pixels_mut().for_each(|(x, y, pixel)| *pixel = f(x, y, *pixel));
}
pub fn map_early<P: Pix<Sub = u8>, F: FnMut(u32, u32, P) -> P>(store: &mut EnumStore<P>, mut f: F) {
    store.early_pixel().for_each(|(x, y, pixel)| *pixel = f(x, y, *pixel));
}
pub fn map_enum_caller<P: Pix<Sub = u8>, F: FnMut(u32, u32, P) -> P>(store: &mut EnumStore<P>, f: F) {
    map_enum(store, f);
}
pub fn map_enum_outer<P: Pix<Sub = u8>, F: FnMut(u32, u32, P) -> P>(store: &mut EnumStore<P>, f: F) {
    map_enum_caller(store, f);
}

pub fn loop_enum<P: Pix<Sub = u8>, F: FnMut(u32, u32) -> P>(store: &mut EnumStore<P>, mut f: F) {
    for (x, y, pixel) in store.enum_pixels_mut() {
        *pixel = f(x, y);
    }
}

pub fn loop_enum_owned<P: Pix<Sub = u8>, F: FnMut(u32, u32) -> P>(mut store: EnumStore<P>, mut f: F) -> EnumStore<P> {
    for (x, y, pixel) in store.enum_pixels_mut() {
        *pixel = f(x, y);
    }
    store
}

pub struct DirectPx<'a, P: Pix> {
    pixels: std::slice::IterMut<'a, P>,
    x: u32,
    y: u32,
    width: u32,
}
impl<'a, P: Pix + 'a> Iterator for DirectPx<'a, P> {
    type Item = (u32, u32, &'a mut P);
    fn next(&mut self) -> Option<Self::Item> {
        if self.x >= self.width {
            self.x = 0;
            self.y += 1;
        }
        let x = self.x;
        let y = self.y;
        self.x += 1;
        self.pixels.next().map(|pixel| (x, y, pixel))
    }
}
pub struct DirectStore<P: Pix> {
    pub data: Vec<P::Sub>,
    pub len: usize,
    pub width: u32,
}
impl<P: Pix> DirectStore<P> {
    fn pixel_slice_mut(&mut self) -> &mut [P] {
        let len = self.len;
        P::write_slice(&mut self.data[..len])
    }
    pub fn direct_pixels_mut(&mut self) -> DirectPx<'_, P> {
        let width = self.width;
        DirectPx { pixels: self.pixel_slice_mut().iter_mut(), x: 0, y: 0, width }
    }
}
pub fn fill_direct<P: Pix<Sub = S>, S: Copy>(mut store: DirectStore<P>, value: P) -> DirectStore<P> {
    store.pixel_slice_mut().fill(value);
    store
}
pub fn fill_caller<P: Pix<Sub = S>, S: Copy>(store: DirectStore<P>, value: P) -> DirectStore<P> {
    fill_direct(store, value)
}
pub fn fill_outer<P: Pix<Sub = S>, S: Copy>(store: DirectStore<P>, value: P) -> DirectStore<P> {
    fill_caller(store, value)
}
pub fn fill_order<P: Pix<Sub = S>, S: Copy, F: FnMut() -> P>(store: &mut DirectStore<P>, mut get: F) {
    store.pixel_slice_mut().fill(get());
}
pub fn fill_concrete(store: DirectStore<u16>) -> DirectStore<u16> {
    fill_outer(store, 513u16)
}
pub fn fill_effectful(store: DirectStore<u8>) -> DirectStore<u8> {
    fill_outer(store, 27u8)
}
pub fn loop_direct<P: Pix<Sub = u8>, F: FnMut(u32, u32) -> P>(mut store: DirectStore<P>, mut f: F) -> DirectStore<P> {
    for (x, y, pixel) in store.direct_pixels_mut() {
        *pixel = f(x, y);
    }
    store
}

pub fn loop_direct_locals<P: Pix<Sub = u8>, F: FnMut(u32, u32) -> P>(mut store: DirectStore<P>, mut f: F) -> DirectStore<P> {
    for (x, y, pixel) in store.direct_pixels_mut() {
        let mut coords = [x, y];
        let first = coords[0];
        coords[0] = coords[1] + 3;
        coords[1] = first + 1;
        let result = f(coords[0], coords[1]);
        *pixel = result;
    }
    store
}
pub fn loop_direct_writes<P: Pix<Sub = u8>>(store: &mut DirectStore<P>, value: P) {
    for (_x, _y, pixel) in store.direct_pixels_mut() {
        *pixel = value;
        *pixel = value;
    }
}
pub fn loop_direct_capture<P: Pix<Sub = u8>>(store: &mut DirectStore<P>, value: P) {
    for (_x, _y, pixel) in store.direct_pixels_mut() {
        let _ = (|| *pixel = value)();
        *pixel = value;
    }
}
pub fn loop_direct_control<P: Pix<Sub = u8>>(store: &mut DirectStore<P>, value: P) {
    for (x, _y, pixel) in store.direct_pixels_mut() {
        let selected = if x == 0 { continue } else { value };
        *pixel = selected;
    }
}

pub fn loop_direct_borrowed<P: Pix<Sub = u8>, F: FnMut(u32, u32) -> P>(store: &mut DirectStore<P>, mut f: F) {
    for (x, y, pixel) in store.direct_pixels_mut() {
        *pixel = f(x, y);
    }
}
pub fn loop_direct_caller<P: Pix<Sub = u8>, F: FnMut(u32, u32) -> P>(store: DirectStore<P>, f: F) -> DirectStore<P> {
    loop_direct(store, f)
}
pub fn loop_direct_outer<P: Pix<Sub = u8>, F: FnMut(u32, u32) -> P>(store: DirectStore<P>, f: F) -> DirectStore<P> {
    loop_direct_caller(store, f)
}
pub fn map_enum_override_for_each(store: &mut EnumStore<u8>) {
    store.enum_override_for_each().for_each(|(_, _, pixel)| *pixel = 9);
}
pub fn map_enum_override_fold(store: &mut EnumStore<u8>) {
    store.enum_override_fold().for_each(|(_, _, pixel)| *pixel = 9);
}
pub fn map_enum_callback_return(store: &mut EnumStore<u8>) {
    store.enum_pixels_mut().for_each(|(_, _, pixel)| *pixel = {
        if (*pixel) == 0 { return; }
        *pixel
    });
}
pub fn map_two_writes(store: &mut Store<u8>) {
    store.pixels_mut().for_each(|pixel| {
        *pixel = 1;
        *pixel = 2;
    });
}
pub fn map_override_for_each(store: &mut Store<u8>) {
    store.pixels_override_for_each().for_each(|pixel| *pixel = 9);
}
pub fn map_override_fold(store: &mut Store<u8>) {
    store.pixels_override_fold().for_each(|pixel| *pixel = 9);
}

pub fn map_method_write<P: Pix<Sub = u8>>(store: &mut Store<P>) {
    store.pixels_mut().for_each(|pixel| *pixel = {
        (*pixel).inc();
        *pixel
    });
}
pub fn map_rhs_write(store: &mut Store<u8>) {
    store.pixels_mut().for_each(|pixel| *pixel = {
        let _ = &mut *pixel;
        7
    });
}
pub fn map_field_before_panic(store: &mut Store<Pair>, stop: bool) {
    store.pixels_mut().for_each(|pixel| *pixel = {
        (*pixel).0 = 7;
        assert!(!stop);
        *pixel
    });
}
pub fn map_nested_write<P: Pix<Sub = u8>>(store: &mut Store<P>, value: P, stop: bool) {
    store.pixels_mut().for_each(|pixel| *pixel = {
        (0..1).for_each(|_| *pixel = value);
        assert!(!stop);
        *pixel
    });
}
pub fn map_callback_return(store: &mut Store<u8>) {
    store.pixels_mut().for_each(|pixel| *pixel = {
        if (*pixel) == 0 { return; }
        *pixel
    });
}
'''


MPF_ORACLE_RS = r"""
fn print_case(case: usize, data: &[u8]) {
    let mut store = dep::Store::<u8> { data: data.to_vec() };
    let input = store.data.clone();
    let mut count = 0u8;
    app::map(&mut store, |pixel| {
        count = count.wrapping_add(1);
        pixel.wrapping_add(count)
    });
    let input_text = input.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ");
    println!("    let input{case} = Ext_dep__Store<u8, u8> {{ data: [{input_text}] }}");
    println!("    let count{case}: u8 = 0u8");
    println!("    map<u8>(mut input{case}, {{ (p: u8) -> u8 => {{");
    println!("        count{case} = count{case}.wrapping_add(1u8)");
    println!("        p.wrapping_add(count{case})");
    println!("    }}}})");
    println!("    assert count{case} == {}u8", count);
    println!("    assert input{case}.data.len() == {}u64", store.data.len());
    for (index, value) in store.data.iter().enumerate() {
        println!("    assert input{case}.data[{index}] == {value}u8");
    }

    let mut caller_input = dep::Store::<u8> { data: data.to_vec() };
    let mut caller_count = 0u8;
    app::map_caller(&mut caller_input, |pixel| {
        caller_count = caller_count.wrapping_add(1);
        pixel.wrapping_add(caller_count)
    });
    println!("    let caller{case} = Ext_dep__Store<u8, u8> {{ data: [{input_text}] }}");
    println!("    let caller_count{case}: u8 = 0u8");
    println!("    map_caller<u8>(mut caller{case}, {{ (p: u8) -> u8 => {{");
    println!("        caller_count{case} = caller_count{case}.wrapping_add(1u8)");
    println!("        p.wrapping_add(caller_count{case})");
    println!("    }}}})");
    println!("    assert caller_count{case} == {}u8", caller_count);
    println!("    assert caller{case}.data.len() == {}u64", caller_input.data.len());
    for (index, value) in caller_input.data.iter().enumerate() {
        println!("    assert caller{case}.data[{index}] == {value}u8");
    }
}
fn main() {
    println!("namespace baport");
    println!("test \"mutable projection conversion effects\" {{");
    for (case, data) in [
        (0usize, &[][..]),
        (1, &[1u8][..]),
        (2, &[1u8, 2, 3, 255][..]),
    ] {
        print_case(case, data);
    }
    println!("}}");

    let mut panic_store = dep::Store::<u8> { data: vec![1, 99] };
    let mut panic_count = 0u8;
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        app::map(&mut panic_store, |pixel| {
            panic_count = panic_count.wrapping_add(1);
            pixel.wrapping_add(panic_count)
        });
    })).is_err();
    println!("//panic {panicked} {:?} {panic_count}", panic_store.data);
}
"""

MPF_ENUM_ORACLE_RS = r"""
fn enum_literal(data: &[u8], x: u32, y: u32, width: u32) -> String {
    let data_text = data.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ");
    format!("Ext_dep__EnumStore<u8, u8> {{ data: [{data_text}], x: {x}u32, y: {y}u32, width: {width}u32 }}")
}
fn print_enum_assertions(prefix: &str, count: u8, store: &dep::EnumStore<u8>) {
    println!("    assert {prefix}_count == {count}u8");
    println!("    assert {prefix}.data.len() == {}u64", store.data.len());
    for (index, value) in store.data.iter().enumerate() {
        println!("    assert {prefix}.data[{index}] == {value}u8");
    }
}
fn enum_call(function: &str, store: &mut dep::EnumStore<u8>, count: &mut u8) {
    let mut f = |x: u32, y: u32, pixel: u8| {
        *count = count.wrapping_add(1);
        pixel.wrapping_add(x as u8).wrapping_add((y * 10) as u8).wrapping_add(*count)
    };
    match function {
        "map_enum" => app::map_enum(store, &mut f),
        "map_enum_caller" => app::map_enum_caller(store, &mut f),
        _ => app::map_enum_outer(store, &mut f),
    }
}
fn print_enum_case(case: usize, data: &[u8], x: u32, y: u32, width: u32) {
    let literal = enum_literal(data, x, y, width);
    for (suffix, function) in [("direct", "map_enum"), ("caller", "map_enum_caller"), ("outer", "map_enum_outer")] {
        let mut store = dep::EnumStore::<u8> { data: data.to_vec(), x, y, width };
        let mut count = 0u8;
        enum_call(function, &mut store, &mut count);
        let prefix = format!("enum_{suffix}{case}");
        let count_name = format!("{prefix}_count");
        println!("    let {prefix} = {literal}");
        println!("    let {count_name}: u8 = 0u8");
        println!("    {function}<u8>(mut {prefix}, {{ (x: u32, y: u32, p: u8) -> u8 => {{");
        println!("        {count_name} = {count_name}.wrapping_add(1u8)");
        println!("        p.wrapping_add(x.to_u8()).wrapping_add((y * 10u32).to_u8()).wrapping_add({count_name})");
        println!("    }}}})");
        print_enum_assertions(&prefix, count, &store);
    }
}
fn main() {
    println!("namespace baport");
    println!("test \"enumerated mutable projection coordinates and callers\" {{");
    print_enum_case(0, &[], 0, 0, 2);
    print_enum_case(1, &[1, 2, 3, 4, 5, 6], 0, 0, 2);
    print_enum_case(2, &[7, 8, 9, 10, 11, 12, 13], 0, 0, 3);
    print_enum_case(3, &[21, 22, 23, 24], 1, 4, 2);
    println!("}}");
    let mut early = dep::EnumStore::<u8> { data: vec![17], x: 1, y: u32::MAX, width: 1 };
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        app::map_early(&mut early, |_, _, pixel| pixel);
    }));
    assert!(panic.is_err());
    assert_eq!(early.data, [18]);
    for (label, data, x, y, width) in [
        ("empty-row-overflow", &[][..], 0, u32::MAX, 0),
        ("pre-conversion-overflow", &[1u8][..], 1, u32::MAX, 1),
    ] {
        let mut store = dep::EnumStore::<u8> { data: data.to_vec(), x, y, width };
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            app::map_enum(&mut store, |_, _, pixel| pixel);
        })).is_err();
        println!("//enum-panic {label} {panicked} {:?}", store.data);
    }
}
"""


MPF_DIRECT_ORACLE_RS = r"""
#[derive(Copy)]
struct Mark(u8);
impl Clone for Mark {
    fn clone(&self) -> Self { Mark(self.0 + 1) }
    fn clone_from(&mut self, other: &Self) {
        self.0 += other.0;
        assert_ne!(self.0, 100);
    }
}
impl dep::Pix for Mark {
    type Sub = Self;
    const WIDTH: u8 = 1;
    fn inc(&mut self) { self.0 += 1; }
    fn write(items: &mut [Self]) -> &mut Self { &mut items[0] }
    fn write_slice(items: &mut [Self]) -> &mut [Self] { items }
}
fn direct_literal(data: &[u8], width: u32) -> String {
    let data_text = data.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ");
    format!("DirectStore<u8, u8> {{ data: [{data_text}], len: {}u64, width: {width}u32 }}", data.len())
}
fn print_direct_assertions(prefix: &str, count: u8, store: &app::DirectStore<u8>) {
    println!("    assert {prefix}_count == {count}u8");
    println!("    assert {prefix}_out.data.len() == {}u64", store.data.len());
    for (index, value) in store.data.iter().enumerate() {
        println!("    assert {prefix}_out.data[{index}] == {value}u8");
    }
}
fn print_direct_case(case: usize, data: &[u8], width: u32) {
    let literal = direct_literal(data, width);
    let mut input = app::DirectStore::<u8> { data: data.to_vec(), len: data.len(), width };
    let mut calls = 0u8;
    app::fill_order(&mut input, || { calls += 1; calls });
    println!("    let order{case} = {literal}");
    println!("    let calls{case}: u8 = 0u8");
    println!("    fill_order<u8, u8>(mut order{case}, {{ () -> u8 => {{ calls{case} = calls{case} + 1u8; calls{case} }} }})");
    println!("    assert calls{case} == {calls}u8");
    for (index, value) in input.data.iter().enumerate() {
        println!("    assert order{case}.data[{index}] == {value}u8");
    }
    for function in ["fill_direct", "fill_caller", "fill_outer"] {
        let store = app::DirectStore::<u8> { data: data.to_vec(), len: data.len(), width };
        let out = match function {
            "fill_direct" => app::fill_direct(store, 77),
            "fill_caller" => app::fill_caller(store, 77),
            _ => app::fill_outer(store, 77),
        };
        let prefix = format!("{function}{case}");
        println!("    let {prefix} = {literal}");
        println!("    let {prefix}_out = {function}<u8, u8>(move {prefix}, move 77u8)");
        println!("    assert {prefix}_out.data.len() == {}u64", out.data.len());
        for (index, value) in out.data.iter().enumerate() {
            println!("    assert {prefix}_out.data[{index}] == {value}u8");
        }
    }
    for (suffix, function) in [
        ("direct", "loop_direct"), ("locals", "loop_direct_locals"),
        ("caller", "loop_direct_caller"), ("outer", "loop_direct_outer"),
    ] {
        let store = app::DirectStore::<u8> { data: data.to_vec(), len: data.len(), width };
        let mut count = 0u8;
        let mut f = |x: u32, y: u32| {
            count = count.wrapping_add(1);
            (x as u8).wrapping_add((y * 10) as u8).wrapping_add(count)
        };
        let out = match function {
            "loop_direct" => app::loop_direct(store, &mut f),
            "loop_direct_locals" => app::loop_direct_locals(store, &mut f),
            "loop_direct_caller" => app::loop_direct_caller(store, &mut f),
            _ => app::loop_direct_outer(store, &mut f),
        };
        let prefix = format!("direct_{suffix}{case}");
        let count_name = format!("{prefix}_count");
        println!("    let {prefix} = {literal}");
        println!("    let {count_name}: u8 = 0u8");
        println!("    let {prefix}_out = {function}<u8>(move {prefix}, {{ (x: u32, y: u32) -> u8 => {{");
        println!("        {count_name} = {count_name}.wrapping_add(1u8)");
        println!("        x.to_u8().wrapping_add((y * 10u32).to_u8()).wrapping_add({count_name})");
        println!("    }}}})");
        print_direct_assertions(&prefix, count, &out);
    }
}
fn main() {
    println!("namespace baport");
    println!("test \"direct whole slice projection coordinates and callers\" {{");
    print_direct_case(0, &[], 2);
    print_direct_case(1, &[9], 2);
    print_direct_case(2, &[1, 2, 3, 4, 50], 2);
    print_direct_case(3, &[7, 8], 5);
    print_direct_case(4, &[1, 2, 3, 4], 1);
    for len in 0..=3 {
        let input = app::DirectStore::<u16> { data: vec![1, 2, 3], len, width: 3 };
        let out = app::fill_concrete(input);
        println!("    let prefix{len} = DirectStore<u16, u16> {{ data: [1u16, 2u16, 3u16], len: {len}u64, width: 3u32 }}");
        println!("    let result{len} = fill_concrete(move prefix{len})");
        for (index, value) in out.data.iter().enumerate() {
            println!("    assert result{len}.data[{index}] == {value}u16");
        }
    }
    let marked = app::DirectStore::<Mark> { data: vec![Mark(2), Mark(4), Mark(8)], len: 3, width: 3 };
    let filled = app::fill_outer(marked, Mark(5));
    assert_eq!(filled.data.iter().map(|m| m.0).collect::<Vec<_>>(), [7, 9, 5]);
    println!("    let marks = DirectStore<Mark, Mark> {{ data: [Mark {{ n: 2u8 }}, Mark {{ n: 4u8 }}, Mark {{ n: 8u8 }}], len: 3u64, width: 3u32 }}");
    println!("    let filled = fill_outer<Mark, Mark>(move marks, move Mark {{ n: 5u8 }})");
    for (index, value) in filled.data.iter().enumerate() {
        println!("    assert filled.data[{index}].n == {}u8", value.0);
    }
    let mut partial = app::DirectStore::<Mark> { data: vec![Mark(2), Mark(95), Mark(8)], len: 3, width: 3 };
    let mut calls = 0;
    let trapped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        app::fill_order(&mut partial, || { calls += 1; Mark(5) });
    })).is_err();
    assert!(trapped);
    assert_eq!(calls, 1);
    println!("//fill-panic {:?}", partial.data.iter().map(|m| m.0).collect::<Vec<_>>());
    let data = [1u8, 2, 3, 4, 50];
    let mut borrowed = app::DirectStore::<u8> { data: data.to_vec(), len: data.len(), width: 2 };
    let mut borrowed_count = 0u8;
    let mut borrowed_f = |x: u32, y: u32| {
        borrowed_count = borrowed_count.wrapping_add(1);
        (x as u8).wrapping_add((y * 10) as u8).wrapping_add(borrowed_count)
    };
    app::loop_direct_borrowed(&mut borrowed, &mut borrowed_f);
    println!("    let direct_borrowed = {}", direct_literal(&data, 2));
    println!("    let direct_borrowed_count: u8 = 0u8");
    println!("    loop_direct_borrowed<u8>(mut direct_borrowed, {{ (x: u32, y: u32) -> u8 => {{");
    println!("        direct_borrowed_count = direct_borrowed_count.wrapping_add(1u8)");
    println!("        x.to_u8().wrapping_add((y * 10u32).to_u8()).wrapping_add(direct_borrowed_count)");
    println!("    }}}})");
    println!("    assert direct_borrowed_count == {}u8", borrowed_count);
    println!("    assert direct_borrowed.data.len() == {}u64", borrowed.data.len());
    for (index, value) in borrowed.data.iter().enumerate() {
        println!("    assert direct_borrowed.data[{index}] == {value}u8");
    }
    println!("}}");
    let mut conversion_panic = app::DirectStore::<u8> { data: vec![1, 99], len: 2, width: 2 };
    let mut conversion_count = 0u8;
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        app::loop_direct_borrowed(&mut conversion_panic, |_, _| {
            conversion_count = conversion_count.wrapping_add(1);
            7
        });
    })).is_err();
    println!("//direct-conversion-panic {panicked} {:?} {conversion_count}", conversion_panic.data);
}
"""

MPF_WITNESSES = r"""
@derive(Copy)
pub struct Mark { pub n: u8 }
impl BaTrait_dep_Pix<Mark> for Mark {
    fn WIDTH() -> u8 { 1u8 }
}
impl BaCloneFrom_BaSliceView_BaTrait_dep_Pix_write_slice<Mark> for Mark {
    fn clone_from(mut data: [Mark], start: u64, end: u64, at: u64, value: Self) -> () {
        data[start + at].n = data[start + at].n + value.n
        if data[start + at].n == 100u8 {
            assert at == 1u64 && data[0].n == 7u8 && data[2].n == 8u8
            clone_panic()
        }
    }
}
priv fn clone_panic() -> () { assert false }
impl BaSliceView_BaTrait_dep_Pix_write_slice<Mark> for Mark {
    fn prepare(mut data: [Mark], start: u64, end: u64, tag: Option<Self>) -> u64 { end - start }
    fn get(data: [Mark], start: u64, end: u64, at: u64) -> Self { data[start + at] }
    fn put(mut data: [Mark], start: u64, end: u64, at: u64, move value: Self) -> () {
        data[start + at] = value
    }
}
impl BaTrait_dep_Pix<u8> for u8 {
    fn WIDTH() -> u8 { 1u8 }
}
impl BaView_BaTrait_dep_Pix_write<u8> for u8 {
    fn prepare(mut data: [u8], start: u64, end: u64, tag: Option<Self>) -> () {
        assert end <= data.len()
        assert end == start + 1u64
        data[start] = data[start].wrapping_add(1u8)
        assert data[start] != 100u8
    }
    fn get(data: [u8], start: u64, end: u64) -> Self { data[start] }
    fn put(mut data: [u8], start: u64, end: u64, move value: Self) -> () {
        data[start] = value
    }
}
impl BaCloneFrom_BaSliceView_BaTrait_dep_Pix_write_slice<u8> for u8 {
    fn clone_from(mut data: [u8], start: u64, end: u64, at: u64, value: Self) -> () {
        assert at + 2u64 < end - start
        data[start + at] = value
    }
}
impl BaSliceView_BaTrait_dep_Pix_write_slice<u8> for u8 {
    fn prepare(mut data: [u8], start: u64, end: u64, tag: Option<Self>) -> u64 {
        assert end <= data.len()
        if end > start {
            data[end - 1u64] = data[end - 1u64].wrapping_add(1u8)
            assert data[end - 1u64] != 100u8
            end - start - 1u64
        } else {
            0u64
        }
    }
    fn get(data: [u8], start: u64, end: u64, at: u64) -> Self {
        assert at + 1u64 < end - start
        data[start + at]
    }
    fn put(mut data: [u8], start: u64, end: u64, at: u64, move value: Self) -> () {
        assert at + 1u64 < end - start
        data[start + at] = value
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc toolchain")
class MutableProjectedForEach(unittest.TestCase):
    def test_projection_shape_and_negatives(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            dep = root / "dep"
            app = root / "app"
            (dep / "src").mkdir(parents=True)
            (app / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text('''
[package]
name = "dep"
version = "0.1.0"
edition = "2021"
''')
            (dep / "src/lib.rs").write_text(MPF_DEP_RS)
            (app / "Cargo.toml").write_text(f'''
[package]
name = "app"
version = "0.1.0"
edition = "2021"
[dependencies]
dep = {{ path = {json.dumps(str(dep))} }}
''')
            (app / "src/lib.rs").write_text(MPF_APP_RS)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, app / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["map"]["todo"], items["map"]["todo"])
            self.assertIsNone(items["map_caller"]["todo"], items["map_caller"]["todo"])
            self.assertIsNone(items["map_enum"]["todo"], items["map_enum"]["todo"])
            self.assertIn("grid overflow check order", items["map_early"]["todo"])
            self.assertIsNone(items["map_enum_caller"]["todo"], items["map_enum_caller"]["todo"])
            self.assertIsNone(items["map_enum_outer"]["todo"], items["map_enum_outer"]["todo"])
            self.assertIsNone(items["loop_direct"]["todo"], items["loop_direct"]["todo"])
            self.assertIsNone(items["loop_direct_locals"]["todo"], items["loop_direct_locals"]["todo"])
            for name in ("loop_direct_writes", "loop_direct_capture"):
                self.assertEqual(items[name]["todo"], "mutable projection loop prefix", name)
            self.assertEqual(items["loop_direct_control"]["todo"], "mutable projection loop control")
            for name in ("fill_direct", "fill_caller", "fill_outer", "fill_order"):
                self.assertIsNone(items[name]["todo"], items[name]["todo"])
            self.assertIsNone(items["fill_concrete"]["todo"], items["fill_concrete"]["todo"])
            self.assertEqual(
                {f["rust"] for f in report["instances"] if f["rust"].startswith("fill_") and not f["todo"]},
                {"fill_direct", "fill_caller", "fill_outer"},
            )
            self.assertIsNotNone(items["fill_effectful"]["todo"])
            self.assertIsNone(items["loop_direct_borrowed"]["todo"], items["loop_direct_borrowed"]["todo"])
            self.assertIsNone(items["loop_direct_caller"]["todo"], items["loop_direct_caller"]["todo"])
            self.assertIsNone(items["loop_direct_outer"]["todo"], items["loop_direct_outer"]["todo"])
            for name in [
                "map_enum_override_for_each",
                "map_enum_override_fold",
                "map_enum_callback_return",
                "map_two_writes",
                "map_override_for_each",
                "map_override_fold",
                "map_rhs_write",
                "map_field_before_panic",
                "map_nested_write",
                "map_callback_return",
                "map_method_write",
            ]:
                self.assertIsNotNone(items[name]["todo"], name)

            generated = (port / "port.blood").read_text()
            body = generated[generated.index("pub fn map<"):]
            prepare = body.index("BaView_BaTrait_dep_Pix_write.prepare")
            get = body.index("BaView_BaTrait_dep_Pix_write.get")
            callback = body.index("baMutProjectionCurrent = f(baMutProjectionCurrent)")
            put = body.index("BaView_BaTrait_dep_Pix_write.put")
            self.assertLess(prepare, get)
            self.assertLess(get, callback)
            self.assertLess(callback, put)
            self.assertIn("fn get(data: [T], start: u64, end: u64) -> Self", generated)

            (app / "src/main.rs").write_text(MPF_ORACLE_RS)
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=app, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertIn("//panic true [3, 100] 1\n", oracle.stdout)
            (port / "port.blood").write_text(generated + MPF_WITNESSES)
            (port / "mutable_projection_test.blood").write_text(oracle.stdout)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            verdict = json.loads(check.stdout)
            self.assertTrue(verdict["ok"])
            self.assertEqual(verdict["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "mutable_projection_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )

            panic_source = 'namespace baport\ntest "mutable projection conversion panic" {\n    let input = Ext_dep__Store<u8, u8> { data: [1u8, 99u8] }\n    map<u8>(mut input, { (p: u8) -> u8 => { p }})\n}\n'
            (port / "mutable_projection_panic.blood").write_text(panic_source)
            panic = subprocess.run(
                ["blood", "test", "mutable_projection_panic.blood", "--engine", "native", "--db", root / "panic.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            panic_output = panic.stdout + panic.stderr
            self.assertNotEqual(panic.returncode, 0, panic_output)
            self.assertIn("listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", panic_output)

            enum_body = generated[generated.index("pub fn map_enum<"):generated.index("pub fn map_enum_caller<")]
            wrap = enum_body.index("if baMutGridX >= baMutGridWidth")
            snapshot = enum_body.index("let baMutGridXValue")
            increment = enum_body.index("baMutGridX = baMutGridX + 1u32")
            enum_prepare = enum_body.index("BaView_BaTrait_dep_Pix_write.prepare")
            self.assertLess(wrap, snapshot)
            self.assertLess(snapshot, increment)
            self.assertLess(increment, enum_prepare)

            (app / "src/main.rs").write_text(MPF_ENUM_ORACLE_RS)
            enum_oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=app, capture_output=True, text=True)
            self.assertEqual(enum_oracle.returncode, 0, enum_oracle.stdout + enum_oracle.stderr)
            self.assertIn("//enum-panic empty-row-overflow true []\n", enum_oracle.stdout)
            self.assertIn("//enum-panic pre-conversion-overflow true [1]\n", enum_oracle.stdout)
            enum_source = "".join(line for line in enum_oracle.stdout.splitlines(keepends=True) if not line.startswith("//enum-panic"))
            (port / "mutable_projection_enum_test.blood").write_text(enum_source)
            enum_native = subprocess.run(
                ["blood", "test", "mutable_projection_enum_test.blood", "--engine", "native", "--db", root / "enum-native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            enum_output = enum_native.stdout + enum_native.stderr
            self.assertEqual(enum_native.returncode, 0, enum_output[-2500:])
            self.assertIn("ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", enum_output)

            direct_body = generated[generated.index("pub fn loop_direct<"):generated.index("pub fn loop_direct_caller<")]
            fill = generated[generated.index("pub fn fill_order<"):generated.index("pub fn loop_direct<")]
            self.assertLess(fill.index(".prepare("), fill.index("get()"))
            self.assertLess(fill.index("get()"), fill.index(".clone_from("))
            self.assertLess(fill.index(".clone_from("), fill.index(".put("))
            self.assertIn("BaSliceView_BaTrait_dep_Pix_write_slice.prepare", direct_body)
            self.assertIn("baMutProjectionAt", direct_body)
            self.assertNotIn("BaView_BaTrait_dep_Pix_write.prepare", direct_body)
            (app / "src/main.rs").write_text(MPF_DIRECT_ORACLE_RS)
            direct_oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=app, capture_output=True, text=True)
            self.assertEqual(direct_oracle.returncode, 0, direct_oracle.stdout + direct_oracle.stderr)
            (port / "mutable_projection_direct_test.blood").write_text(direct_oracle.stdout)
            direct_native = subprocess.run(
                ["blood", "test", "mutable_projection_direct_test.blood", "--engine", "native", "--db", root / "direct-native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            direct_output = direct_native.stdout + direct_native.stderr
            self.assertEqual(direct_native.returncode, 0, direct_output[-2500:])
            self.assertIn("ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", direct_output)
            self.assertIn("//direct-conversion-panic true [1, 100] 0\n", direct_oracle.stdout)
            self.assertIn("//fill-panic [7, 100, 8]\n", direct_oracle.stdout)
            # Only the dedicated trap after checking the partially written
            # buffer matches a Rust panic inside the second clone_from.
            (port / "fill_panic.blood").write_text("""namespace baport
test "clone_from panic after the second write" {
    let input = DirectStore<Mark, Mark> { data: [Mark { n: 2u8 }, Mark { n: 95u8 }, Mark { n: 8u8 }], len: 3u64, width: 3u32 }
    let calls: u8 = 0u8
    fill_order<Mark, Mark>(mut input, { () -> Mark => {
        calls = calls + 1u8
        assert calls == 1u8
        Mark { n: 5u8 }
    }})
}
""")
            trapped = subprocess.run(
                ["blood", "test", "fill_panic.blood", "--engine", "native", "--db", root / "fill-panic.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = trapped.stdout + trapped.stderr
            self.assertNotEqual(trapped.returncode, 0, output)
            self.assertIn("executed=1 passed=0 failed=1 skipped=0 refused=0", output)
            self.assertIn("blood trap: assertion_failed in baport:baport.clone_panic", output)

            direct_panic_source = 'namespace baport\ntest "direct whole slice conversion panic" {\n    let input = DirectStore<u8, u8> { data: [1u8, 99u8], len: 2u64, width: 2u32 }\n    loop_direct_borrowed<u8>(mut input, { (x: u32, y: u32) -> u8 => { 7u8 }})\n}\n'
            (port / "mutable_projection_direct_panic.blood").write_text(direct_panic_source)
            direct_panic = subprocess.run(
                ["blood", "test", "mutable_projection_direct_panic.blood", "--engine", "native", "--db", root / "direct-panic.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            direct_panic_output = direct_panic.stdout + direct_panic.stderr
            self.assertNotEqual(direct_panic.returncode, 0, direct_panic_output)
            self.assertIn("listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", direct_panic_output)

            enum_panic_source = 'namespace baport\ntest "enumerated mutable final coordinate overflow" {\n    let input = Ext_dep__EnumStore<u8, u8> { data: [], x: 0u32, y: 4294967295u32, width: 0u32 }\n    map_enum<u8>(mut input, { (x: u32, y: u32, p: u8) -> u8 => { p }})\n}\n'
            (port / "mutable_projection_enum_panic.blood").write_text(enum_panic_source)
            enum_panic = subprocess.run(
                ["blood", "test", "mutable_projection_enum_panic.blood", "--engine", "native", "--db", root / "enum-panic.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            enum_panic_output = enum_panic.stdout + enum_panic.stderr
            self.assertNotEqual(enum_panic.returncode, 0, enum_panic_output)
            self.assertIn("listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", enum_panic_output)




    def test_rejected_callback_leaves_no_witness_residue(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            dep = root / "dep"
            app = root / "app"
            (dep / "src").mkdir(parents=True)
            (app / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text('''
[package]
name = "dep"
version = "0.1.0"
edition = "2021"
''')
            (dep / "src/lib.rs").write_text(MPF_DEP_RS)
            (app / "Cargo.toml").write_text(f'''
[package]
name = "app"
version = "0.1.0"
edition = "2021"
[dependencies]
dep = {{ path = {json.dumps(str(dep))} }}
''')
            (app / "src/lib.rs").write_text(r'''
use dep::{EnumStore, Pix, Store};
pub fn map_callback_return(store: &mut Store<u8>) {
    store.pixels_mut().for_each(|pixel| *pixel = {
        if (*pixel) == 0 { return; }
        *pixel
    });
}
pub fn map_enum_callback_return<P: Pix<Sub = u8>>(store: &mut EnumStore<P>) {
    store.enum_pixels_mut().for_each(|(x, y, pixel)| *pixel = {
        return;
    });
}

pub struct LoopPx<'a, P: Pix> {
    pixels: std::slice::IterMut<'a, P>,
    x: u32,
    y: u32,
    width: u32,
}
impl<'a, P: Pix + 'a> Iterator for LoopPx<'a, P> {
    type Item = (u32, u32, &'a mut P);
    fn next(&mut self) -> Option<Self::Item> {
        if self.x >= self.width {
            self.x = 0;
            self.y += 1;
        }
        let x = self.x;
        let y = self.y;
        self.x += 1;
        self.pixels.next().map(|pixel| (x, y, pixel))
    }
}
pub struct LoopStore<P: Pix> {
    data: Vec<P::Sub>,
    len: usize,
    width: u32,
}
impl<P: Pix> LoopStore<P> {
    fn pixel_slice_mut(&mut self) -> &mut [P] {
        let len = self.len;
        P::write_slice(&mut self.data[..len])
    }
    fn loop_pixels_mut(&mut self) -> LoopPx<'_, P> {
        let width = self.width;
        LoopPx { pixels: self.pixel_slice_mut().iter_mut(), x: 0, y: 0, width }
    }
}
pub fn loop_slice_callback_return<P: Pix<Sub = u8>>(store: &mut LoopStore<P>) {
    for (x, y, pixel) in store.loop_pixels_mut() {
        *pixel = (|| *pixel)();
    }
}
pub fn fill_unsupported<P: Pix<Sub = u8>>(store: &mut LoopStore<P>, value: P) {
    store.pixel_slice_mut().fill((|| value)());
}
''')
            port = root / "port"
            translated = subprocess.run(
                [*CLI, app / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["map_callback_return"]["todo"], "early return from iterator closure")
            self.assertEqual(items["map_enum_callback_return"]["todo"], "early return from iterator closure")
            self.assertEqual(items["loop_slice_callback_return"]["todo"], "mutable projection captured by nested callback")
            self.assertIsNotNone(items["fill_unsupported"]["todo"])
            generated = (port / "port.blood").read_text()
            self.assertNotIn("BaCloneFrom_", generated)
            self.assertNotIn("BaView_BaTrait_dep_Pix_write", generated)
            self.assertNotIn("BaSliceView_BaTrait_dep_Pix_write_slice", generated)
            self.assertNotIn("std.Storable", "\n".join(line for line in generated.splitlines() if line.startswith(("pub fn map_", "pub fn loop_", "pub fn fill_"))))


    def test_non_storable_projection_stays_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            dep = root / "dep"
            app = root / "app"
            (dep / "src").mkdir(parents=True)
            (app / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text('''
[package]
name = "dep"
version = "0.1.0"
edition = "2021"
''')
            (dep / "src/lib.rs").write_text(MPF_DEP_RS)
            (app / "Cargo.toml").write_text(f'''
[package]
name = "app"
version = "0.1.0"
edition = "2021"
[dependencies]
dep = {{ path = {json.dumps(str(dep))} }}
''')
            (app / "src/lib.rs").write_text(r'''
use dep::{RefPix, Store};
pub fn map_ref_target(store: &mut Store<RefPix>) {
    store.pixels_mut().for_each(|pixel| *pixel = *pixel);
}
''')
            port = root / "port"
            translated = subprocess.run(
                [*CLI, app / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNotNone(items["map_ref_target"]["todo"])
            generated = (port / "port.blood").read_text()
            self.assertNotIn("BaView_BaTrait_dep_Pix_write", generated)
            self.assertNotIn("std.Storable", generated)


DEP_RS = r'''
pub trait Pix: Copy {
    type Sub: Copy;
    const WIDTH: u8;
    fn read(items: &[Self::Sub]) -> &Self;
    fn first(&self) -> Self::Sub;
}
impl Pix for u8 {
    type Sub = u8;
    const WIDTH: u8 = 1;
    fn read(items: &[u8]) -> &Self { &items[0] }
    fn first(&self) -> u8 { *self }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct Pair(pub u8, pub u8);
impl Pix for Pair {
    type Sub = u8;
    const WIDTH: u8 = 2;
    fn read(items: &[u8]) -> &Self {
        assert!(items.len() == 2);
        assert!(items[0] != 99);
        unsafe { &*(items.as_ptr() as *const Pair) }
    }
    fn first(&self) -> u8 { self.0 }
}
pub struct Px<'a, P: Pix> {
    chunks: std::slice::ChunksExact<'a, P::Sub>,
}
impl<'a, P: Pix + 'a> Iterator for Px<'a, P> {
    type Item = &'a P;
    fn next(&mut self) -> Option<Self::Item> {
        self.chunks.next().map(|v| P::read(v))
    }
}
pub struct En<'a, P: Pix> {
    pixels: Px<'a, P>,
    x: u32,
    y: u32,
    width: u32,
}
impl<'a, P: Pix + 'a> Iterator for En<'a, P> {
    type Item = (u32, u32, &'a P);
    fn next(&mut self) -> Option<Self::Item> {
        if self.x >= self.width {
            self.x = 0;
            self.y += 1;
        }
        let (x, y) = (self.x, self.y);
        self.x += 1;
        self.pixels.next().map(|p| (x, y, p))
    }
}
pub struct EnSwap<'a, P: Pix> {
    pixels: Px<'a, P>, x: u32, y: u32, width: u32,
}
impl<'a, P: Pix + 'a> Iterator for EnSwap<'a, P> {
    type Item = (u32, u32, &'a P);
    fn next(&mut self) -> Option<Self::Item> {
        if self.x >= self.width { self.x = 0; self.y += 1; }
        let (x, y) = (self.x, self.y);
        self.x += 1;
        self.pixels.next().map(|p| (y, x, p))
    }
}
pub struct EnDouble<'a, P: Pix> {
    pixels: Px<'a, P>, x: u32, y: u32, width: u32,
}
impl<'a, P: Pix + 'a> Iterator for EnDouble<'a, P> {
    type Item = (u32, u32, &'a P);
    fn next(&mut self) -> Option<Self::Item> {
        if self.x >= self.width { self.x = 0; self.y += 1; }
        let (x, y) = (self.x, self.y);
        self.x += 1;
        let _ = self.pixels.next();
        self.pixels.next().map(|p| (x, y, p))
    }
}
pub struct EnWriteWidth<'a, P: Pix> {
    pixels: Px<'a, P>, x: u32, y: u32, width: u32,
}
impl<'a, P: Pix + 'a> Iterator for EnWriteWidth<'a, P> {
    type Item = (u32, u32, &'a P);
    fn next(&mut self) -> Option<Self::Item> {
        if self.x >= self.width { self.x = 0; self.y += 1; }
        let (x, y) = (self.x, self.y);
        self.x += 1;
        self.width += 0;
        self.pixels.next().map(|p| (x, y, p))
    }
}
pub struct Store<P: Pix> {
    pub data: Vec<P::Sub>,
    pub width: u32,
    pub height: u32,
}
impl<P: Pix> Store<P> {
    pub fn pixels(&self) -> Px<'_, P> {
        Px { chunks: self.data.chunks_exact(P::WIDTH as usize) }
    }
    pub fn enumerate(&self) -> En<'_, P> {
        En { pixels: self.pixels(), x: 0, y: 0, width: self.width }
    }
    pub fn enumerate_swap(&self) -> EnSwap<'_, P> {
        EnSwap { pixels: self.pixels(), x: 0, y: 0, width: self.width }
    }
    pub fn enumerate_double(&self) -> EnDouble<'_, P> {
        EnDouble { pixels: self.pixels(), x: 0, y: 0, width: self.width }
    }
    pub fn enumerate_write_width(&self) -> EnWriteWidth<'_, P> {
        EnWriteWidth { pixels: self.pixels(), x: 0, y: 0, width: self.width }
    }
}

pub struct En8<'a> {
    pixels: Px<'a, u8>,
    x: u8,
    y: u8,
    width: u8,
}
impl<'a> Iterator for En8<'a> {
    type Item = (u8, u8, &'a u8);
    fn next(&mut self) -> Option<Self::Item> {
        if self.x >= self.width {
            self.x = 0;
            self.y += 1;
        }
        let (x, y) = (self.x, self.y);
        self.x += 1;
        self.pixels.next().map(|p| (x, y, p))
    }
}
pub struct Store8 {
    pub data: Vec<u8>,
    pub width: u8,
    pub y0: u8,
}
impl Store8 {
    pub fn pixels(&self) -> Px<'_, u8> {
        Px { chunks: self.data.chunks_exact(1) }
    }
    pub fn enumerate(&self) -> En8<'_> {
        En8 { pixels: self.pixels(), x: 0, y: self.y0, width: self.width }
    }
}
'''

APP_RS = r'''
use dep::{Pix, Store};

pub fn scan<P: Pix<Sub = u8>>(store: &Store<P>, out: &mut Vec<(u32, u32, u8)>) {
    for (x, y, pixel) in store.enumerate() {
        out.push((x, y, pixel.first()));
    }
}
pub fn scan_u8(store: &Store<u8>, out: &mut Vec<(u32, u32, u8)>) {
    scan(store, out)
}
pub fn scan_u8_outer(store: &Store<u8>, out: &mut Vec<(u32, u32, u8)>) {
    scan_u8(store, out)
}
pub fn filtered<P: Pix<Sub = u8>>(store: &Store<P>, threshold: u8) -> Vec<(u32, u32, u8)> {
    store.enumerate()
        .filter(|&(_, _, p)| p.first() >= threshold)
        .map(|(x, y, p)| (x, y, p.first()))
        .collect()
}
pub fn filtered_u8(store: &Store<u8>, threshold: u8) -> Vec<(u32, u32, u8)> {
    filtered(store, threshold)
}
pub fn filtered_effect<P: Pix<Sub = u8>>(store: &Store<P>, log: &mut Vec<u8>) -> Vec<(u32, u32, u8)> {
    store.enumerate()
        .filter(|&(_, _, p)| {
            log.push(1);
            p.first() != 0
        })
        .map(|(x, y, p)| (x, y, p.first()))
        .collect()
}
pub fn filtered_effect_u8(store: &Store<u8>, log: &mut Vec<u8>) -> Vec<(u32, u32, u8)> {
    filtered_effect(store, log)
}
pub fn filtered_panic<P: Pix<Sub = u8>>(store: &Store<P>) -> Vec<(u32, u32, u8)> {
    store.enumerate()
        .filter(|&(_, _, p)| if p.first() == 9 { panic!("pred") } else { true })
        .map(|(x, y, p)| if p.first() == 8 { panic!("map") } else { (x, y, p.first()) })
        .collect()
}
pub fn filtered_swap(store: &Store<u8>, threshold: u8) -> Vec<(u32, u32, u8)> {
    store.enumerate_swap()
        .filter(|&(_, _, p)| p.first() >= threshold)
        .map(|(x, y, p)| (x, y, p.first()))
        .collect()
}
pub fn scan_swap(store: &Store<u8>, out: &mut Vec<(u32, u32, u8)>) {
    for (x, y, pixel) in store.enumerate_swap() {
        out.push((x, y, pixel.first()));
    }
}
pub fn scan_double(store: &Store<u8>, out: &mut Vec<(u32, u32, u8)>) {
    for (x, y, pixel) in store.enumerate_double() {
        out.push((x, y, pixel.first()));
    }
}
pub fn scan_write_width(store: &Store<u8>, out: &mut Vec<(u32, u32, u8)>) {
    for (x, y, pixel) in store.enumerate_write_width() {
        out.push((x, y, pixel.first()));
    }
}

pub fn scan8(store: &dep::Store8, out: &mut Vec<(u8, u8, u8)>) {
    for (x, y, pixel) in store.enumerate() {
        out.push((x, y, pixel.first()));
    }
}
pub fn scan8_take(store: &dep::Store8, out: &mut Vec<(u8, u8, u8)>) {
    for (x, y, pixel) in store.enumerate().take(1) {
        out.push((x, y, pixel.first()));
    }
}
pub fn scan8_break(store: &dep::Store8, out: &mut Vec<(u8, u8, u8)>) {
    for (x, y, pixel) in store.enumerate() {
        out.push((x, y, pixel.first()));
        break;
    }
}
'''

ORACLE_RS = r'''
use dep::{Pair, Pix, Store};

fn blood_vec(data: &[u8]) -> String {
    data.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}
fn print_out<P: Pix<Sub = u8>>(label: &str, store: &Store<P>) {
    let mut out = Vec::new();
    app::scan(store, &mut out);
    println!("    assert {label}.len() == {}u64", out.len());
    for (index, (x, y, value)) in out.iter().enumerate() {
        println!("    assert {label}[{index}] == ({x}u32, {y}u32, {value}u8)");
    }
}
fn print_u8_case(case: usize, width: u32, height: u32, data: &[u8]) {
    let store: Store<u8> = Store { data: data.to_vec(), width, height };
    println!("    let input{case} = Ext_dep__Store<u8, u8> {{ data: [{}], width: {width}u32, height: {height}u32 }}", blood_vec(data));
    println!("    let direct{case}: Vec<(u32, u32, u8)> = []");
    println!("    scan<u8>(input{case}, mut direct{case})");
    print_out(&format!("direct{case}"), &store);
    println!("    let instanced{case}: Vec<(u32, u32, u8)> = []");
    println!("    scan__u8(input{case}, mut instanced{case})");
    print_out(&format!("instanced{case}"), &store);
    println!("    let caller{case}: Vec<(u32, u32, u8)> = []");
    println!("    scan_u8(input{case}, mut caller{case})");
    print_out(&format!("caller{case}"), &store);
    println!("    let outer{case}: Vec<(u32, u32, u8)> = []");
    println!("    scan_u8_outer(input{case}, mut outer{case})");
    print_out(&format!("outer{case}"), &store);
}
fn print_pair_case(case: usize, width: u32, height: u32, data: &[u8]) {
    let store: Store<Pair> = Store { data: data.to_vec(), width, height };
    println!("    let pair_input{case} = Ext_dep__Store<Pair, u8> {{ data: [{}], width: {width}u32, height: {height}u32 }}", blood_vec(data));
    println!("    let pair_out{case}: Vec<(u32, u32, u8)> = []");
    println!("    scan<Pair>(pair_input{case}, mut pair_out{case})");
    print_out(&format!("pair_out{case}"), &store);
}

fn print_vec(label: &str, values: &[(u32, u32, u8)]) {
    println!("    assert {label}.len() == {}u64", values.len());
    for (index, (x, y, value)) in values.iter().enumerate() {
        println!("    assert {label}[{index}] == ({x}u32, {y}u32, {value}u8)");
    }
}
fn print_filtered_case(case: usize, width: u32, height: u32, threshold: u8, data: &[u8]) {
    let store: Store<u8> = Store { data: data.to_vec(), width, height };
    let expected = app::filtered(&store, threshold);
    println!("    let filter_input{case} = Ext_dep__Store<u8, u8> {{ data: [{}], width: {width}u32, height: {height}u32 }}", blood_vec(data));
    println!("    let filter_direct{case} = filtered<u8>(filter_input{case}, {threshold}u8)");
    print_vec(&format!("filter_direct{case}"), &expected);
    println!("    let filter_instance{case} = filtered__u8(filter_input{case}, {threshold}u8)");
    print_vec(&format!("filter_instance{case}"), &expected);
    println!("    let filter_caller{case} = filtered_u8(filter_input{case}, {threshold}u8)");
    print_vec(&format!("filter_caller{case}"), &expected);
}
fn print_effect_case(case: usize, width: u32, height: u32, data: &[u8]) {
    let store: Store<u8> = Store { data: data.to_vec(), width, height };
    let mut rust_log = Vec::new();
    let expected = app::filtered_effect(&store, &mut rust_log);
    println!("    let effect_input{case} = Ext_dep__Store<u8, u8> {{ data: [{}], width: {width}u32, height: {height}u32 }}", blood_vec(data));
    for flavor in ["direct", "instance", "caller"] {
        println!("    let {flavor}_log{case}: Vec<u8> = []");
        let call = match flavor {
            "direct" => "filtered_effect<u8>",
            "instance" => "filtered_effect__u8",
            _ => "filtered_effect_u8",
        };
        println!("    let {flavor}_out{case} = {call}(effect_input{case}, mut {flavor}_log{case})");
        print_vec(&format!("{flavor}_out{case}"), &expected);
        println!("    assert {flavor}_log{case}.len() == {}u64", rust_log.len());
        for (index, value) in rust_log.iter().enumerate() {
            println!("    assert {flavor}_log{case}[{index}] == {value}u8");
        }
    }
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}enumerated chunk cursor coordinates\u{22} {{");
    for (case, width, height, data) in [
        (0usize, 0u32, 0u32, &[][..]),
        (1, 2, 2, &[5u8, 6, 7, 8, 9][..]),
        (2, 0, 3, &[4u8, 5][..]),
        (3, 1, 4, &[3u8, 1, 4, 1][..]),
        (4, 3, 1, &[8u8, 7, 6, 5][..]),
    ] {
        print_u8_case(case, width, height, data);
    }
    for (case, width, height, data) in [
        (0usize, 2u32, 2u32, &[10u8, 11, 12, 13, 14, 15, 16, 17][..]),
        (1, 0, 1, &[20u8, 21, 22, 23][..]),
        (2, 1, 3, &[30u8, 31, 32, 33, 34, 35][..]),
    ] {
        print_pair_case(case, width, height, data);
    }
    for (case, width, height, threshold, data) in [
        (0usize, 2u32, 2u32, 6u8, &[5u8, 6, 7, 8, 9][..]),
        (1, 0, 3, 5u8, &[4u8, 5][..]),
        (2, 3, 2, 8u8, &[8u8, 7, 9, 2, 10, 1][..]),
        (3, 1, 4, 10u8, &[3u8, 1, 4, 1][..]),
    ] {
        print_filtered_case(case, width, height, threshold, data);
    }
    print_effect_case(0, 2, 2, &[0u8, 3, 0, 4, 5]);
    print_effect_case(1, 0, 2, &[7u8, 8]);
    println!("}}");

    for data in [vec![1u8, 9], vec![1u8, 8]] {
        let store: Store<u8> = Store { data, width: 1, height: 2 };
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            app::filtered_panic(&store)
        })).is_err());
    }

    let mut out = Vec::new();
    let store: Store<Pair> = Store { data: vec![1u8, 2, 99, 4], width: 1, height: 2 };
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        app::scan::<Pair>(&store, &mut out)
    })).is_err());
    assert_eq!(out, vec![(0, 0, 1)]);
    for (len, y0) in [(1usize, 255u8), (256, 0)] {
        let store = dep::Store8 { data: vec![7u8; len], width: 1, y0 };
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut out = Vec::new();
            app::scan8(&store, &mut out);
        })).is_err());
    }
    for len in [1usize, 256] {
        let store = dep::Store8 { data: vec![7u8; len], width: 1, y0: 255 };
        let mut out = Vec::new();
        app::scan8_take(&store, &mut out);
        assert_eq!(out.len(), 1);
        let mut out = Vec::new();
        app::scan8_break(&store, &mut out);
        assert_eq!(out.len(), 1);
    }

}
'''

WITNESSES = r'''
@derive(Copy)
struct Pair { first: u8, second: u8 }
impl BaTrait_dep_Pix<u8> for u8 {
    fn WIDTH() -> u8 { 1u8 }
    fn read(data: [u8]) -> Self {
        assert data.len() == 1
        data[0]
    }
    fn first(value: Self) -> u8 { value }
}
impl BaTrait_dep_Pix<u8> for Pair {
    fn WIDTH() -> u8 { 2u8 }
    fn read(data: [u8]) -> Self {
        assert data.len() == 2
        assert data[0] != 99u8
        Pair { first: data[0], second: data[1] }
    }
    fn first(value: Self) -> u8 { value.first }
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class EnumeratedChunkCursor(unittest.TestCase):
    def test_enumerated_chunk_cursor_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            dep = root / "dep"
            app = root / "app"
            (dep / "src").mkdir(parents=True)
            (app / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text('''[package]
name = "dep"
version = "0.1.0"
edition = "2021"
[workspace]
''')
            (dep / "src/lib.rs").write_text(DEP_RS)
            (app / "Cargo.toml").write_text('''[package]
name = "app"
version = "0.1.0"
edition = "2021"
[workspace]
[dependencies]
dep = { path = "../dep" }
''')
            (app / "src/lib.rs").write_text(APP_RS)
            (app / "src/main.rs").write_text(ORACLE_RS)
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=app, capture_output=True, text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            translated = subprocess.run(
                [*CLI, app / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(functions["scan"]["todo"])
            self.assertIsNone(functions["scan_u8"]["todo"])
            self.assertIsNone(functions["scan_u8_outer"]["todo"])
            self.assertIsNone(functions["filtered"]["todo"])
            self.assertIsNone(functions["filtered_u8"]["todo"])
            self.assertIsNone(functions["filtered_effect"]["todo"])
            self.assertIsNone(functions["filtered_effect_u8"]["todo"])
            self.assertIsNone(functions["filtered_panic"]["todo"])
            self.assertIsNotNone(functions["filtered_swap"]["todo"])
            self.assertIsNotNone(functions["scan_swap"]["todo"])
            self.assertIsNotNone(functions["scan_double"]["todo"])
            self.assertIsNotNone(functions["scan_write_width"]["todo"])
            self.assertIsNone(functions["scan8"]["todo"])
            self.assertIsNone(functions["scan8_take"]["todo"])
            self.assertIsNone(functions["scan8_break"]["todo"])
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIn("scan__u8", instances)
            self.assertIsNone(instances["scan__u8"]["todo"])
            self.assertIn("filtered__u8", instances)
            self.assertIsNone(instances["filtered__u8"]["todo"])
            self.assertIn("filtered_effect__u8", instances)
            self.assertIsNone(instances["filtered_effect__u8"]["todo"])
            generated = (port / "port.blood").read_text()
            self.assertIn("let baGridX: u32 = 0u32", generated)
            self.assertIn("BaTrait_dep_Pix.read<P>(baChunk)", generated)
            function_body = generated[generated.index("pub fn scan<"):]
            conversion = function_body.index("BaTrait_dep_Pix.read<P>(baChunk)")
            increment = function_body.index("baGridX = baGridX + 1u32")
            self.assertLess(increment, conversion)

            blood = generated + WITNESSES
            (port / "port.blood").write_text(blood)
            (port / "enumerated_test.blood").write_text(oracle.stdout)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            verdict = json.loads(check.stdout)
            self.assertTrue(verdict["ok"])
            self.assertEqual(verdict["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "enumerated_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

            (port / "conversion_panic_test.blood").write_text('''namespace baport
test "conversion panic before second body" {
    let input = Ext_dep__Store<Pair, u8> { data: [1u8, 2u8, 99u8, 4u8], width: 1u32, height: 2u32 }
    let out: Vec<(u32, u32, u8)> = []
    scan<Pair>(input, mut out)
}
''')
            trapped = subprocess.run(
                ["blood", "test", "conversion_panic_test.blood", "--engine", "native", "--db", root / "panic.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            panic_output = trapped.stdout + trapped.stderr
            self.assertNotEqual(trapped.returncode, 0, panic_output)
            self.assertIn("blood trap:", panic_output)

            for name, data in [
                ("predicate panic after conversion", "[1u8, 9u8]"),
                ("mapper panic after successful predicate", "[1u8, 8u8]"),
            ]:
                body = (
                    'namespace baport\n'
                    + f'test "{name}" {{\n'
                    + f'    let input = Ext_dep__Store<u8, u8> {{ data: {data}, width: 1u32, height: 2u32 }}\n'
                    + '    let _ = filtered_panic<u8>(input)\n'
                    + '}\n'
                )
                (port / "callback_panic_test.blood").write_text(body)
                trapped = subprocess.run(
                    ["blood", "test", "callback_panic_test.blood", "--engine", "native", "--db", root / ("cb" + str(len(name)) + ".db")],
                    cwd=port, env=env, capture_output=True, text=True,
                )
                callback_output = trapped.stdout + trapped.stderr
                self.assertNotEqual(trapped.returncode, 0, (name, callback_output))
                self.assertIn("blood trap:", callback_output)

            data256 = "[" + ", ".join(["7u8"] * 256) + "]"
            for name, data, y0 in [
                ("final coordinate overflow after one item", "[7u8]", 255),
                ("final coordinate overflow after 256 items", data256, 0),
            ]:
                body = (
                    'namespace baport\n'
                    + f'test "{name}" {{\n'
                    + f'    let input = Ext_dep__Store8 {{ data: {data}, width: 1u8, y0: {y0}u8 }}\n'
                    + '    let out: Vec<(u8, u8, u8)> = []\n'
                    + '    scan8(input, mut out)\n'
                    + '}\n'
                )
                (port / "coordinate_overflow_test.blood").write_text(body)
                trapped = subprocess.run(
                    ["blood", "test", "coordinate_overflow_test.blood", "--engine", "native", "--db", root / ("coord" + str(len(name)) + ".db")],
                    cwd=port, env=env, capture_output=True, text=True,
                )
                coordinate_output = trapped.stdout + trapped.stderr
                self.assertNotEqual(trapped.returncode, 0, (name, coordinate_output))
                self.assertIn("blood trap:", coordinate_output)

            early_body = (
                'namespace baport\n'
                'test "take and break stop before final coordinate overflow" {\n'
                '    let input = Ext_dep__Store8 { data: [7u8], width: 1u8, y0: 255u8 }\n'
                '    let taken: Vec<(u8, u8, u8)> = []\n'
                '    scan8_take(input, mut taken)\n'
                '    assert taken.len() == 1u64\n'
                '    assert taken[0] == (0u8, 255u8, 7u8)\n'
                '    let stopped: Vec<(u8, u8, u8)> = []\n'
                '    scan8_break(input, mut stopped)\n'
                '    assert stopped.len() == 1u64\n'
                '    assert stopped[0] == (0u8, 255u8, 7u8)\n'
                '}\n'
            )
            (port / "coordinate_early_test.blood").write_text(early_body)
            early = subprocess.run(
                ["blood", "test", "coordinate_early_test.blood", "--engine", "native", "--db", root / "early.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            early_output = early.stdout + early.stderr
            self.assertEqual(early.returncode, 0, early_output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", early_output)




if __name__ == "__main__":
    unittest.main()
