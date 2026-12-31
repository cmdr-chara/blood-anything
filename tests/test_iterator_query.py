"""Keep iterator overrides, shared search keys and short-circuiting observable."""

from pathlib import Path
import tempfile
import unittest

from test_key_table import ITERTOOLS, itertools_oracle, native, translate
from test_typed import installed
from witness_stubs import complete


ORACLE = """
use itertools::Itertools;
use std::borrow::Borrow;

struct Entry(u64);
impl Borrow<u64> for Entry {
    fn borrow(&self) -> &u64 { &self.0 }
}
fn main() {
    for values in [vec![], vec![0], vec![4, 0, 3], vec![2, 1, 8, 3], vec![9, 2, 0, 0]] {
        for q in [0, 3, 5, 9] {
            let mut it = values.iter().copied().map(Entry);
            let found = it.contains(&q);
            println!("search|{values:?}|{q}|{found}|{}", values.len() - it.len());
        }
        let mut count = 0u64;
        let result: Result<Vec<_>, _> = values.iter().copied().map(|x| {
            count += 1;
            if x == 0 { Err(count) } else { Ok(x) }
        }).try_collect();
        match result {
            Ok(data) => println!("success|{values:?}|{data:?}"),
            Err(index) => println!("error|{values:?}|{index}"),
        }
    }
}
"""

PROBE = """
struct QueryFeed { data: Vec<u64>, at: u64, searched: bool }
struct Entry { value: u64 }

impl BaTrait_std_iter_Iterator<Entry> for QueryFeed {
    fn next(mut feed: Self) -> Option<Entry> {
        if feed.at == feed.data.len() { return .None }
        let v = feed.data[feed.at]
        feed.at += 1
        .Some(Entry { value: v })
    }
}
impl BaTrait_Itertools<Entry> for QueryFeed {}
impl BaBorrowQuery<Entry> for u64 {
    fn borrow(item: Entry) -> view Self { item.value }
}
impl BaIteratorAny<Entry> for QueryFeed {
    fn any(mut it: Self, predicate: (move Entry) -> bool) -> bool {
        it.searched = true
        while true {
            match BaTrait_std_iter_Iterator.next(mut it) {
                .None => break, .Some(x) => { if predicate(move x) { return true } }
            }
        }
        false
    }
}

struct ResultFeed { data: Vec<u64>, at: u64, failed: bool }
impl BaTrait_std_iter_Iterator<std.Result<u64, u64>> for ResultFeed {
    fn next(mut feed: Self) -> Option<std.Result<u64, u64>> {
        assert !feed.failed
        if feed.at == feed.data.len() { return .None }
        let v = feed.data[feed.at]
        feed.at += 1
        if v == 0 { feed.failed = true; return .Some(.Err(feed.at)) }
        .Some(.Ok(v))
    }
}
impl BaTrait_Itertools<std.Result<u64, u64>> for ResultFeed {}
impl BaIteratorCollect<std.Result<u64, u64>, std.Result<Vec<u64>, u64>> for ResultFeed {
    fn collect(move iter: Self) -> std.Result<Vec<u64>, u64> {
        let data: Vec<u64> = []
        while true {
            match BaTrait_std_iter_Iterator.next(mut iter) {
                .None => break,
                .Some(.Ok(v)) => data.push(v),
                .Some(.Err(index)) => { return .Err(index) }
            }
        }
        .Ok(data)
    }
}
"""


def comparison(row):
    kind, data, *args = row.split("|")
    if kind == "search":
        query, found, at = args
        return f"""
    let it = QueryFeed {{ data: {data}, at: 0, searched: false }}
    assert contains<Entry, QueryFeed, u64>(mut it, {query}) == {found}
    assert it.searched && it.at == {at}"""
    [expected] = args
    collect = f"""
    let it = ResultFeed {{ data: {data}, at: 0, failed: false }}
    let result = try_collect<std.Result<u64, u64>, ResultFeed, u64, Vec<u64>, u64>(move it)
"""
    if kind == "success":
        return collect + f"""    let expected: Vec<u64> = {expected}
    assert match result {{ .Ok(values) => values == expected, _ => false }}"""
    if kind == "error":
        return collect + f"    assert match result {{ .Err(index) => index == {expected}, _ => false }}"
    raise AssertionError(row)


@unittest.skipUnless(installed(), "requires pinned rustc and Blood")
class IteratorQuery(unittest.TestCase):
    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").is_file(), "requires pinned itertools")
    def test_query_and_result_collection(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            out = root / "port"
            report = translate(ITERTOOLS / "Cargo.toml", out)
            methods = {f["rust"]: f["todo"] for f in report["functions"]}
            for name in ("Itertools::contains", "Itertools::try_collect"):
                self.assertIsNone(methods[name])
            fixture = complete((out / "port.blood").read_text(), PROBE)
            cases = [f'test "query {i}" {{\n{comparison(row)}\n}}'
                     for i, row in enumerate(itertools_oracle(root, ORACLE))]
            self.assertEqual(len(cases), 25)
            native(self, out, fixture + "\n".join(cases), len(cases))

    def test_different_predicate_and_errors(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            source.write_text("""
use std::borrow::Borrow;

pub fn negated<I: Iterator, Q: PartialEq>(it: &mut I, query: &Q) -> bool
where I::Item: Borrow<Q> {
    it.any(|x| x.borrow() != query)
}

pub fn converted<I: Iterator<Item = Result<T, E>>, T, U, E, F>(it: I) -> Result<U, F>
where Result<U, F>: FromIterator<Result<T, E>> {
    it.collect()
}
""")
            report = translate(source, root / "port")
            rows = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("negated", "converted"):
                self.assertTrue(rows[name], name)
            port = (root / "port/port.blood").read_text()
            self.assertNotIn("BaBorrowQuery", port)
            self.assertNotIn("BaIteratorCollect", port)
