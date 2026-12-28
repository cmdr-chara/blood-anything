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
class SequenceCursors(unittest.TestCase):
    def test_generic_slice_cursor_reads_require_copy(self):
        source = """
use std::slice::Iter;
pub fn show<T: std::fmt::Debug>(c: &Iter<'_, T>) -> String { format!("{c:?}") }
pub fn show_bytes(c: &Iter<'_, u8>) -> String { show(c) }
pub fn read_back<T: Copy>(c: &mut Iter<'_, T>) -> Option<T> {
    c.next_back().copied()
}
pub fn read_front<T: Copy>(c: &mut Iter<'_, T>) -> Option<T> {
    c.next().map(|p| *p)
}
pub fn back_byte(c: &mut Iter<'_, u8>) -> Option<u8> { read_back(c) }
pub fn front_byte(c: &mut Iter<'_, u8>) -> Option<u8> { read_front(c) }
pub fn cloned_back<T: Clone>(c: &mut Iter<'_, T>) -> Option<T> {
    c.next_back().cloned()
}
pub fn generic_snapshot<T: Copy>(c: &[T]) -> Iter<'_, T> { c.iter() }
pub fn snapshot_bytes(c: &[u8]) -> Iter<'_, u8> { generic_snapshot(c) }
pub struct Bucket<T> { pub values: Vec<T> }
pub fn relay<T>(c: &Bucket<T>) -> Iter<'_, T> { c.scan() }
impl<T> Bucket<T> {
    pub fn scan(&self) -> Iter<'_, T> { self.values.iter() }
}
pub fn bytes(c: &Bucket<u8>) -> Iter<'_, u8> { relay(c) }
pub fn outer(c: &Bucket<u8>) -> Iter<'_, u8> { bytes(c) }
pub fn cells(c: &Bucket<std::cell::Cell<u8>>) {
    for v in c.scan() { v.set(99) }
}
pub struct Loud(pub u8);
impl Clone for Loud { fn clone(&self) -> Self { panic!() } }
pub fn loud(c: &Bucket<Loud>) -> Iter<'_, Loud> { c.scan() }
pub fn refs<'a>(c: &'a Bucket<&'a std::cell::Cell<u8>>) -> Iter<'a, &'a std::cell::Cell<u8>> {
    c.scan()
}
pub fn duplicate<'a, T: Copy>(c: &Iter<'a, T>) -> Iter<'a, T> { c.clone() }
pub fn duplicate_bytes<'a>(c: &Iter<'a, u8>) -> Iter<'a, u8> { duplicate(c) }
pub fn cloned_snapshot<T: Clone>(c: &[T]) -> Iter<'_, T> { c.iter() }
pub fn no_copy<'a, T>(c: &mut Iter<'a, T>) -> Option<&'a T> { c.next() }
"""
        oracle = """
fn main() {
    let mut c = snapshot_bytes(&[11u8, 3, 0, 7, 5]);
    let bucket = Bucket { values: vec![11u8, 3, 0, 7, 5] };
    let mut from_vec = outer(&bucket);
    for _ in 0..4 {
        assert_eq!(c.as_slice(), from_vec.as_slice());
        let mut copy = duplicate_bytes(&c);
        let first = front_byte(&mut copy);
        assert_eq!(first, front_byte(&mut duplicate_bytes(&c)));
        println!("{first:?}");
        let pair = [front_byte(&mut c), back_byte(&mut c)];
        assert_eq!(pair, [front_byte(&mut from_vec), back_byte(&mut from_vec)]);
        for value in pair {
            println!("{value:?}");
        }
        println!("{}", show_bytes(&c));
    }
}
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            rust = root / "cursor.rs"
            rust.write_text(source)
            port = root / "port"
            subprocess.run([*CLI, rust, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            blocked = {f["rust"] for f in report["functions"] if f["todo"]}
            self.assertEqual(blocked, {"cloned_back", "cloned_snapshot", "no_copy",
                                       "cells", "loud", "refs"})
            rust.write_text(source + oracle)
            subprocess.run(["rustc", "+" + TOOLCHAIN, rust, "-o", root / "oracle"], check=True)
            expected = subprocess.check_output([root / "oracle"], text=True).splitlines()
            self.assertEqual(len(expected), 16)
            cases = ["namespace baport"]
            for front, back, show, snapshot, duplicate in [
                ("read_front<u8>", "read_back<u8>", "show<u8>", "generic_snapshot<u8>(data[..])", "duplicate<u8>"),
                ("read_front__u8", "read_back__u8", "show__u8", "generic_snapshot__u8(data[..])", "duplicate__u8"),
                ("front_byte", "back_byte", "show_bytes", "snapshot_bytes(data[..])", "duplicate_bytes"),
                *(("front_byte", "back_byte", "show_bytes",
                   f"{call}(Bucket<u8> {{ values: move data }})", "duplicate_bytes")
                  for call in ("Bucket_T__scan<u8>", "Bucket_T__scan__u8", "relay<u8>", "relay__u8",
                               "bytes", "outer")),
            ]:
                cases.extend([
                    f'test "alternating reads from {snapshot}" {{',
                    "    let data: Vec<u8> = [11u8, 3u8, 0u8, 7u8, 5u8]",
                    f"    let c = {snapshot}",
                ])
                for index in range(0, len(expected), 4):
                    cloned, first, last, remaining = expected[index:index + 4]
                    self.assertEqual(first, cloned)
                    cases.append(f"    let copy{index} = {duplicate}(c)")
                    cases.append(f"    assert {front}(mut copy{index}) == Option<u8>.{cloned}")
                    for method, value in [(front, first), (back, last)]:
                        cases.append(f"    assert {method}(mut c) == Option<u8>.{value}")
                    cases.append(f'    assert {show}(c) == "{remaining}"')
                cases.append("    assert c.1.0 == 3u64 && c.1.1 == 3u64\n}")
            (port / "cursor_test.blood").write_text("\n".join(cases))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.check_output(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port, env=env, text=True,
            )
            checked = json.loads(check)
            self.assertTrue(checked["ok"])
            self.assertEqual(checked["diagnostics"], [])
            run = subprocess.check_output(
                ["blood", "test", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, stderr=subprocess.STDOUT, text=True,
            )
            self.assertIn("listed=0 picked=9 executed=9 passed=9 failed=0 skipped=0 refused=0", run)

    def test_exact_chunk_observers_exclude_remainder(self):
        source = """
