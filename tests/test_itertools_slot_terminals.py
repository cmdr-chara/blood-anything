"""Mutable slot operations and a bounded heap with identity-sensitive ties."""

from pathlib import Path
import tempfile
import unittest

from test_branch_insert import native
from test_hash_local_order import compare
from test_itertools_tail import ITERTOOLS
from test_typed import installed


def source():
    library = (ITERTOOLS / "src/lib.rs").read_text()

    def method(name):
        start = library.index("    fn " + name)
        return library[start:library.index("\n    }", start) + 6]

    collect = method("collect_vec(")
    writes = method("set_from<")
    heap = method("k_smallest(")
    start = library.index("pub fn partition<")
    search = library[start:library.index("\n}", start) + 2]
    return ("""extern crate alloc;
use std::vec::IntoIter as VecIntoIter;
pub trait Extra: Iterator {
""" + collect + "\n" + writes + "\n" + heap + """
}
impl<T: Iterator + ?Sized> Extra for T {}
""" + search + "\n", writes, heap, search)


def negatives(writes, heap, search):
    extra = writes.replace("set_from", "side_effect").replace(
        "*old = new", "{ *old = new; println!(\"written\"); }")
    ties = heap.replace("k_smallest(", "different_ties(").replace("unwrap() > i", "unwrap() >= i")
    end = search.replace("fn partition", "fn different_test").replace("pred(back)", "!pred(back)")
    deref = search.replace("fn partition", "fn swap_target").replace(
        "A: 'a", "A: 'a + std::ops::DerefMut<Target=u64>").replace(
        "std::mem::swap(", "std::mem::swap::<u64>(")
    guard = heap.replace("k_smallest(", "changed_guard(").replace(
        "debug_assert_eq!(heap.len(), k)", 'debug_assert_eq!(heap.len(), { println!("check"); k })')
    custom = heap.replace("k_smallest(", "custom_collect(").replace(".collect_vec()", ".collect_more()")
    return """
pub trait Changed: Extra {
    fn collect_more(self) -> Vec<Self::Item> where Self: Sized {
        println!("collected");
        self.collect()
    }
""" + "\n".join((extra, ties, guard, custom)) + """
}
impl<T: Iterator + ?Sized> Changed for T {}
""" + end + "\n" + deref


WRITE = [([], [7]), ([1, 2], []), ([1, 2, 3], [9, 8]), ([1, 2], [4, 5, 6, 7])]
SEARCH = [[], [3], [2], [1, 2, 3, 4, 5], [2, 4, 6, 8], [1, 3, 5, 6, 8, 2]]
HEAP = [([], 3), ([30, 11], 0), ([30, 11, 12], 1), ([30, 11, 12, 24], 8),
        ([30, 31, 32, 33, 14, 15, 16, 17], 5), ([10, 11, 12, 13, 14], 4),
        ([91, 52, 33, 74, 25, 16, 77, 68, 29], 4)]


def oracle():
    parts = ["""
#[derive(Debug)]
struct Key(u64);
impl PartialEq for Key { fn eq(&self, rhs: &Self) -> bool { self.0 / 10 == rhs.0 / 10 } }
impl Eq for Key {}
impl Ord for Key {
    fn cmp(&self, rhs: &Self) -> std::cmp::Ordering { (self.0 / 10).cmp(&(rhs.0 / 10)) }
}
impl PartialOrd for Key {
    fn partial_cmp(&self, rhs: &Self) -> Option<std::cmp::Ordering> { Some(self.cmp(rhs)) }
}
fn main() {
"""]
    for target, incoming in WRITE:
        parts.append(f"""
        let mut data: Vec<u64> = vec!{target};
        let mut slots = data.iter_mut();
        let written = slots.set_from(vec!{incoming});
        let remaining = slots.len();
        println!("[{{written}},{{remaining}},{{data:?}}]");
""")
    for items in SEARCH:
        parts.append(f"""
        let mut data: Vec<u64> = vec!{items};
        let mut trace = 0u64;
        let split = partition(&mut data, |&x| {{ trace = trace * 10 + x; x % 2 == 0 }});
        println!("[{{split}},{{trace}},{{data:?}}]");
""")
    for items, limit in HEAP:
        parts.append(f"""
        let data: Vec<u64> = vec!{items};
        let result = data.into_iter().map(Key).k_smallest({limit}).map(|key| key.0).collect_vec();
        println!("{{result:?}}");
""")
    return "\n".join(parts + ["}"])


