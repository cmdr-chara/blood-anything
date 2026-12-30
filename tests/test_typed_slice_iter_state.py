import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
import re

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]
SKILL = ROOT / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


DEP = r'''
use std::iter::Enumerate;
use std::slice::Iter;

#[derive(Clone, Copy)]
pub struct SmallIndex(u32);
impl SmallIndex {
    pub const fn new_unchecked(index: usize) -> SmallIndex {
        SmallIndex(index as u32)
    }
    pub fn as_usize(&self) -> usize {
        self.0 as usize
    }
}

pub struct PatternSet {
    which: Box<[bool]>,
}
impl PatternSet {
    pub fn new(flags: Vec<bool>) -> PatternSet {
        PatternSet { which: flags.into_boxed_slice() }
    }
    pub fn iter(&self) -> PatternSetIter<'_> {
        PatternSetIter { it: self.which.iter().enumerate() }
    }
}

pub struct PatternSetIter<'a> {
    it: Enumerate<Iter<'a, bool>>,
}
impl<'a> Iterator for PatternSetIter<'a> {
    type Item = SmallIndex;
    fn next(&mut self) -> Option<SmallIndex> {
        while let Some((index, &yes)) = self.it.next() {
            if yes {
                return Some(SmallIndex::new_unchecked(index));
            }
        }
        None
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.it.size_hint()
    }
}
impl<'a> DoubleEndedIterator for PatternSetIter<'a> {
    fn next_back(&mut self) -> Option<SmallIndex> {
        while let Some((index, &yes)) = self.it.next_back() {
            if yes {
                return Some(SmallIndex::new_unchecked(index));
            }
        }
        None
    }
}

use std::sync::Arc;
pub struct OptNames<'a> {
    it: core::slice::Iter<'a, Option<Arc<str>>>,
}
impl<'a> OptNames<'a> {
    pub fn new(values: &'a [Option<Arc<str>>]) -> Self {
        Self { it: values.iter() }
    }
}
impl<'a> Iterator for OptNames<'a> {
    type Item = Option<&'a str>;
    fn next(&mut self) -> Option<Self::Item> {
        self.it.next().map(|x| x.as_deref())
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.it.size_hint()
    }
    fn count(self) -> usize {
        self.it.count()
    }
}


fn apply_bytes(
    input: Vec<u8>,
    mut append: impl FnMut(&u8, &mut Vec<u8>),
    dst: &mut Vec<u8>,
) -> usize {
    let mut index = 0usize;
    while index < input.len() {
        append(&input[index], dst);
        index += 1;
    }
    input.len()
}

pub fn mutate_copy(dst: &mut Vec<u8>, input: Vec<u8>, needle: u8) -> usize {
    let append = |x: &u8, out: &mut Vec<u8>| {
        if *x == needle {
            out.push(*x);
        }
    };
    apply_bytes(input, append, dst)
}

fn apply_input(input: Vec<u8>, mut inspect: impl FnMut(&u8)) -> usize {
    let mut index = 0usize;
    while index < input.len() {
        inspect(&input[index]);
        index += 1;
    }
    input.len()
}

pub fn capture_alias_readonly(target: &mut Vec<u8>, input: Vec<u8>, needle: u8) -> usize {
    let inspect = |x: &u8| {
        if *x == needle && target.len() == usize::MAX {
            unreachable!();
        }
    };
    apply_input(input, inspect) + target.len()
}

pub fn mutate_counting_capture(dst: &mut Vec<u8>, input: Vec<u8>, needle: u8) -> usize {
    let mut seen = 0usize;
    let append = |x: &u8, out: &mut Vec<u8>| {
        seen += 1;
        if *x == needle {
            out.push(*x);
        }
    };
    apply_bytes(input, append, dst) + seen
}

pub fn mutate_noncopy_capture(dst: &mut Vec<u8>, input: Vec<u8>, needle: u8) -> usize {
    let mut seen = String::new();
    let append = |x: &u8, out: &mut Vec<u8>| {
        if *x == needle {
            seen.push('x');
            out.push(*x);
        }
    };
    apply_bytes(input, append, dst) + seen.len()
}

pub fn mutate_reassign_closure(dst: &mut Vec<u8>, input: Vec<u8>, needle: u8, pick: bool) -> usize {
    let mut append = |x: &u8, out: &mut Vec<u8>| {
        if *x == needle {
            out.push(*x);
        }
    };
    if pick {
        append = append;
    }
    apply_bytes(input, append, dst)
}

pub fn mutate_reassign_closure_loop(dst: &mut Vec<u8>, input: Vec<u8>, needle: u8) -> usize {
    let mut append = |x: &u8, out: &mut Vec<u8>| {
        if *x == needle {
            out.push(*x);
        }
    };
    let mut i = 0usize;
    while i < input.len() {
        if i == 1 {
            append = append;
        }
        i += 1;
    }
    apply_bytes(input, append, dst)
}

pub fn mutate_two(first: &mut Vec<u8>, input: Vec<u8>, second: &mut Vec<u8>) -> usize {
    first.push(input[0]);
    second.push(input[0]);
    input.len()
}

pub struct Caps {
    slots: Vec<Option<u32>>,
}
impl Caps {
    pub fn new(slots: Vec<Option<u32>>) -> Caps {
        Caps { slots }
    }
    pub fn get_group(&self, index: usize) -> Option<u32> {
        self.slots.get(index).copied().flatten()
    }
}
pub struct CaptureIter<'a> {
    caps: &'a Caps,
    names: Enumerate<OptNames<'a>>,
}
impl<'a> CaptureIter<'a> {
    pub fn new(caps: &'a Caps, names: OptNames<'a>) -> CaptureIter<'a> {
        CaptureIter { caps, names: names.enumerate() }
    }
}
impl<'a> Iterator for CaptureIter<'a> {
    type Item = Option<u32>;
    fn next(&mut self) -> Option<Option<u32>> {
        let (group_index, _) = self.names.next()?;
        Some(self.caps.get_group(group_index))
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.names.size_hint()
    }
}
'''

