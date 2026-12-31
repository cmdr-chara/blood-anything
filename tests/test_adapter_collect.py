"""Adapter callbacks run lazily under the chosen FromIterator implementation."""

from pathlib import Path
import subprocess
import tempfile
import unittest

from test_key_table import ITERTOOLS, itertools_oracle, native, translate
from test_typed import installed
from witness_stubs import complete

ORACLE = """
use itertools::Itertools;
struct Two(Vec<u64>);
impl FromIterator<Result<u64, u64>> for Two {
    fn from_iter<A: IntoIterator<Item = Result<u64, u64>>>(items: A) -> Self {
        Self(items.into_iter().take(2).map(|r| r.unwrap_or_else(|e| 100 + e)).collect())
    }
}
fn main() {
    for values in [vec![], vec![0], vec![3], vec![2, 2, 2, 2, 2], vec![3, 0, 4, 8],
                   vec![1, 3, 5, 0], vec![0, 0, 999], vec![3, 4, 9, 6, 8]] {
        let input = || values.iter().copied().map(|x| {
            assert_ne!(x, 999);
            if x == 0 { Err(7u64) } else { Ok(x) }
        });
        let mut count = 0;
        let a = input().map_ok(|x| { count += 1; x + count }).collect::<Two>();
        let mut count = 0;
        let b = input().filter_ok(|x| { count += 1; (x + count) % 2 == 0 }).collect::<Two>();
        let mut count = 0;
        let c = input().filter_map_ok(|x| {
            count += 1; ((x + count) % 2 == 0).then_some(x + count)
        }).collect::<Two>();
        println!("{values:?}|{:?}|{:?}|{:?}", a.0, b.0, c.0);
    }
}
"""

ITEM = "std.Result<u64, u64>"
FIXTURE = """
struct Feed { data: Vec<u64>, at: u64 }
impl BaTrait_std_iter_Iterator<ITEM> for Feed {
    fn next(mut feed: Self) -> Option<ITEM> {
        if feed.at == feed.data.len() { return .None }
        let v = feed.data[feed.at]
        assert v != 999
        feed.at += 1
        if v == 0 { .Some(.Err(7)) } else { .Some(.Ok(v)) }
    }
}
struct Count { n: u64 }
impl BaFnMutV<u64, u64> for Count {
    fn invoke(mut this: Self, move x: u64) -> u64 { this.n += 1; x + this.n }
}
impl BaTrait_adaptors_map_MapSpecialCaseFn<ITEM, ITEM> for MapSpecialCaseFnOk<Count> {
    fn call_T(mut this: Self, move t: ITEM) -> ITEM {
        adaptors__map__MapSpecialCaseFnOk_F__call<Count, u64, u64, u64>(mut this, move t)
    }
}
impl BaFnMutR<u64, bool> for Count {
    fn invoke(mut this: Self, x: u64) -> bool { this.n += 1; (x + this.n) % 2 == 0 }
}
struct Choose { n: u64 }
impl BaFnMutV<u64, Option<u64>> for Choose {
    fn invoke(mut this: Self, move x: u64) -> Option<u64> {
        this.n += 1
        if (x + this.n) % 2 == 0 { .Some(x + this.n) } else { .None }
    }
}
""".replace("ITEM", ITEM)


def collector(kind, types, callback, apply):
    return f"""
impl BaIterator{kind}Collect<{types}, Vec<u64>> for Feed {{
    fn collect(move iter: Self, f: {callback}) -> Vec<u64> {{
        let out: Vec<u64> = []
        while out.len() < 2 {{
            let v = match BaTrait_std_iter_Iterator.next(mut iter) {{ .None => break, .Some(x) => x }}
            let result = {apply}
            out.push(match result {{ .Ok(x) => x, .Err(e) => 100 + e }})
        }}
        out
    }}
}}
""".replace("ITEM", ITEM)


