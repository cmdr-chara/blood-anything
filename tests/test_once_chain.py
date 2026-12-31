"""The first poll and the lazy suffix of nonempty iterator reductions."""

from pathlib import Path
import tempfile
import unittest

from test_key_table import ITERTOOLS, itertools_oracle, native, translate
from test_typed import installed
from witness_stubs import complete


ORACLE = r"""
use std::iter::{Sum, Product};
use itertools::Itertools;

struct First(u64);
impl Sum<u64> for First {
    fn sum<I: Iterator<Item = u64>>(mut values: I) -> Self {
        First(values.next().unwrap())
    }
}
impl Product<u64> for First {
    fn product<I: Iterator<Item = u64>>(mut values: I) -> Self {
        First(values.next().unwrap())
    }
}

fn main() {
    for values in [vec![], vec![7u64], vec![4, 0, 3], vec![2, 1, 8, 3], vec![9, 2]] {
        let start = || values.iter().copied();
        let short = || start().enumerate().map(|(i, v)| { assert_eq!(i, 0); v });
        println!("{values:?}|{:?}|{:?}|{:?}|{:?}",
                 start().sum1::<u64>(), start().product1::<u64>(),
                 short().sum1::<First>().map(|v| v.0),
                 short().product1::<First>().map(|v| v.0));
    }
}
"""


PROBE = """
struct Feed { data: Vec<u64>, at: u64, short: bool }
impl BaTrait_std_iter_Iterator<u64> for Feed {
    fn next(mut feed: Self) -> Option<u64> {
        if feed.short { assert feed.at == 0 }
        if feed.at == feed.data.len() { return .None }
        let v = feed.data[feed.at]
        feed.at += 1
        .Some(v)
    }
}
impl BaTrait_Itertools<u64> for Feed {}

struct First { value: u64 }
"""


def implementation(method, op, start):
    trait = "BaChain" + method.title()
    return f"""
impl {trait}<u64, Feed> for u64 {{
    fn {method}(move chain: BaOnceChain<u64, Feed>) -> Self {{
        assert chain.rest.at == 1
        let acc = {start}u64
        while true {{
            match baOnceChainNext<u64, Feed>(mut chain) {{
                .Some(x) => {{ acc {op}= x }}, .None => break
            }}
        }}
        acc
    }}
}}

impl {trait}<u64, Feed> for First {{
    fn {method}(move chain: BaOnceChain<u64, Feed>) -> Self {{
        match baOnceChainNext<u64, Feed>(mut chain) {{
            .Some(x) => First {{ value: x }}, .None => {{ assert false }}
        }}
    }}
}}
"""


@unittest.skipUnless(installed(), "requires pinned rustc and Blood")
class OnceChain(unittest.TestCase):
    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").is_file(), "requires pinned itertools")
    def test_nonempty_sum_and_product(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            out = root / "port"
            report = translate(ITERTOOLS / "Cargo.toml", out)
            methods = {f["rust"]: f["todo"] for f in report["functions"]}
            for name in ("Itertools::sum1", "Itertools::product1"):
                self.assertIsNone(methods[name])
            fixture = PROBE + implementation("sum", "+", 0) + implementation("product", "*", 1)
            fixture = complete((out / "port.blood").read_text(), fixture)
            cases = []
            for line in itertools_oracle(root, ORACLE):
                data, *expected = line.split("|")
                for i, result in enumerate(expected):
                    method = ("sum1", "product1")[i % 2]
                    output = "First" if i >= 2 else "u64"
                    field = ".value" if i >= 2 else ""
                    check = "result.is_none()" if result == "None" else (
                        f"match result {{ .Some(x) => x{field} == {int(result[5:-1])}, .None => false }}"
                    )
                    cases.append(f"""
test "{method} {len(cases)}" {{
    let feed = Feed {{ data: {data}, at: 0, short: {str(i >= 2).lower()} }}
    let result = {method}<u64, Feed, {output}>(move feed)
    assert {check}
}}
""")
            self.assertEqual(len(cases), 20)
            native(self, out, fixture + "".join(cases), len(cases))

    def test_custom_source_is_not_standard_once(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            source.write_text("""
fn once(x: u64) -> std::iter::Once<u64> { std::iter::once(x + 1) }
pub fn changed<I: Iterator<Item = u64>, S: std::iter::Sum<u64>>(mut it: I) -> Option<S> {
    it.next().map(|first| once(first).chain(it).sum())
}
""")
            report = translate(source, root / "port")
            rows = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertTrue(rows["changed"])
            self.assertNotIn("BaChainSum", (root / "port/port.blood").read_text())