APP = r'''
use depiter::{CaptureIter, OptNames, PatternSet, PatternSetIter};
use std::iter::Enumerate;
use std::slice::Iter;

pub struct Borrowed<'a>(PatternSetIter<'a>);

// The return type of Iterator::find projects through the opaque iterator.
// It can stay unresolved even when there are no generic type parameters.
pub fn stream() -> impl Iterator<Item = std::rc::Rc<std::cell::RefCell<i32>>> {
    (1..3).filter_map(|i| Some(std::rc::Rc::new(std::cell::RefCell::new(i))))
}
pub fn found() -> Option<i32> {
    stream().find(|v| *v.borrow() > 0).map(|v| *v.borrow())
}

pub fn make_probe(set: &PatternSet) -> Borrowed<'_> {
    Borrowed(set.iter())
}
pub fn next_probe(it: &mut Borrowed<'_>) -> Option<usize> {
    it.0.next().map(|id| id.as_usize())
}
pub fn size_hint_probe(it: &Borrowed<'_>) -> (usize, Option<usize>) {
    it.0.size_hint()
}
pub fn next_back_probe(it: &mut Borrowed<'_>) -> Option<usize> {
    it.0.next_back().map(|id| id.as_usize())
}

pub struct Names<'r>(OptNames<'r>);
pub fn wrap_names<'r>(inner: OptNames<'r>) -> Names<'r> {
    Names(inner)
}
impl<'r> Iterator for Names<'r> {
    type Item = Option<&'r str>;
    fn next(&mut self) -> Option<Self::Item> {
        self.0.next()
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
    fn count(self) -> usize {
        self.0.count()
    }
}

pub fn capture_next_probe(it: &mut CaptureIter<'_>) -> Option<Option<u32>> {
    it.next()
}
pub fn capture_size_probe(it: &CaptureIter<'_>) -> (usize, Option<usize>) {
    it.size_hint()
}

pub struct Bits {
    which: Vec<bool>,
}
pub struct BitsIter<'a> {
    it: Enumerate<Iter<'a, bool>>,
}
impl Bits {
    pub fn iter(&self) -> BitsIter<'_> {
        BitsIter { it: self.which.iter().enumerate() }
    }
}
impl<'a> Iterator for BitsIter<'a> {
    type Item = usize;
    fn next(&mut self) -> Option<usize> {
        loop {
            let (index, bit) = self.it.next()?;
            if *bit {
                return Some(index);
            }
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.it.size_hint()
    }
}
impl<'a> DoubleEndedIterator for BitsIter<'a> {
    fn next_back(&mut self) -> Option<usize> {
        loop {
            let (index, bit) = self.it.next_back()?;
            if *bit {
                return Some(index);
            }
        }
    }
}


pub fn literal_probe() -> Option<usize> {
    let mut it = [true, false].iter().enumerate();
    match it.next() {
        Some((index, yes)) if *yes => Some(index),
        _ => None,
    }
}
pub fn effect_probe(values: &[bool], calls: &mut usize) -> Option<usize> {
    let mut it = ({ *calls += 1; values }).iter().enumerate();
    match it.next() {
        Some((index, yes)) if *yes => Some(index),
        _ => None,
    }
}

pub fn hint_probe(values: &[bool], calls: &mut usize) -> (usize, Option<usize>) {
    ({ *calls += 1; values }).iter().enumerate().size_hint()
}


pub fn closure_place_probe(dst: &mut Vec<u8>, input: Vec<u8>, needle: u8, calls: &mut usize) -> usize {
    *calls += 1;
    depiter::mutate_copy(dst, input, needle)
}

pub struct OutHolder {
    pub bytes: Vec<u8>,
}
pub fn closure_field_probe(holder: &mut OutHolder, input: Vec<u8>, needle: u8) -> usize {
    depiter::mutate_copy(&mut holder.bytes, input, needle)
}
pub fn counting_capture_probe(dst: &mut Vec<u8>, input: Vec<u8>, needle: u8) -> usize {
    depiter::mutate_counting_capture(dst, input, needle)
}
pub fn two_mutable_probe(first: &mut Vec<u8>, input: Vec<u8>, second: &mut Vec<u8>) -> usize {
    depiter::mutate_two(first, input, second)
}

pub fn noncopy_capture_probe(dst: &mut Vec<u8>, input: Vec<u8>, needle: u8) -> usize {
    depiter::mutate_noncopy_capture(dst, input, needle)
}
pub fn reassign_closure_probe(dst: &mut Vec<u8>, input: Vec<u8>, needle: u8, pick: bool) -> usize {
    depiter::mutate_reassign_closure(dst, input, needle, pick)
}
pub fn reassign_closure_loop_probe(dst: &mut Vec<u8>, input: Vec<u8>, needle: u8) -> usize {
    depiter::mutate_reassign_closure_loop(dst, input, needle)
}
pub fn alias_reassign_probe(first: &mut Vec<u8>, second: &mut Vec<u8>, input: Vec<u8>, pick: bool) -> usize {
    let mut target = first;
    if pick {
        target = second;
    }
    depiter::mutate_copy(target, input, 36)
}
pub fn capture_alias_conditional_probe(first: &mut Vec<u8>, second: &mut Vec<u8>, input: Vec<u8>, pick: bool) -> usize {
    let target = if pick { first } else { second };
    depiter::capture_alias_readonly(target, input, 36)
}
pub fn capture_alias_loop_probe(first: &mut Vec<u8>, second: &mut Vec<u8>, input: Vec<u8>, n: usize) -> usize {
    let mut target = first;
    let mut i = 0usize;
    while i < n {
        if i + 1 == n {
            target = second;
        }
        i += 1;
    }
    depiter::capture_alias_readonly(target, input, 36)
}
pub fn alias_reassign_loop_probe(first: &mut Vec<u8>, second: &mut Vec<u8>, input: Vec<u8>, n: usize) -> usize {
    let mut target = first;
    let mut i = 0usize;
    while i < n {
        if i + 1 == n {
            target = second;
        }
        i += 1;
    }
    depiter::mutate_copy(target, input, 36)
}

pub struct CountingValues {
    which: [bool; 2],
    calls: usize,
}
impl CountingValues {
    pub fn iter(&mut self) -> Iter<'_, bool> {
        self.calls += 1;
        self.which.iter()
    }
}
pub fn counting_probe() -> usize {
    let mut values = CountingValues { which: [true, false], calls: 0 };
    {
        let _it = values.iter();
    }
    values.calls
}

pub struct DropCell(String);
impl Drop for DropCell {
    fn drop(&mut self) {}
}
pub fn drop_iter(values: &[DropCell]) -> Iter<'_, DropCell> {
    values.iter()
}
pub fn wide_iter(values: &[u128]) -> Iter<'_, u128> {
    values.iter()
}
pub fn cell_iter(values: &[std::cell::Cell<bool>]) -> Iter<'_, core::cell::Cell<bool>> {
    values.iter()
}
'''

