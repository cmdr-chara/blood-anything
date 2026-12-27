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
impl BaIteratorFold<i32, i32> for RangeProbe {
    fn fold(move iter: Self, move init: i32, f: (move i32, move i32) -> i32) -> i32 {
        let acc = init
        while BaTrait_std_iter_Iterator.next(mut iter) is .Some(x) {
            acc = f(move acc, move x)
        }
        acc
    }
}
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
                "pub fn generic_all<I_Item, I: BaTrait_std_iter_Iterator<I_Item>>",
                text,
            )
            self.assertIn(
                "pub fn generic_any<I_Item, I: BaTrait_std_iter_Iterator<I_Item>>",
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


if __name__ == "__main__":
    unittest.main()