def comparison(i, row):
    data, mapped, filtered, chosen = row.split("|")
    feed = f"move Feed {{ data: {data}, at: 0 }}"
    return f"""
test "lazy collection {i}" {{
    let a = map_ok<Feed, Count, u64, u64, u64>({feed}, move Count {{ n: 0 }})
    let b = filter_ok<Feed, Count, u64, u64>({feed}, move Count {{ n: 0 }})
    let c = filter_map_ok<Feed, Choose, u64, u64, u64>({feed}, move Choose {{ n: 0 }})
    let v1: Vec<u64> = {mapped}
    let v2: Vec<u64> = {filtered}
    let v3: Vec<u64> = {chosen}
    assert adaptors__map__MapSpecialCase_I__R__collect<{ITEM}, Feed, {ITEM}, MapSpecialCaseFnOk<Count>, Vec<u64>>(move a) == v1
    assert adaptors__FilterOk_I__F__collect<Feed, Count, u64, u64, Vec<u64>>(move b) == v2
    assert adaptors__FilterMapOk_I__F__collect<Feed, Choose, u64, u64, u64, Vec<u64>>(move c) == v3
}}
"""


@unittest.skipUnless(installed(), "requires pinned rustc and Blood")
class AdapterCollect(unittest.TestCase):
    def test_projected_capture_unrelated_trait_and_override_stay_blocked(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            source.write_text("""
pub trait Step { fn apply(&mut self, value: u64) -> u64; }
pub struct Pipeline<I, F> { source: I, action: F }
impl<I: Iterator<Item = u64>, F: Step> Pipeline<I, F> {
    pub fn consume<C: FromIterator<u64>>(self) -> C {
        let mut f = self.action;
        self.source.map(move |v| f.apply(v)).collect()
    }
    pub fn projected<C: FromIterator<u64>>(self) -> C {
        let mut pair = (self.action, 0u64);
        self.source.map(move |v| pair.0.apply(v)).collect()
    }
}
pub trait Other {
    type Iter: Iterator<Item = u64>;
    fn map<F: FnMut(u64) -> u64>(self, f: F) -> Self::Iter;
}
impl<I: Other, F: Step> Pipeline<I, F> {
    pub fn unrelated<C: FromIterator<u64>>(self) -> C {
        let mut f = self.action;
        self.source.map(move |v| f.apply(v)).collect()
    }
}
pub struct Counter;
impl Iterator for Counter {
    type Item = u64;
    fn next(&mut self) -> Option<u64> { None }
    fn map<B, F: FnMut(u64) -> B>(self, _: F) -> std::iter::Map<Self, F> { panic!() }
}
pub fn concrete<F: Step>(input: Pipeline<Counter, F>) -> Vec<u64> {
    input.consume()
}
""")
            out = root / "port"
            report = translate(source, out)
            methods = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(methods["Pipeline_I__F__consume"])
            for name in ("Pipeline_I__F__projected", "Pipeline_I__F__unrelated", "concrete"):
                self.assertIsNotNone(methods[name], name)
            subprocess.run(["blood", "check", "--all-errors"], cwd=out, check=True)

    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").is_file(), "requires pinned itertools")
    def test_adapter_collection_matches_rust(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            out = root / "port"
            report = translate(ITERTOOLS / "Cargo.toml", out)
            methods = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("map__MapSpecialCase_I__R", "FilterOk_I__F", "FilterMapOk_I__F"):
                self.assertIsNone(methods[f"adaptors__{name}__collect"])
            fixture = complete((out / "port.blood").read_text(), FIXTURE)
            fixture += collector("Map", "ITEM, ITEM", "(move ITEM) -> ITEM", "f(move v)")
            fixture += collector("Filter", "ITEM", "(ITEM) -> bool", "if f(v) { v } else { continue }")
            fixture += collector("FilterMap", "ITEM, ITEM", "(move ITEM) -> Option<ITEM>",
                                 "match f(move v) { .Some(x) => x, .None => continue }")
            rows = itertools_oracle(root, ORACLE)
            self.assertEqual(len(rows), 8)
            native(self, out, fixture + "".join(comparison(i, row) for i, row in enumerate(rows)), len(rows))


if __name__ == "__main__":
    unittest.main()