ORACLE = r'''
use appiter::{capture_next_probe, capture_size_probe, closure_field_probe, closure_place_probe, counting_probe, effect_probe, literal_probe, make_probe, next_probe, next_back_probe, size_hint_probe, wrap_names, Bits, BitsIter, OutHolder};
use depiter::{Caps, CaptureIter, OptNames, PatternSet};
use std::sync::Arc;

fn exercise_bits(mut it: BitsIter<'_>) {
    assert_eq!(it.size_hint(), (3, Some(3)));
    assert_eq!(it.next(), Some(0));
    assert_eq!(it.size_hint(), (2, Some(2)));
    assert_eq!(it.next_back(), Some(2));
    assert_eq!(it.size_hint(), (1, Some(1)));
    assert_eq!(it.next(), None);
    assert_eq!(it.next_back(), None);
}

fn main() {
    let set = PatternSet::new(vec![true, false, true]);
    let mut it = make_probe(&set);
    assert_eq!(size_hint_probe(&it), (3, Some(3)));
    assert_eq!(next_probe(&mut it), Some(0));
    assert_eq!(size_hint_probe(&it), (2, Some(2)));
    assert_eq!(next_back_probe(&mut it), Some(2));
    assert_eq!(size_hint_probe(&it), (1, Some(1)));
    assert_eq!(next_probe(&mut it), None);
    assert_eq!(next_back_probe(&mut it), None);

    let bits = Bits::new_for_oracle(vec![true, false, true]);
    exercise_bits(bits.iter());

    assert_eq!(literal_probe(), Some(0));
    let mut calls = 0usize;
    assert_eq!(effect_probe(&[false, true], &mut calls), None);
    assert_eq!(calls, 1);
    assert_eq!(effect_probe(&[true, false], &mut calls), Some(0));
    assert_eq!(calls, 2);
    assert_eq!(appiter::hint_probe(&[true, false], &mut calls), (2, Some(2)));
    assert_eq!(calls, 3);
    assert_eq!(counting_probe(), 1);
    let mut copied = Vec::new();
    assert_eq!(closure_place_probe(&mut copied, vec![36u8, 35, 36], 36, &mut calls), 3);
    assert_eq!(copied, vec![36u8, 36]);
    assert_eq!(calls, 4);
    let mut holder = OutHolder { bytes: Vec::new() };
    assert_eq!(closure_field_probe(&mut holder, vec![36u8, 35], 36), 2);
    assert_eq!(holder.bytes, vec![36u8]);

    let values = vec![
        None,
        Some(Arc::<str>::from("year")),
        None,
        Some(Arc::<str>::from("day")),
    ];
    let mut names = wrap_names(OptNames::new(&values));
    assert_eq!(names.size_hint(), (4, Some(4)));
    assert_eq!(names.next(), Some(None));
    assert_eq!(names.next(), Some(Some("year")));
    assert_eq!(names.size_hint(), (2, Some(2)));
    assert_eq!(names.next(), Some(None));
    assert_eq!(names.next(), Some(Some("day")));
    assert_eq!(names.next(), None);
    let mut partial = wrap_names(OptNames::new(&values));
    assert_eq!(partial.next(), Some(None));
    assert_eq!(partial.count(), 3);

    let caps = Caps::new(vec![Some(7), None, Some(9), Some(11)]);
    let mut capture = CaptureIter::new(&caps, OptNames::new(&values));
    assert_eq!(capture_size_probe(&capture), (4, Some(4)));
    assert_eq!(capture_next_probe(&mut capture), Some(Some(7)));
    assert_eq!(capture_next_probe(&mut capture), Some(None));
    assert_eq!(capture_size_probe(&capture), (2, Some(2)));
    assert_eq!(capture_next_probe(&mut capture), Some(Some(9)));
    assert_eq!(capture_next_probe(&mut capture), Some(Some(11)));
    assert_eq!(capture_next_probe(&mut capture), None);
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedSliceIterState(unittest.TestCase):
    def test_slice_iter_state_and_external_mutable_mir(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dep = root / "dep"
            app = root / "app"
            (dep / "src").mkdir(parents=True)
            (app / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text(
                '[package]\nname = "depiter"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (dep / "src/lib.rs").write_text(DEP)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "appiter"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\ndepiter = { path = "../dep" }\n'
            )
            app_source = APP.replace(
                'impl Bits {\n    pub fn iter',
                'impl Bits {\n    pub fn new_for_oracle(which: Vec<bool>) -> Bits {\n        Bits { which }\n    }\n    pub fn iter',
            )
            (app / "src/lib.rs").write_text(app_source)
            (app / "src/main.rs").write_text(ORACLE)
            subprocess.run(["cargo", "run", "--quiet"], cwd=app, check=True)

            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            positive = {
                "make_probe",
                "next_probe",
                "size_hint_probe",
                "next_back_probe",
                "Bits_iter",
                "BitsIter__a__next",
                "BitsIter__a__size_hint",
                "BitsIter__a__next_back",
                "literal_probe",
                "effect_probe",
                "hint_probe",
                "counting_probe",
                "closure_place_probe",
                "closure_field_probe",
                "wrap_names",
                "Names__r__next",
                "Names__r__size_hint",
                "Names__r__count",
                "capture_next_probe",
                "capture_size_probe",
            }
            for name in positive:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIsNotNone(items["found"]["todo"])
            self.assertIsNotNone(items["counting_capture_probe"]["todo"])
            self.assertIsNotNone(items["noncopy_capture_probe"]["todo"])
            self.assertIsNotNone(items["reassign_closure_probe"]["todo"])
            self.assertIsNotNone(items["reassign_closure_loop_probe"]["todo"])
            self.assertIsNotNone(items["alias_reassign_probe"]["todo"])
            self.assertIsNotNone(items["alias_reassign_loop_probe"]["todo"])
            self.assertIsNotNone(items["capture_alias_conditional_probe"]["todo"])
            self.assertIsNotNone(items["capture_alias_loop_probe"]["todo"])
            self.assertIsNotNone(items["two_mutable_probe"]["todo"])
            self.assertEqual(items["drop_iter"]["todo"], "slice iterator element DropCell")
            self.assertEqual(items["wide_iter"]["todo"], "slice iterator element u128")
            self.assertEqual(
                items["cell_iter"]["todo"],
                "slice iterator element std::cell::Cell<bool>",
            )
            blood = (port / "port.blood").read_text()
            self.assertIn("(it.field0.it).iter.1.0 += 1", blood)
            self.assertIn("(it.field0.it).iter.1.1 -= 1", blood)

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            (port / "behavior.blood").write_text('''namespace baport