use std::slice::ChunksExact;
pub fn build<T>(values: &[T], width: usize) -> ChunksExact<'_, T> {
    values.chunks_exact(width)
}
pub fn observe<T>(c: &ChunksExact<T>) -> (usize, (usize, Option<usize>)) {
    (c.len(), c.size_hint())
}
pub fn caller(c: &ChunksExact<u8>) -> (usize, (usize, Option<usize>)) {
    observe(c)
}
pub fn pop<'a, T>(c: &mut ChunksExact<'a, T>) -> Option<&'a [T]> {
    c.next_back()
}
pub fn pop_byte<'a>(c: &mut ChunksExact<'a, u8>) -> Option<&'a [u8]> {
    pop(c)
}
"""
        oracle = """
fn main() {
    let data = [2u8, 8, 7, 5, 3];
    assert!(std::panic::catch_unwind(|| build(&data, 0)).is_err());
    let mut chunks = build(&data, 2);
    for _ in 0..3 {
        let (n, (lo, hi)) = caller(&chunks);
        let next = pop_byte(&mut chunks).unwrap_or_default();
        println!("{n} {lo} {} {} {} {} {}", hi.unwrap(), chunks.remainder()[0],
                 next.len(), next.first().unwrap_or(&0), next.last().unwrap_or(&0));
        assert_eq!(chunks.remainder(), &[3]);
    }
}
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            rust = root / "chunks.rs"
            rust.write_text(source)
            port = root / "port"
            subprocess.run([*CLI, rust, port], check=True, stdout=subprocess.DEVNULL)
            rust.write_text(source + oracle)
            subprocess.run(["rustc", "+" + TOOLCHAIN, rust, "-o", root / "oracle"], check=True)
            rows = subprocess.check_output([root / "oracle"], text=True, stderr=subprocess.PIPE).splitlines()
            self.assertEqual(len(rows), 3)
            cases = ["namespace baport"]
            for step, line in enumerate(rows):
                n, low, high, remainder, size, first, last = line.split()
                pop = ("pop<u8>", "pop__u8", "pop_byte")[step]
                prior = "\n".join(["    assert (pop_byte(mut c) ?? values[..0]).len() == 2u64"] * step)
                contents = ""
                if int(size):
                    contents = f"    assert part[0] == {first}u8 && part[1] == {last}u8"
                cases.append(f"""
test "chunks after {step} backward steps" {{
    let values = [2u8, 8u8, 7u8, 5u8, 3u8]
    let c = build<u8>(values, 2u64)
    assert c.v.len() == 4u64
    assert c.rem.len() == 1u64
    assert c.rem[0] == {remainder}u8
{prior}
    let expected = ({n}u64, ({low}u64, Option<u64>.Some({high}u64)))
    assert observe<u8>(c) == expected
    assert observe__u8(c) == expected
    assert caller(c) == expected
    let part = {pop}(mut c) ?? values[..0]
    assert part.len() == {size}u64
{contents}
    assert c.rem[0] == {remainder}u8
}}
""")
            (port / "chunks_test.blood").write_text("\n".join(cases))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            report = subprocess.check_output(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port, env=env, text=True,
            )
            checked = json.loads(report)
            self.assertTrue(checked["ok"])
            self.assertEqual(checked["diagnostics"], [])
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("picked=3 executed=3 passed=3 failed=0 skipped=0 refused=0", run.stdout + run.stderr)
            negative = port / "zero_test.blood"
            negative.write_text("""namespace baport
test "zero chunk width" {
    let data = [3u8]
    let c = build<u8>(data, 0u64)
    assert c.v.len() == 0u64
}
""")
            trap = subprocess.run(
                ["blood", "test", negative.name, "--engine", "native", "--db", root / "zero.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = trap.stdout + trap.stderr
            self.assertNotEqual(trap.returncode, 0)
            self.assertIn("assertion_failed in baport:baport.build", output, output)
            self.assertIn("picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", output)

    def test_vec_and_slice_cursors_move_remaining_sequence(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "sequences.rs"
            source.write_text(r"""
use std::slice;

pub struct OwnedSeq<T> { iter: std::vec::IntoIter<T> }
impl<T> OwnedSeq<T> {
    fn new(values: Vec<T>) -> Self { OwnedSeq { iter: values.into_iter() } }
    fn next_value(&mut self) -> Option<T> { self.iter.next() }
    fn hint(&self) -> (usize, Option<usize>) { self.iter.size_hint() }
}

pub struct RefSeq<'a> { iter: slice::Iter<'a, u32> }
impl<'a> RefSeq<'a> {
    fn new(values: &'a [u32]) -> Self { RefSeq { iter: values.iter() } }
    fn next_value(&mut self) -> Option<&'a u32> { self.iter.next() }
    fn hint(&self) -> (usize, Option<usize>) { self.iter.size_hint() }
}

pub fn owned(n: u32) -> u32 {
    let mut seq = OwnedSeq::new(vec![n + 1, n + 3, n + 5]);
    let first = seq.next_value().unwrap();
    let hint = seq.hint();
    first + seq.next_value().unwrap() + hint.0 as u32 + hint.1.unwrap() as u32
}

pub fn owned_back(n: u32) -> u32 {
    let mut it = vec![n + 1, n + 2, n + 4].into_iter();
    let first = it.next().unwrap();
    let last = it.next_back().unwrap();
    first + last + it.len() as u32
}

pub fn front<T: Copy>(it: &std::vec::IntoIter<T>) -> Option<T> {
    it.as_slice().first().copied()
}

pub fn remaining(n: u32) -> u32 {
    let mut it = vec![n, n + 1, n + 2].into_iter();
    let before = front(&it).unwrap();
    it.next();
    it.next_back();
    let middle = front(&it).unwrap();
    let last = it.next().unwrap();
    before + middle + last + front(&it).unwrap_or(17)
}

pub fn shared(n: u32) -> u32 {
    let values = vec![n + 2, n + 4, n + 8];
    let mut seq = RefSeq::new(&values);
    let first = *seq.next_value().unwrap();
    let hint = seq.hint();
    first + *seq.next_value().unwrap() + hint.0 as u32 + hint.1.unwrap() as u32 + values.len() as u32
}

pub fn shared_slice_into_iter(n: u32) -> u32 {
    let values = vec![n + 1, n + 7, n + 11];
    let mut it = (&values[..]).into_iter();
    let first = *it.next().unwrap();
    let last = *it.next_back().unwrap();
    first + last + it.len() as u32
}

pub fn copied_tail(xs: &[u32]) -> std::iter::Copied<slice::Iter<'_, u32>> {
    let mut it = xs.iter();
    it.next();
    it.copied()
}

pub fn opaque_tail(xs: &[u32]) -> impl Iterator<Item = u32> + '_ {
    copied_tail(xs)
}

pub fn copied_values(n: u32) -> u32 {
    let values = [0, n, 3, 7];
    let mut it = copied_tail(&values);
    let last = it.next_back().unwrap();
    let first = it.next().unwrap();
    let len = it.len() as u32;
    let middle = it.next().unwrap();
    let mut opaque = opaque_tail(&values);
    let head = opaque.next().unwrap();
    let left = opaque.size_hint().0 as u32;
    first ^ last ^ middle ^ len ^ it.next().unwrap_or(9) ^ head.rotate_left(1) ^ left
}

pub fn generic_owned<T>(values: Vec<T>, marker: u32) -> u32 {
    let mut effects = 0u32;
    let mut it = {
        effects += 1;
        values
    }.into_iter();
    let present = {
        effects += 2;
        it.next().is_some()
    };
    effects + if present { 10 } else { 0 } + it.len() as u32 + marker % 3
}

pub struct ManualClone(pub u32);
impl Clone for ManualClone {
    fn clone(&self) -> Self { ManualClone(self.0) }
}
pub fn manual_clone_slice(values: &[ManualClone]) -> u32 {
    let mut it = values.iter();
    it.next().unwrap().0
}

pub fn cell_slice(n: u32) -> u32 {
    let values = vec![std::cell::Cell::new(n)];
    let mut it = values.iter();
    it.next().unwrap().get()
}

pub struct Dropper(pub u32);
impl Drop for Dropper {
    fn drop(&mut self) {}
}
pub fn drop_slice(values: &[Dropper]) -> u32 {
    let mut it = values.iter();
    it.next().unwrap().0
}
""")
            port = root / "port"
            result = subprocess.run(
                [*CLI, source, port, "--verify"],
                capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_samples"], 192)
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "OwnedSeq_T__new", "OwnedSeq_T__next_value", "OwnedSeq_T__hint",
                "RefSeq__a__new", "RefSeq__a__next_value", "RefSeq__a__hint",
                "owned", "owned_back", "shared", "shared_slice_into_iter", "generic_owned",
                "front", "remaining", "copied_tail", "opaque_tail", "copied_values",
            ]:
                self.assertIsNone(items[name]["todo"], name)
            for name in ["manual_clone_slice", "cell_slice", "drop_slice"]:
                self.assertTrue(items[name]["todo"], name)

            (port / "generic_test.blood").write_text("""namespace baport
test "direct generic sequence cursor" {
    let cursor = [5u32, 8u32].to_vec()
    assert front<u32>(cursor) == Option<u32>.Some(5u32)
    assert front__u32(cursor) == Option<u32>.Some(5u32)
    assert cursor.len() == 2
    assert remaining(3u32) == 28u32
    let empty: Vec<u32> = []
    assert copied_tail(empty).it.1 == (0u64, 0u64)
    assert copied_tail([1u32, 2u32, 3u32]).it.1 == (1u64, 3u64)
    assert generic_owned<Vec<u32>>([[1u32], [2u32, 3u32]], 0) == 14
    assert generic_owned<u32>([4u32, 5u32], 1) == 15
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            checked = json.loads(check.stdout)
            self.assertTrue(checked["ok"])
            self.assertEqual(checked["diagnostics"], [])
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn(
                "picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                runtime.stdout + runtime.stderr,
            )

    def test_indexed_cursor_loans(self):
        source = r"""
use std::cell::RefCell;
use std::vec::IntoIter;

pub struct Queues<T> { pub slots: Vec<IntoIter<T>> }
impl<T> Queues<T> {
    pub fn pull(&mut self, i: usize) -> Option<T> {
        self.slots.get_mut(i).and_then(|cursor| cursor.next())
    }
    pub fn exhausted(&self, i: usize) -> bool {
        self.slots.get(i).map_or(false, |cursor| cursor.len() == 0)
    }
    pub fn trim(&mut self, n: usize) {
        let mut seen = 0;
        self.slots.retain(|cursor| {
            seen += 1;
            assert!(cursor.len() == 0 || seen > n);
            seen > n
        });
    }
}

pub fn read(q: &mut Queues<u32>, i: usize) -> Option<u32> { q.pull(i) }
pub fn empty(q: &Queues<u32>, i: usize) -> bool { q.exhausted(i) }
pub fn prune(q: &mut Queues<u32>, n: usize) { q.trim(n); }

pub fn trace(q: &mut Queues<u32>, i: usize, log: &mut u32) -> Option<u32> {
    let item = q.slots.get_mut({ *log += 1; i }).and_then(|c| c.next());
    let len = q.slots.get({ *log *= 10; i }).map_or({ *log += 2; 0 }, |c| c.len());
    *log += len as u32;
    item
}

pub fn park<T>(q: Queues<T>, log: &mut u32) -> RefCell<Queues<T>> {
    RefCell::new({ *log += 1; q })
}
pub fn store(q: Queues<u32>, log: &mut u32) -> RefCell<Queues<u32>> { park(q, log) }
pub fn borrowed(q: &mut u32) -> RefCell<&mut u32> { RefCell::new(q) }
pub fn escaping(q: &RefCell<u32>) -> std::cell::RefMut<'_, u32> { q.borrow_mut() }
pub fn pull_slice<T>(q: &mut [IntoIter<T>]) -> Option<T> {
    q.get_mut(0).and_then(|cursor| cursor.next())
}
pub fn unchecked<T>(q: &mut Vec<IntoIter<T>>) { q.retain(|_| false); }
pub fn mismatch<T>(q: &mut Vec<IntoIter<T>>, n: usize) {
    let mut seen = 0;
    q.retain(|cursor| {
        seen += 1;
        assert!(cursor.len() == 0 || seen >= n);
        seen > n
    });
}
pub fn inactive<T>(q: &mut Vec<IntoIter<T>>, n: usize) {
    let mut seen = 0;
    q.retain(|cursor| {
        seen += 1;
        if false { assert!(cursor.len() == 0 || seen > n); }
        seen > n
    });
}
pub fn redirect<T>(q: &mut Vec<IntoIter<T>>, other: &mut IntoIter<T>) -> Option<T> {
    q.get_mut(0).and_then(|_| other.next())
}
pub fn computed<T>(q: &mut Vec<IntoIter<T>>, log: &mut usize) -> Option<T> {
    { *log += 1; q }.get_mut(0).and_then(|cursor| cursor.next())
}
pub struct Guard;
impl Drop for Guard { fn drop(&mut self) { panic!("drop") } }
pub fn drop_item(q: &mut Queues<Guard>) -> Option<Guard> { q.pull(0) }
pub fn drop_state(x: Guard) -> RefCell<Guard> { RefCell::new(x) }
"""
        oracle = r"""
fn main() {
    let mut q = Queues {
        slots: vec![vec![4u32].into_iter(), vec![7, 9].into_iter(), vec![11].into_iter()]
    };
    assert_eq!(q.pull(0), Some(4));
    assert!(q.exhausted(0));
    q.trim(1);
    assert_eq!(read(&mut q, 1), Some(11));
    assert!(!empty(&q, 2));
    let mut log = 0;
    assert_eq!(trace(&mut q, 0, &mut log), Some(7));
    assert_eq!(log, 13);
    assert_eq!(trace(&mut q, 2, &mut log), None);
    assert_eq!(log, 142);
    assert_eq!(read(&mut q, 0), Some(9));
    assert!(empty(&q, 0));
    prune(&mut q, 2);
    assert!(q.slots.is_empty());

    let mut data = Queues { slots: vec![vec![vec![6u32, 8]].into_iter()] };
    assert_eq!(data.pull(0), Some(vec![6, 8]));
    assert!(data.exhausted(0));
    data.trim(1);
    assert!(data.slots.is_empty());

    let mut count = 0;
    let cell = park(data, &mut count);
    assert!(cell.try_borrow_mut().unwrap().slots.is_empty());
    let cell = park(Queues { slots: vec![vec![7u32].into_iter()] }, &mut count);
    assert_eq!(cell.borrow().slots[0].as_slice(), &[7]);
    let cell = store(q, &mut count);
    assert!(cell.borrow().slots.is_empty());
    assert_eq!(count, 3);

    let mut bad = Queues { slots: vec![vec![].into_iter(), vec![5].into_iter()] };
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| bad.trim(2))).is_err());
    assert_eq!(bad.slots.len(), 1);
    assert_eq!(bad.pull(0), Some(5));
}
"""
        behavior = """namespace baport
test "generic cursors move affine payloads and remove exhausted slots" {
    let q = Queues<Vec<u32>> { slots: [[[6, 8]]] }
    match move Queues_T__pull<Vec<u32>>(mut q, 0) {
        .Some(row) => assert row.len() == 2 && row[0] == 6 && row[1] == 8,
        .None => assert false,
    }
    assert Queues_T__exhausted<Vec<u32>>(q, 0)
    Queues_T__trim<Vec<u32>>(mut q, 1)
    assert q.slots.is_empty()
}

test "fresh cells take ownership of cursor state exactly once" {
    let count: u32 = 0
    let direct = park<Vec<u32>>(move Queues<Vec<u32>> { slots: [] }, mut count)
    assert direct.borrow == 0 && direct.value.value.slots.is_empty()
    let concrete = park__u32(move Queues<u32> { slots: [[7]] }, mut count)
    assert concrete.borrow == 0 && concrete.value.value.slots[0][0] == 7
    let caller = store(move Queues<u32> { slots: [] }, mut count)
    assert caller.borrow == 0 && caller.value.value.slots.is_empty()
    assert count == 3
}

test "specializations and callers keep the index and eager default effects" {
    let q = Queues<u32> { slots: [[4], [7, 9], [11]] }
    assert Queues_T__pull__u32(mut q, 0) == Option<u32>.Some(4)
    assert Queues_T__exhausted__u32(q, 0)
    Queues_T__trim__u32(mut q, 1)
    assert read(mut q, 1) == Option<u32>.Some(11)
    assert !empty(q, 2)
    let log: u32 = 0
    assert trace(mut q, 0, mut log) == Option<u32>.Some(7)
    assert log == 13
    assert trace(mut q, 2, mut log) == Option<u32>.None
    assert log == 142
    assert read(mut q, 0) == Option<u32>.Some(9)
    assert empty(q, 0)
    prune(mut q, 2)
    assert q.slots.is_empty()
}
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            rust = root / "queues.rs"
            rust.write_text(source)
            main = root / "oracle.rs"
            main.write_text(source + oracle)
            subprocess.run(["rustc", "+" + TOOLCHAIN, main, "-o", root / "oracle"], check=True)
            subprocess.run([root / "oracle"], check=True, capture_output=True)
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            result = subprocess.run([*CLI, rust, port], env=env, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            todos = {item["name"] for item in report["functions"] if item["todo"]}
            negatives = {
                "unchecked", "mismatch", "inactive", "redirect", "computed",
                "drop_item", "drop_state", "borrowed", "escaping", "pull_slice",
            }
            self.assertFalse(negatives - todos, negatives - todos)
            self.assertFalse(todos & {"read", "empty", "prune", "trace", "park", "store"})
            self.assertEqual(len(report["instances"]), 4)

            def blood(db, *args):
                return subprocess.run(
                    ["blood", "--db", root / db, *args], cwd=port,
                    env=env, capture_output=True, text=True,
                )

            (port / "loans.blood").write_text(behavior)
            check = blood("check", "check", "--json", "--all-errors")
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            run = blood("native", "test", "--engine", "native")
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn(
                "listed=0 picked=3 executed=3 passed=3 failed=0 skipped=0 refused=0",
                run.stdout + run.stderr,
            )
            (port / "panic.blood").write_text("""namespace baport
test "live cursor blocks removal" {
    let q = Queues<u32> { slots: [[], [5]] }
    Queues_T__trim<u32>(mut q, 2)
}
""")
            trap_check = blood("check-trap", "check", "--json", "--all-errors")
            self.assertEqual(trap_check.returncode, 0, trap_check.stdout + trap_check.stderr)
            self.assertEqual(json.loads(trap_check.stdout)["diagnostics"], [])
            trap = blood("trap", "test", "live cursor blocks removal", "--engine", "native")
            self.assertNotEqual(trap.returncode, 0)
            self.assertIn("blood trap: assertion_failed", trap.stdout + trap.stderr)
            self.assertIn(
                "listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0",
                trap.stdout + trap.stderr,
            )


if __name__ == "__main__":
    unittest.main()