SUPPORT = """
struct Rows { data: Vec<u64>, expected: Vec<u64>, lo: u64, hi: u64 }

fn takeFront(mut row: Rows) -> Option<u64> {
    if row.lo >= row.hi { return .None }
    row.lo += 1
    .Some(row.lo - 1u64)
}

fn takeValue(mut row: Rows) -> Option<u64> {
    match takeFront(mut row) { .None => .None, .Some(i) => .Some(row.data[i]) }
}

impl BaTrait_Extra<u64> for Rows {}
impl BaWriteSlots<u64> for Rows {
    fn next_slot(mut cursor: Self) -> Option<u64> { takeFront(mut cursor) }
    fn replace(mut cursor: Self, slot: u64, move value: u64) { cursor.data[slot] = value }
    fn discard(move value: u64) { assert value == 6u64 || value == 7u64 }
}

impl BaSearchSlots<u64> for Rows {
    fn next_slot(mut cursor: Self) -> Option<u64> { takeFront(mut cursor) }
    fn inspect(cursor: Self, slot: u64, pred: (u64) -> bool) -> bool { pred(cursor.data[slot]) }
    fn rfind(mut cursor: Self, pred: (u64) -> bool) -> Option<u64> {
        while cursor.lo < cursor.hi {
            cursor.hi -= 1
            if pred(cursor.data[cursor.hi]) { return .Some(cursor.hi) }
        }
        .None
    }
    fn swap(mut cursor: Self, first: u64, second: u64) {
        assert first < second
        cursor.data.swap(first, second)
    }
    fn finish(move cursor: Self) { assert cursor.data == cursor.expected }
}

impl BaTrait_std_iter_IntoIterator<u64, Rows> for Rows {
    fn into_iter(move arg0: Self) -> Rows { move arg0 }
    fn into_iter_next(mut arg0: Rows) -> Option<u64> { takeValue(mut arg0) }
}

impl BaTrait_std_iter_Iterator<u64> for Rows {
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<u64> { move arg0.data }
}

impl BaHeapInput<u64> for Rows {
    fn last(move cursor: Self) -> Option<u64> {
        if cursor.hi == 0u64 { .None } else { .Some(cursor.data[cursor.hi - 1u64]) }
    }
    fn minimum(move cursor: Self) -> Option<u64> {
        if cursor.hi == 0u64 { return .None }
        let best = cursor.data[0]
        for x in cursor.data { if x / 10u64 < best / 10u64 { best = x } }
        .Some(best)
    }
    fn begin(move cursor: Self, limit: u64) -> Self { assert limit > 1u64; move cursor }
    fn prefix_next(mut cursor: Self) -> Option<u64> { takeValue(mut cursor) }
    fn tail_next(mut cursor: Self) -> Option<u64> { takeValue(mut cursor) }
    fn finish(move cursor: Self) { assert cursor.lo == cursor.hi }
    fn discard(move item: u64) {}
    fn less(left: u64, right: u64) -> bool { left / 10u64 < right / 10u64 }
    fn le(left: u64, right: u64) -> bool { left / 10u64 <= right / 10u64 }
    fn greater(left: u64, right: u64) -> bool { left / 10u64 > right / 10u64 }
    fn ge(left: u64, right: u64) -> bool { left / 10u64 >= right / 10u64 }
}
"""


def row(items, expected=None):
    return f"Rows {{ data: {items}, expected: {expected or []}, lo: 0u64, hi: {len(items)}u64 }}"


def cases(rows):
    for i, (target, incoming) in enumerate(WRITE):
        written, remaining, data = rows.pop(0)
        yield f"""
test "write {i}" {{
    let dst = {row(target)}
    let src = {row(incoming)}
    assert set_from<u64, Rows, u64, Rows, Rows>(mut dst, move src) == {written}u64
    let expected: Vec<u64> = {data}
    assert dst.data == expected && dst.hi - dst.lo == {remaining}u64
}}"""
    for i, items in enumerate(SEARCH):
        split, trace, data = rows.pop(0)
        yield f"""
test "split {i}" {{
    let src = {row(items, data)}
    let trace = 0u64
    let n = partition<u64, Rows, Rows>(move src, {{ (x: u64) -> bool => {{
        trace = trace * 10u64 + x
        x % 2u64 == 0u64
    }} }})
    assert n == {split}u64 && trace == {trace}u64
}}"""
    for i, (items, limit) in enumerate(HEAP):
        expected = rows.pop(0)
        yield f"""
test "ranked prefix {i}" {{
    let src = {row(items)}
    let values: Vec<u64> = {expected}
    assert k_smallest<u64, Rows>(move src, {limit}u64) == values
}}"""


@unittest.skipUnless(installed() and (ITERTOOLS / "src/lib.rs").is_file(), "requires pinned itertools")
class SlotTerminals(unittest.TestCase):
    def test_consumers(self):
        code, writes, heap, search = source()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port, funcs, rows = compare(root, code + negatives(writes, heap, search), code + oracle())
            for name in ("set_from", "partition", "k_smallest"):
                self.assertIsNone(funcs[name]["todo"], name)
            for name in ("side_effect", "different_ties", "different_test", "swap_target",
                         "changed_guard", "custom_collect"):
                self.assertIsNotNone(funcs[name]["todo"], name)
            with (port / "port.blood").open("a") as out:
                out.write(SUPPORT)
            native(root, port, list(cases(rows)))
            self.assertFalse(rows)