test "external mutable mir iterator state matches rust" {
    let set = Ext_depiter__PatternSet { which: [true, false, true] }
    let it = make_probe(set)
    assert size_hint_probe(it) == (3u64, .Some(3u64))
    assert next_probe(mut it) == .Some(0u64)
    assert size_hint_probe(it) == (2u64, .Some(2u64))
    assert next_back_probe(mut it) == .Some(2u64)
    assert size_hint_probe(it) == (1u64, .Some(1u64))
    assert next_probe(mut it) == .None
    assert next_back_probe(mut it) == .None
}

test "direct enumerate slice iterator state matches rust" {
    let it = Bits_iter(Bits { which: [true, false, true] })
    assert BitsIter__a__size_hint(it) == (3u64, .Some(3u64))
    assert BitsIter__a__next(mut it) == .Some(0u64)
    assert BitsIter__a__size_hint(it) == (2u64, .Some(2u64))
    assert BitsIter__a__next_back(mut it) == .Some(2u64)
    assert BitsIter__a__size_hint(it) == (1u64, .Some(1u64))
    assert BitsIter__a__next(mut it) == .None
    assert BitsIter__a__next_back(mut it) == .None
}

test "slice iterator literals and receiver effects" {
    assert literal_probe() == .Some(0u64)
    let calls = 0u64
    assert effect_probe([false, true], mut calls) == .None
    assert calls == 1u64
    assert effect_probe([true, false], mut calls) == .Some(0u64)
    assert calls == 2u64
    assert hint_probe([true, false], mut calls) == (2u64, Option<u64>.Some(2u64))
    assert calls == 3u64
    assert counting_probe() == 1u64
}

