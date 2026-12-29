"""RandomState construction, distinct draws and clones on the pinned libraries."""

from pathlib import Path
import subprocess
import tempfile
import unittest

from test_key_table import ITERTOOLS, native, translate
from test_recursive_branch_argument import CHECKOUT
from test_typed import ROOT, TOOLCHAIN, installed


KEYS = """
service AuditKeys { fn draws() -> u64; }
layer ScriptKeys: BaHashKeys, AuditKeys {
    let count: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn random_state() -> (u64, u64) {
        let n = count.fetch_add(1u64, .AcqRel)
        (18446744073709551615u64.wrapping_add(n), 73u64)
    }
    fn draws() -> u64 { count.load(.Acquire) }
}
"""

ORACLE = """
fn main() {
    for (width, count) in [(0, 0), (7, 3), (8, 1), (9, 0), (64, 5)] {
        let f = MultiBinaryBloomFilter::with_dimensions(width, count);
        println!("with_dimensions {width} {count} {} {} {}",
                 f.filter_size, f.bytes.len(), f.hash_builders.len());
    }
    for (n, p) in [(1, 0.05), (10, 0.05), (100, 0.01), (50, 0.5)] {
        let f = MultiBinaryBloomFilter::from_estimate(n, p);
        println!("from_estimate {n} {p} {} {} {}",
                 f.filter_size, f.bytes.len(), f.hash_builders.len());
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and rustc")
class RandomState(unittest.TestCase):
    @unittest.skipUnless((CHECKOUT / "Cargo.toml").exists(), "requires pinned TheAlgorithms")
    def test_bloom_and_sketch(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = CHECKOUT / "src/data_structures/probabilistic/bloom_filter.rs"
            (root / "main.rs").write_text(source.read_text() + ORACLE)
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", "main.rs"],
                           cwd=root, check=True)
            rows = subprocess.check_output([root / "main"], text=True).splitlines()
            self.assertEqual(len(rows), 9)
            out = root / "port"
            translate(CHECKOUT / "Cargo.toml", out)
            prefix = "data_structures__probabilistic__"
            tests = KEYS + """
struct Three {}
impl BaConst_usize for Three { fn value() -> u64 { 3u64 } }
test "clone one builder even for zero repetitions" {
    provide { ScriptKeys } {
    provide { BaFfi } {
"""
            for i, row in enumerate(rows):
                op, a, b, width, size, count = row.split()
                fn = prefix + "bloom_filter__MultiBinaryBloomFilter_" + op
                tests += f"""
        let f{i} = {fn}({a}, {b})
        assert AuditKeys.draws() == {i + 1}
        assert f{i}.filter_size == {width} && f{i}.bytes.len() == {size}
        assert f{i}.hash_builders.len() == {count}
        for j in 0u64..f{i}.bytes.len() {{ assert f{i}.bytes[j] == 0 }}
        for j in 0u64..f{i}.hash_builders.len() {{
            assert f{i}.hash_builders[j].k0 == {(i - 1) % (1 << 64)}u64
            assert f{i}.hash_builders[j].k1 == 73
        }}
"""
            tests += """
    }
    }
}
test "one builder for each sketch row" {
    provide { ScriptKeys } {
        let cms = data_structures__probabilistic__count_min_sketch__HashCountMinSketch_T__WIDTH__DEPTH__default<i32, Three, Three>()
        assert AuditKeys.draws() == 3 && cms.hashers.len() == 3
        assert cms.counts.len() == 3
        for i in 0u64..3u64 {
            assert cms.hashers[i].k0 == 18446744073709551615u64.wrapping_add(i)
            assert cms.hashers[i].k1 == 73 && cms.counts[i].len() == 3
            for j in 0u64..3u64 { assert cms.counts[i][j] == 0 }
        }
    }
}
"""
            native(self, out, tests, 2)

    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
    def test_iterators(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "port"
            translate(ITERTOOLS / "Cargo.toml", out)
            fixtures = (ROOT / "benchmarks/iterator_tests.append.blood").read_text()
            native(self, out, fixtures.split('test "', 1)[0] + KEYS + """
struct Pairs { at: u32 }
impl BaTrait_Itertools<(i32, i32)> for Pairs {}
test "construct each lazy adapter with its own builder" {
    provide { ScriptKeys } {
        let a = duplicates<i32, ScalarProbe>(scalar_probe(1))
        let b = duplicates_by<i32, ScalarProbe, i32, u32>(scalar_probe(2), 12)
        let c = unique<i32, ScalarProbe>(scalar_probe(3))
        let d = unique_by<i32, ScalarProbe, i32, u32>(scalar_probe(4), 14)
        let e = into_grouping_map<(i32, i32), Pairs, i32, i32>(Pairs { at: 5 })
        let f = into_grouping_map_by<i32, ScalarProbe, i32, i32, u32>(scalar_probe(6), 16)
        assert AuditKeys.draws() == 6
        assert a.meta.used.1.k0 == 18446744073709551615u64 && a.iter.v0 == 1
        assert b.meta.used.1.k0 == 0 && b.iter.v0 == 2 && b.meta.key_method.field0 == 12
        assert c.iter.used.1.k0 == 1 && c.iter.iter.v0 == 3
        assert d.used.1.k0 == 2 && d.iter.v0 == 4 && d.f == 14
        assert e.hash_builder.k0 == 3 && e.iter.at == 5
        assert f.hash_builder.k0 == 4 && f.iter.iter.v0 == 6 && f.iter.f.field0 == 16
        assert a.meta.used.0.is_empty() && b.meta.used.0.is_empty()
        assert c.iter.used.0.is_empty() && d.used.0.is_empty()
    }
}
""", 1)

    def test_local_names_and_effectful_callee(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text('[package]\nname="unrelated"\nversion="0.1.0"\nedition="2021"\n')
            (root / "src/lib.rs").write_text("""
pub struct RandomState { pub k0: u64, pub k1: u64 }
impl RandomState { pub fn new() -> Self { Self { k0: 2, k1: 3 } } }
pub fn local() -> RandomState { RandomState::new() }
pub fn effect() -> std::hash::RandomState {
    ( { println!("prepare"); std::hash::RandomState::new } )()
}
""")
            out = root / "port"
            report = translate(root / "Cargo.toml", out)
            self.assertNotIn("BaHashKeys", (out / "port.blood").read_text())
            self.assertTrue(next(f["todo"] for f in report["functions"] if f["name"] == "effect"))
            native(self, out, 'test "local constructor" { assert local().k0 == 2 && local().k1 == 3 }', 1)
