import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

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


def run_native_and_check(port, test):
    env = blood_env()
    native = subprocess.run(
        ["blood", "test", "--engine", "native", "--db", port / "native-db", test],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    return native, subprocess.run(
        ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )


STANDALONE = r"""
#[derive(Clone, Copy)]
pub struct Key(pub u64);
impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool { self.0 <= other.0 }
}

#[derive(Clone, Copy)]
pub struct KeyStream { pub index: u64, pub end: u64, pub descending: bool }
impl KeyStream {
    fn value(&self) -> u64 {
        if self.descending { self.end - self.index } else { self.index }
    }
}
impl Iterator for KeyStream {
    type Item = Key;
    fn next(&mut self) -> Option<Key> {
        if self.index >= self.end { None } else {
            let value = self.value();
            self.index += 1;
            Some(Key(value))
        }
    }
}

pub fn all_same<I>(this: &mut I) -> bool
where
    I: Iterator,
    I::Item: PartialEq,
{
    match this.next() {
        None => true,
        Some(first) => this.all(|next| first == next),
    }
}

pub struct Diff<T>(pub Option<[T; 2]>);
pub fn first_value<I>(this: &mut I) -> Result<I::Item, Diff<I::Item>>
where
    I: Iterator,
    I::Item: PartialEq,
{
    let first = this.next().ok_or(Diff(None))?;
    let other = this.find(|next| next != &first);
    if let Some(other) = other {
        Err(Diff(Some([first, other])))
    } else {
        Ok(first)
    }
}

pub fn keys(descending: bool) -> (bool, u64) {
    let mut stream = KeyStream { index: 0, end: 3, descending };
    let same = all_same(&mut stream);
    let after = stream.next().map(|key| key.0).unwrap_or(99);
    (same, after)
}

pub fn value(descending: bool) -> u64 {
    let mut stream = KeyStream { index: 0, end: 3, descending };
    match first_value(&mut stream) {
        Ok(key) => 100 + key.0,
        Err(err) => match err.0 {
            None => 0,
            Some(pair) => pair[0].0 * 10 + pair[1].0,
        },
    }
}

pub fn empty_value() -> u64 {
    let mut stream = KeyStream { index: 0, end: 0, descending: false };
    match first_value(&mut stream) {
        Ok(key) => 100 + key.0,
        Err(err) => match err.0 {
            None => 7,
            Some(pair) => pair[0].0 * 10 + pair[1].0,
        },
    }
}

#[derive(Clone, Copy)]
pub struct VecStream { pub index: u64 }
impl Iterator for VecStream {
    type Item = Vec<u8>;
    fn next(&mut self) -> Option<Vec<u8>> {
        if self.index >= 3 { None } else {
            self.index += 1;
            Some(vec![self.index as u8; self.index as usize])
        }
    }
}
pub fn find_owned<I: Iterator<Item = Vec<u8>>>(this: &mut I) -> Option<Vec<u8>> {
    this.find(|item| item.len() == 2)
}
pub fn affine_hit() -> u64 {
    let mut stream = VecStream { index: 0 };
    match find_owned(&mut stream) {
        Some(item) => item[0] as u64 * 10 + stream.next().map(|rest| rest[0] as u64).unwrap_or(99),
        None => 0,
    }
}

pub fn or_last<I, P>(mut this: I, mut pred: P) -> Option<I::Item>
where
    I: Iterator,
    P: FnMut(&I::Item) -> bool,
{
    let mut prev = None;
    this.find_map(|x| if pred(&x) { Some(x) } else { prev = Some(x); None }).or(prev)
}
pub fn key_or_last(descending: bool, hit: bool) -> u64 {
    let mut stream = KeyStream { index: 0, end: 3, descending };
    match or_last(&mut stream, |key| if hit { key.0 > 0 } else { key.0 > 9 }) {
        Some(key) => key.0,
        None => 99,
    }
}
pub fn vec_or_last(hit: bool) -> u64 {
    let mut stream = VecStream { index: 0 };
    match or_last(&mut stream, |item| hit && item.len() == 2) {
        Some(item) => item[0] as u64,
        None => 99,
    }
}
pub fn observed_cursor(hit: bool) -> u64 {
    let mut stream = VecStream { index: 0 };
    let _item = or_last(&mut stream, |item| hit && item.len() == 2);
    stream.index
}
pub fn repeated_cursor() -> u64 {
    let mut stream = KeyStream { index: 0, end: 3, descending: false };
    let mut total = 0;
    for _ in 0..2 {
        total += or_last(&mut stream, |key| key.0 < 3).unwrap().0;
    }
    total
}

pub struct DropErr<T>(pub Option<T>);
impl<T> Drop for DropErr<T> {
    fn drop(&mut self) {}
}
pub fn dropping_error<I: Iterator>(this: &mut I) -> Result<I::Item, DropErr<I::Item>> {
    this.next().ok_or(DropErr(None))
}
pub struct PayloadErr<T>(pub Option<T>);
pub fn payload_error<I: Iterator>(this: &mut I) -> Result<I::Item, PayloadErr<I::Item>> {
    let first = this.next().ok_or(PayloadErr(None))?;
    this.next().ok_or(PayloadErr(Some(first)))
}
"""

ORACLE_TAIL = r"""
fn main() {
    let forward = keys(false);
    let reverse = keys(true);
    println!("{}:{}:{}:{}:{}:{}", forward.0 as u64, forward.1, reverse.0 as u64, reverse.1, value(false), value(true));
    println!("{}:{}", empty_value(), affine_hit());
    println!("{}:{}:{}:{}", key_or_last(false, true), key_or_last(false, false), vec_or_last(true), vec_or_last(false));
}
"""

TRYFOLD_OVERRIDE = r"""
#![feature(try_trait_v2)]
use std::ops::Try;

pub struct Jump(pub u32);
impl Iterator for Jump {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        self.0 += 1;
        Some(self.0)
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

pub struct Step(pub u32, pub u32);
impl Iterator for Step {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.0 >= self.1 { None } else { self.0 += 1; Some(self.0) }
    }
}

#[derive(Clone, Copy)]
pub struct Shortcut(u32);
impl Iterator for Shortcut {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.0 < 3 {
            self.0 += 1;
            Some(self.0)
        } else {
            None
        }
    }
    fn find_map<B, F>(&mut self, _f: F) -> Option<B>
    where
        F: FnMut(u32) -> Option<B>,
    {
        self.0 = 99;
        None
    }
}

pub fn direct_all<I: Iterator<Item = u32>>(it: &mut I) -> bool {
    it.all(|x| x > 0)
}
pub fn direct_find<I: Iterator<Item = u32>>(it: &mut I) -> Option<u32> {
    it.find(|x| *x > 0)
}
pub fn direct_find_map<I: Iterator<Item = u32>>(it: &mut I) -> Option<u32> {
    it.find_map(|x| if x > 0 { Some(x + 10) } else { None })
}
pub fn direct_owned_find_map<I: Iterator<Item = u32>>(mut it: I) -> Option<u32> {
    it.find_map(|x| if x > 0 { Some(x + 10) } else { None })
}
pub fn use_step() -> (bool, Option<u32>) {
    let mut all = Step(0, 3);
    let mut find = Step(0, 3);
    (direct_all(&mut all), direct_find(&mut find))
}
pub fn jump_all_state() -> (bool, u32) {
    let mut it = Jump(0);
    (direct_all(&mut it), it.0)
}
pub fn jump_find_state() -> (Option<u32>, u32) {
    let mut it = Jump(0);
    (direct_find(&mut it), it.0)
}
pub fn jump_find_map_state() -> (Option<u32>, u32) {
    let mut it = Jump(0);
    (direct_find_map(&mut it), it.0)
}
pub fn jump_owned_find_map_state() -> Option<u32> {
    direct_owned_find_map(Jump(0))
}
pub struct BackJump(pub u32);
impl Iterator for BackJump {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        self.0 += 1;
        Some(self.0)
    }
}
impl DoubleEndedIterator for BackJump {
    fn next_back(&mut self) -> Option<u32> {
        self.0 += 1;
        Some(self.0)
    }
    fn try_rfold<B, F, R>(&mut self, init: B, mut f: F) -> R
    where
        F: FnMut(B, u32) -> R,
        R: Try<Output = B>,
    {
        self.0 += 42;
        f(init, self.0)
    }
}

pub struct BackStep(pub u32, pub u32);
impl Iterator for BackStep {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.0 >= self.1 { None } else { self.0 += 1; Some(self.0) }
    }
}
impl DoubleEndedIterator for BackStep {
    fn next_back(&mut self) -> Option<u32> {
        if self.0 >= self.1 { None } else { self.1 -= 1; Some(self.1) }
    }
}

#[derive(Clone, Copy)]
pub struct BackShortcut(u32);
impl Iterator for BackShortcut {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.0 < 3 { self.0 += 1; Some(self.0) } else { None }
    }
}
impl DoubleEndedIterator for BackShortcut {
    fn next_back(&mut self) -> Option<u32> {
        if self.0 < 3 { self.0 += 1; Some(self.0) } else { None }
    }
    fn rfind<P>(&mut self, _predicate: P) -> Option<u32>
    where
        P: FnMut(&u32) -> bool,
    {
        self.0 = 99;
        None
    }
}

pub struct ChangedBorrow(pub u32);
impl Iterator for ChangedBorrow {
    type Item = u32;
    fn next(&mut self) -> Option<u32> { None }
    fn by_ref(&mut self) -> &mut Self {
        self.0 += 7;
        self
    }
}
impl DoubleEndedIterator for ChangedBorrow {
    fn next_back(&mut self) -> Option<u32> { Some(self.0) }
}

pub fn reverse_map<I: DoubleEndedIterator<Item = u32>>(it: &mut I) -> Option<u32> {
    it.by_ref().rev().find_map(|value| if value > 0 { Some(value) } else { None })
}
pub fn pass_reverse_map<I: DoubleEndedIterator<Item = u32>>(it: &mut I) -> Option<u32> {
    reverse_map(it)
}
pub fn reverse_jump() -> Option<u32> { pass_reverse_map(&mut BackJump(0)) }
pub fn reverse_jump_caller() -> Option<u32> { reverse_jump() }
pub fn reverse_borrow() -> Option<u32> { pass_reverse_map(&mut ChangedBorrow(1)) }
pub fn reverse_borrow_caller() -> Option<u32> { reverse_borrow() }
pub fn reverse_step() -> Option<u32> { pass_reverse_map(&mut BackStep(0, 3)) }

pub fn direct_rfind<I: DoubleEndedIterator<Item = u32>>(it: &mut I) -> Option<u32> {
    it.rfind(|x| *x > 0)
}
pub fn direct_owned_rfind<I: DoubleEndedIterator<Item = u32>>(mut it: I) -> Option<u32> {
    it.rfind(|x| *x > 0)
}
pub fn forward_back<I: DoubleEndedIterator<Item = u32>>(it: &mut I) -> Option<u32> {
    direct_rfind(it)
}
pub fn indirect_jump() -> Option<u32> {
    forward_back(&mut BackJump(0))
}
pub fn indirect_caller() -> Option<u32> { indirect_jump() }
pub fn indirect_shortcut() -> (Option<u32>, u32) {
    let mut it = BackShortcut(0);
    (forward_back(&mut it), it.0)
}
pub fn use_back_step() -> Option<u32> {
    let mut it = BackStep(0, 3);
    direct_rfind(&mut it)
}
pub fn backjump_rfind_state() -> (Option<u32>, u32) {
    let mut it = BackJump(0);
    (direct_rfind(&mut it), it.0)
}
pub fn backjump_owned_rfind_state() -> Option<u32> {
    direct_owned_rfind(BackJump(0))
}
pub fn use_backshortcut_owned() -> Option<u32> {
    direct_owned_rfind(BackShortcut(0))
}

pub fn use_shortcut_owned() -> Option<u32> {
    direct_owned_find_map(Shortcut(0))
}
pub struct Override;
impl Iterator for Override {
    type Item = u32;
    fn next(&mut self) -> Option<u32> { None }
    fn all<F: FnMut(u32) -> bool>(&mut self, _: F) -> bool { false }
    fn find<F: FnMut(&u32) -> bool>(&mut self, _: F) -> Option<u32> { Some(9) }
}
pub fn use_override() -> (bool, Option<u32>) {
    (direct_all(&mut Override), direct_find(&mut Override))
}
pub fn forward_all<I: Iterator<Item = u32>>(it: &mut I) -> bool {
    direct_all(it)
}
pub fn forwarded_override() -> bool {
    forward_all(&mut Override)
}
"""

TRYFOLD_ORACLE_TAIL = r"""
fn main() {
    assert_eq!(use_override(), (false, Some(9)));
    assert!(!forwarded_override());
    assert_eq!(reverse_jump_caller(), Some(42));
    assert_eq!(reverse_borrow_caller(), Some(8));
    assert_eq!(reverse_step(), Some(2));
    assert_eq!(indirect_caller(), Some(42));
    assert_eq!(indirect_shortcut(), (None, 99));
    let mut step = BackStep(0, 3);
    assert_eq!(forward_back(&mut step), Some(2));
    assert_eq!(step.1, 2);
    assert_eq!(forward_back(&mut BackStep(0, 0)), None);
    println!("{:?}:{:?}:{:?}:{:?}:{:?}", use_step(), jump_all_state(), jump_find_state(), jump_find_map_state(), use_shortcut_owned());
    println!("{:?}:{:?}:{:?}:{:?}", use_back_step(), backjump_rfind_state(), backjump_owned_rfind_state(), use_backshortcut_owned());
}
"""

REAL_ORACLE = r"""
use itertools::{Itertools, PeekingNext};

#[derive(Clone, Copy)]
struct Key(u64);
impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool { self.0 <= other.0 }
}
#[derive(Clone, Copy)]
struct KeyStream { index: u64, end: u64, descending: bool }
impl Iterator for KeyStream {
    type Item = Key;
    fn next(&mut self) -> Option<Key> {
        if self.index >= self.end { None } else {
            let value = if self.descending { self.end - self.index } else { self.index };
            self.index += 1;
            Some(Key(value))
        }
    }
}
fn encode(result: Result<Key, itertools::AllEqualValueError<Key>>) -> u64 {
    match result {
        Ok(key) => 100 + key.0,
        Err(err) => match err.0 {
            None => 0,
            Some([a, b]) => a.0 * 10 + b.0,
        },
    }
}
fn main() {
    let mut it = vec![4u32, 7].into_iter();
    assert_eq!(it.peeking_next(|x| *x == 7), None);
    assert_eq!(it.as_slice(), &[4, 7]);
    assert_eq!(it.peeking_next(|x| *x == 4), Some(4));
    assert_eq!(it.as_slice(), &[7]);
    assert_eq!(it.peeking_next(|x| *x == 7), Some(7));
    assert_eq!(it.peeking_next(|_| panic!("empty")), None);
    let mut forward_all = KeyStream { index: 0, end: 3, descending: false };
    let fa = forward_all.all_equal();
    let fa_next = forward_all.next().map(|k| k.0).unwrap_or(99);
    let mut reverse_all = KeyStream { index: 0, end: 3, descending: true };
    let ra = reverse_all.all_equal();
    let ra_next = reverse_all.next().map(|k| k.0).unwrap_or(99);
    let mut forward_value = KeyStream { index: 0, end: 3, descending: false };
    let fv = encode(forward_value.all_equal_value());
    let fv_next = forward_value.next().map(|k| k.0).unwrap_or(99);
    let mut reverse_value = KeyStream { index: 0, end: 3, descending: true };
    let rv = encode(reverse_value.all_equal_value());
    let rv_next = reverse_value.next().map(|k| k.0).unwrap_or(99);
    let mut empty = KeyStream { index: 0, end: 0, descending: false };
    let ev = encode(empty.all_equal_value());
    let hit = KeyStream { index: 0, end: 3, descending: false }.find_or_last(|k| k.0 > 0).map(|k| k.0).unwrap_or(99);
    let miss = KeyStream { index: 0, end: 3, descending: false }.find_or_last(|k| k.0 > 9).map(|k| k.0).unwrap_or(99);
    println!("{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}", fa as u64, fa_next, ra as u64, ra_next, fv, fv_next, rv, rv_next, ev, hit, miss);
}
"""

REAL_WITNESS = r'''
@derive(Copy)
pub struct Key { field0: u64 }

@derive(Copy)
pub struct KeyStream { index: u64, end: u64, descending: bool }

priv fn key_step(mut arg0: KeyStream) -> Option<Key> {
    if arg0.index >= arg0.end {
        Option<Key>.None
    } else {
        let value = if arg0.descending { arg0.end - arg0.index } else { arg0.index }
        arg0.index += 1u64
        Option<Key>.Some(Key { field0: value })
    }
}

impl BaTrait_std_iter_Iterator<Key> for KeyStream {
    fn all_G(mut arg0: Self, arg1: (move Key) -> bool) -> bool { loop { match BaTrait_std_iter_Iterator.next(mut arg0) { .Some(v) => { if !arg1(move v) { return false } }, .None => return true } } }

    fn count(move arg0: Self) -> u64 { arg0.end - arg0.index }
    fn item_clone(arg0: Key) -> Key { arg0 }
    fn item_cmp(arg0: Key, arg1: Key) -> Ext_std__cmp__Ordering {
        if arg0.field0 < arg1.field0 { Ext_std__cmp__Ordering.Less } else if arg0.field0 > arg1.field0 { Ext_std__cmp__Ordering.Greater } else { Ext_std__cmp__Ordering.Equal }
    }
    fn item_eq(arg0: Key, arg1: Key) -> bool { arg0.field0 <= arg1.field0 }
    fn item_ne(arg0: Key, arg1: Key) -> bool { !(arg0.field0 <= arg1.field0) }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<Key> {
        let out: Vec<Key> = []
        while arg0.index < arg0.end {
            let value = if arg0.descending { arg0.end - arg0.index } else { arg0.index }
            arg0.index += 1u64
            out.push(Key { field0: value })
        }
        out
    }
    fn item_lt(arg0: Key, arg1: Key) -> bool { arg0.field0 < arg1.field0 }
    fn last(move arg0: Self) -> Option<Key> {
        if arg0.index >= arg0.end { Option<Key>.None } else { Option<Key>.Some(Key { field0: arg0.end - 1u64 }) }
    }
    fn next(mut arg0: Self) -> Option<Key> { key_step(mut arg0) }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<Key> {
        let advanced = arg0.index.saturating_add(arg1)
        if advanced < arg0.end { arg0.index = advanced } else { arg0.index = arg0.end }
        key_step(mut arg0)
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let n = arg0.end - arg0.index
        (n, Option<u64>.Some(n))
    }
}

impl BaTrait_Itertools<Key> for KeyStream {
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ReborrowedTerminals(unittest.TestCase):
    def translate(self, root, text):
        source = root / "input.rs"
        source.write_text(text)
        port = root / "port"
        translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
        self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
        return port, json.loads((port / "translation.json").read_text())

    def test_all_find_affine_inert_error_and_negative_drop(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(STANDALONE + ORACLE_TAIL)
            oracle_bin = root / "oracle-bin"
            compiled = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle_source, "-o", oracle_bin],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            oracle = subprocess.run([oracle_bin], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertEqual(oracle.stdout.strip().splitlines(), [
                "1:99:0:1:1:103",
                "7:23",
                "1:2:2:3",
            ])

            port, report = self.translate(root, STANDALONE)
            items = {item["name"]: item for item in report["functions"]}
            for name in (
                "all_same", "first_value", "keys", "value", "empty_value",
                "find_owned", "affine_hit", "or_last", "key_or_last", "vec_or_last",
            ):
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["dropping_error"]["todo"], "unsupported item DropErr")
            self.assertEqual(items["payload_error"]["todo"], "non-cloneable or borrowed ok_or")
            for name in ("observed_cursor", "repeated_cursor"):
                self.assertEqual(items[name]["todo"], "borrowed iterator needs writeback", name)

            test = port / "reborrowed_test.blood"
            test.write_text(r'''namespace baport

test "reborrowed all and find terminals" {
    assert all_same__KeyStream(mut KeyStream { index: 0u64, end: 3u64, descending: false }) == true
    assert all_same__KeyStream(mut KeyStream { index: 0u64, end: 3u64, descending: true }) == false
    assert all_same<Key, KeyStream>(mut KeyStream { index: 0u64, end: 3u64, descending: false }) == true
    assert all_same<Key, KeyStream>(mut KeyStream { index: 0u64, end: 3u64, descending: true }) == false
    assert match first_value<Key, KeyStream>(mut KeyStream { index: 0u64, end: 3u64, descending: false }) { .Ok(key) => 100u64 + key.field0, .Err(err) => match err.field0 { .None => 0u64, .Some(pair) => (pair[0].field0 * 10u64) + pair[1].field0 } } == 1u64
    assert match first_value<Key, KeyStream>(mut KeyStream { index: 0u64, end: 3u64, descending: true }) { .Ok(key) => 100u64 + key.field0, .Err(err) => match err.field0 { .None => 0u64, .Some(pair) => (pair[0].field0 * 10u64) + pair[1].field0 } } == 103u64
    assert empty_value() == 7u64
    assert affine_hit() == 23u64
    let forward = keys(false)
    assert forward.0 == true
    assert forward.1 == 99u64
    let reverse = keys(true)
    assert reverse.0 == false
    assert reverse.1 == 1u64
    assert match or_last<Key, KeyStream>(move KeyStream { index: 0u64, end: 3u64, descending: false }, { (x: Key) -> bool => x.field0 > 0u64 }) { .Some(key) => key.field0, .None => 99u64 } == 1u64
    assert match or_last<Key, KeyStream>(move KeyStream { index: 0u64, end: 3u64, descending: false }, { (x: Key) -> bool => x.field0 > 9u64 }) { .Some(key) => key.field0, .None => 99u64 } == 2u64
    assert match or_last<Vec<u8>, VecStream>(move VecStream { index: 0u64 }, { (x: Vec<u8>) -> bool => x.len() == 2u64 }) { .Some(item) => item[0].to_u64(), .None => 99u64 } == 2u64
    assert match or_last<Vec<u8>, VecStream>(move VecStream { index: 0u64 }, { (x: Vec<u8>) -> bool => x.len() == 9u64 }) { .Some(item) => item[0].to_u64(), .None => 99u64 } == 3u64
    assert key_or_last(false, true) == 1u64
    assert key_or_last(false, false) == 2u64
    assert vec_or_last(true) == 2u64
    assert vec_or_last(false) == 3u64
}
''')
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    def test_projected_ne_override_and_blocked_witness(self):
        source = STANDALONE.replace(
            "self.0 <= other.0 }",
            "self.0 <= other.0 }\n    fn ne(&self, other: &Self) -> bool { self.0 == other.0 }",
        ) + "pub fn indirect() -> u64 { key_or_last(false, true) }"
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(source + """
fn main() {
    assert_eq!(value(false), 100);
    assert_eq!(value(true), 103);
    assert_eq!(indirect(), 1);
}
""")
            binary = root / "oracle"
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle, "-o", binary], check=True)
            subprocess.run([binary], check=True)
            port, _ = self.translate(root, source)
            test = port / "comparison_test.blood"
            test.write_text(r'''namespace baport
test "projected ne calls the override" {
    assert match first_value<Key, KeyStream>(mut KeyStream { index: 0u64, end: 3u64, descending: false }) { .Ok(key) => 100u64 + key.field0, .Err(_) => 0u64 } == 100u64
    assert match first_value__KeyStream(mut KeyStream { index: 0u64, end: 3u64, descending: true }) { .Ok(key) => 100u64 + key.field0, .Err(_) => 0u64 } == 103u64
    assert value(false) == 100u64
    assert value(true) == 103u64
    assert indirect() == 1u64
}
''')
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

        with tempfile.TemporaryDirectory() as temporary:
            effect = source.replace("self.0 == other.0", """
                use std::sync::atomic::{AtomicU64, Ordering};
                static N: AtomicU64 = AtomicU64::new(0);
                N.fetch_add(1, Ordering::SeqCst);
                self.0 == other.0
            """)
            port, report = self.translate(Path(temporary), effect)
            items = {row["name"]: row["todo"] for row in report["functions"]}
            self.assertEqual(items["key_or_last"], "concrete trait witness")
            self.assertEqual(items["indirect"], "blocked by key_or_last")
            self.assertIsNone(items["vec_or_last"])
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
                cwd=port, capture_output=True, text=True, env=blood_env(),
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    def test_try_fold_override_rejects_direct_all_and_find(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(TRYFOLD_OVERRIDE + TRYFOLD_ORACLE_TAIL)
            oracle_bin = root / "oracle-bin"
            compiled = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle_source, "-o", oracle_bin],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            oracle = subprocess.run([oracle_bin], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertEqual(
                oracle.stdout.strip().splitlines(),
                [
                    "(true, Some(1)):(true, 42):(Some(42), 42):(Some(52), 42):None",
                    "Some(2):(Some(42), 42):Some(42):None",
                ],
            )

            port, report = self.translate(root, TRYFOLD_OVERRIDE)
            items = {item["name"]: item for item in report["functions"]}
            for name in ("direct_all", "direct_find", "direct_find_map", "direct_owned_find_map", "use_step"):
                self.assertIsNone(items[name]["todo"], name)
            self.assertIn(items["jump_all_state"]["todo"], {"concrete trait witness", "iterator try_fold witness"})
            self.assertIn(items["jump_find_state"]["todo"], {"concrete trait witness", "iterator try_fold witness"})
            self.assertIsNone(items["use_override"]["todo"])
            self.assertIsNone(items["forwarded_override"]["todo"])
            self.assertIn(items["jump_find_map_state"]["todo"], {"concrete trait witness", "iterator try_fold witness"})
            self.assertIn(items["jump_owned_find_map_state"]["todo"], {"concrete trait witness", "iterator try_fold witness"})
            for name in ("direct_rfind", "direct_owned_rfind", "use_back_step", "use_backshortcut_owned"):
                self.assertIsNone(items[name]["todo"], name)
            for name in ("reverse_map", "pass_reverse_map", "reverse_step"):
                self.assertIsNone(items[name]["todo"], name)
            for name in ("reverse_borrow", "reverse_jump"):
                self.assertEqual(items[name]["todo"], "concrete trait witness", name)
                self.assertEqual(items[name + "_caller"]["todo"], "blocked by " + name)
            self.assertIsNone(items["indirect_shortcut"]["todo"])
            self.assertEqual(items["indirect_caller"]["todo"], "blocked by indirect_jump")
            for name in ("backjump_rfind_state", "backjump_owned_rfind_state", "indirect_jump"):
                self.assertIn(items[name]["todo"], {"concrete trait witness", "iterator try_rfold witness"})
            self.assertIsNone(items["use_shortcut_owned"]["todo"])

            test = port / "tryfold_direct_test.blood"
            test.write_text(r"""namespace baport

test "direct reborrowed terminals keep default try_fold witnesses" {
    assert direct_all<Step>(mut Step { field0: 0u32, field1: 3u32 }) == true
    assert direct_find<Step>(mut Step { field0: 0u32, field1: 3u32 }) == Option<u32>.Some(1u32)
    assert direct_find_map<Step>(mut Step { field0: 0u32, field1: 3u32 }) == Option<u32>.Some(11u32)
    assert direct_owned_find_map<Step>(move Step { field0: 0u32, field1: 3u32 }) == Option<u32>.Some(11u32)
    assert direct_owned_find_map__Shortcut(Shortcut { field0: 0u32 }) == Option<u32>.None
    assert use_shortcut_owned() == Option<u32>.None
    assert reverse_map<BackStep>(mut BackStep { field0: 0u32, field1: 3u32 }) == Option<u32>.Some(2u32)
    assert pass_reverse_map<BackStep>(mut BackStep { field0: 0u32, field1: 0u32 }) == Option<u32>.None
    assert reverse_step() == Option<u32>.Some(2u32)
    assert direct_rfind<BackStep>(mut BackStep { field0: 0u32, field1: 3u32 }) == Option<u32>.Some(2u32)
    assert direct_owned_rfind<BackStep>(move BackStep { field0: 0u32, field1: 3u32 }) == Option<u32>.Some(2u32)
    let step = BackStep { field0: 0u32, field1: 3u32 }
    assert forward_back<BackStep>(mut step) == Option<u32>.Some(2u32)
    assert step.field1 == 2u32
    assert forward_back<BackStep>(mut BackStep { field0: 0u32, field1: 0u32 }) == Option<u32>.None
    let shortcut = BackShortcut { field0: 0u32 }
    assert direct_rfind__BackShortcut(mut shortcut) == Option<u32>.None
    assert shortcut.field0 == 99u32
    assert direct_owned_rfind__BackShortcut(BackShortcut { field0: 0u32 }) == Option<u32>.None
    assert forward_back__BackShortcut(mut BackShortcut { field0: 0u32 }) == Option<u32>.None
    let indirect = indirect_shortcut()
    assert indirect.0 == Option<u32>.None
    assert indirect.1 == 99u32
    assert use_back_step() == Option<u32>.Some(2u32)
    assert use_backshortcut_owned() == Option<u32>.None
    assert use_step().0 == true
    assert use_step().1 == Option<u32>.Some(1u32)
    assert direct_all__Override(mut Override {}) == false
    assert direct_find__Override(mut Override {}) == Option<u32>.Some(9u32)
    assert use_override().0 == false
    assert use_override().1 == Option<u32>.Some(9u32)
    assert forward_all<Step>(mut Step { field0: 0u32, field1: 3u32 }) == true
    assert forward_all__Override(mut Override {}) == false
    assert forwarded_override() == false
}
""")
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_all_equal_and_peeking_next_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="all-equal-oracle"\nversion="0.1.0"\nedition="2021"\n'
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
            self.assertEqual(oracle_run.stdout.strip(), "1:99:0:1:1:2:103:99:0:1:2")

            port = root / "port"
            translated = subprocess.run(
                [*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["Itertools::all_equal"]["todo"])
            self.assertIsNone(items["Itertools::all_equal_value"]["todo"])

            test = port / "all_equal_real_test.blood"
            test.write_text(
                "namespace baport\n"
                + REAL_WITNESS
                + r'''
priv fn is_four(x: u32) -> bool { x == 4u32 }
priv fn is_seven(x: u32) -> bool { x == 7u32 }
priv fn unexpected(x: u32) -> bool { assert false }

test "peeking_next consumes only the accepted front element" {
    let it = [4u32, 7u32].to_vec()
    assert std__vec__IntoIter_T__peeking_next<u32>(mut it, is_seven) == Option<u32>.None
    assert it.len() == 2 && it[0] == 4 && it[1] == 7
    assert std__vec__IntoIter_T__peeking_next<u32>(mut it, is_four) == Option<u32>.Some(4u32)
    assert it.len() == 1 && it[0] == 7
    assert std__vec__IntoIter_T__peeking_next<u32>(mut it, is_seven) == Option<u32>.Some(7u32)
    assert it.is_empty()
    assert std__vec__IntoIter_T__peeking_next<u32>(mut it, unexpected) == Option<u32>.None
}

test "real itertools all_equal and all_equal_value" {
    assert all_equal<Key, KeyStream>(mut KeyStream { index: 0u64, end: 3u64, descending: false }) == true
    assert all_equal<Key, KeyStream>(mut KeyStream { index: 0u64, end: 3u64, descending: true }) == false
    assert match all_equal_value<Key, KeyStream>(mut KeyStream { index: 0u64, end: 3u64, descending: false }) { .Ok(key) => 100u64 + key.field0, .Err(err) => match err.field0 { .None => 0u64, .Some(pair) => (pair[0].field0 * 10u64) + pair[1].field0 } } == 1u64
    assert match all_equal_value<Key, KeyStream>(mut KeyStream { index: 0u64, end: 3u64, descending: true }) { .Ok(key) => 100u64 + key.field0, .Err(err) => match err.field0 { .None => 0u64, .Some(pair) => (pair[0].field0 * 10u64) + pair[1].field0 } } == 103u64
    assert match all_equal_value<Key, KeyStream>(mut KeyStream { index: 0u64, end: 0u64, descending: false }) { .Ok(key) => 100u64 + key.field0, .Err(err) => match err.field0 { .None => 0u64, .Some(pair) => (pair[0].field0 * 10u64) + pair[1].field0 } } == 0u64
    let stream = KeyStream { index: 0u64, end: 3u64, descending: false }
    assert all_equal<Key, KeyStream>(mut stream) == true
    assert match key_step(mut stream) { .Some(key) => key.field0, .None => 99u64 } == 99u64
    assert match find_or_last<Key, KeyStream>(move KeyStream { index: 0u64, end: 3u64, descending: false }, { (x: Key) -> bool => x.field0 > 0u64 }) { .Some(key) => key.field0, .None => 99u64 } == 1u64
    assert match find_or_last<Key, KeyStream>(move KeyStream { index: 0u64, end: 3u64, descending: false }, { (x: Key) -> bool => x.field0 > 9u64 }) { .Some(key) => key.field0, .None => 99u64 } == 2u64
}
'''
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=2 executed=2 passed=2 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