test "closure mutable argument place and receiver effect" {
    let copied: Vec<u8> = []
    let calls = 3u64
    assert closure_place_probe(mut copied, [36, 35, 36], 36, mut calls) == 3u64
    assert copied == [36, 36]
    assert calls == 4u64
    let holder = OutHolder { bytes: [] }
    assert closure_field_probe(mut holder, [36, 35], 36) == 2u64
    assert holder.bytes == [36]
}

test "nested capture iterator state matches rust" {
    let vals: Vec<Option<str>> = [Option<str>.None, Option<str>.Some("year"), Option<str>.None, Option<str>.Some("day")]
    let it = Ext_depiter__CaptureIter { caps: Ext_depiter__Caps { slots: [Option<u32>.Some(7u32), Option<u32>.None, Option<u32>.Some(9u32), Option<u32>.Some(11u32)] }, names: Ext_std__iter__Enumerate<Ext_depiter__OptNames> { iter: Ext_depiter__OptNames { it: (vals, (0u64, 4u64)) }, count: 0u64 } }
    assert capture_size_probe(it) == (4u64, .Some(4u64))
    assert capture_next_probe(mut it) == .Some(.Some(7u32))
    assert capture_next_probe(mut it) == .Some(.None)
    assert capture_size_probe(it) == (2u64, .Some(2u64))
    assert capture_next_probe(mut it) == .Some(.Some(9u32))
    assert capture_next_probe(mut it) == .Some(.Some(11u32))
    assert capture_next_probe(mut it) == .None
}

test "plain slice iterator with option deref closure matches rust" {
    let names = Names { field0: Ext_depiter__OptNames { it: ([Option<str>.None, Option<str>.Some("year"), Option<str>.None, Option<str>.Some("day")], (0u64, 4u64)) } }
    assert Names__r__size_hint(names) == (4u64, .Some(4u64))
    assert Names__r__next(mut names) == .Some(.None)
    assert Names__r__next(mut names) == .Some(.Some("year"))
    assert Names__r__size_hint(names) == (2u64, .Some(2u64))
    assert Names__r__next(mut names) == .Some(.None)
    assert Names__r__next(mut names) == .Some(.Some("day"))
    assert Names__r__next(mut names) == .None
    let rest = Names { field0: Ext_depiter__OptNames { it: ([Option<str>.None, Option<str>.Some("byte")], (1u64, 2u64)) } }
    assert Names__r__count(move rest) == 1u64
}
''')
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            env["BLOOD_DB"] = str(root / "blood-db")
            if os.environ.get("BLOOD_CC"):
                env["BLOOD_CC"] = os.environ["BLOOD_CC"]
            tested = subprocess.run(
                ["blood", "test", "--engine", "native"],
                cwd=port,
                env=env,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertIn("executed=6 passed=6", tested.stdout)


if __name__ == "__main__":
    unittest.main()
