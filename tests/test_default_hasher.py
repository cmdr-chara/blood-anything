"""DefaultHasher and the pinned probabilistic containers, including concrete calls."""

from pathlib import Path
import subprocess
import tempfile
import unittest

from test_key_table import native, translate
from test_random_state import KEYS
from test_recursive_branch_argument import CHECKOUT
from test_typed import TOOLCHAIN, installed

BLOOM = CHECKOUT / "src/data_structures/probabilistic/bloom_filter.rs"
PREFIX = "data_structures__probabilistic__"
BASIC = PREFIX + "bloom_filter__BasicBloomFilter_CAPACITY__"
MULTI = PREFIX + "bloom_filter__MultiBinaryBloomFilter_"
SKETCH = PREFIX + "count_min_sketch__HashCountMinSketch_Item__WIDTH__DEPTH__"

# Use the pinned standard library's keyed implementation with the exact keys
# supplied by ScriptKeys. The standard RandomState constructor is randomized.
SCRIPTED = """
#![feature(hashmap_internals)]
#![allow(internal_features)]
#[derive(Clone)]
struct Builder(u64);
impl Builder {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(u64::MAX);
        Builder(NEXT.fetch_add(1, Ordering::SeqCst))
    }
}
impl std::hash::BuildHasher for Builder {
    type Hasher = std::hash::SipHasher13;
    fn build_hasher(&self) -> Self::Hasher {
        Self::Hasher::new_with_keys(self.0, 73)
    }
}
"""

ORACLE = """
fn main() {
    let mut basic = BasicBloomFilter::<8>::default();
    let mut single = SingleBinaryBloomFilter::default();
    let mut cms = HashCountMinSketch::<i32, 8, 3>::default();
    let mut multi = MultiBinaryBloomFilter {
        filter_size: 64, bytes: vec![0; 8], hash_builders: cms.hashers.to_vec()
    };
    for (step, value) in [-7i32, 0, i32::MAX, -7, 17, 6, -201, 312].into_iter().enumerate() {
        let before = basic.contains(&value);
        let was_single = single.contains(&value);
        let was_multi = multi.contains(&value);
        basic.insert(value);
        single.insert(value);
        multi.insert(value);
        if step % 2 == 0 { cms.increment(value); } else { cms.increment_by(value, step + 1); }
        let mask = mask_128(&mut DefaultHasher::new(), value);
        let bits = basic.vec.iter().enumerate().fold(0, |v, (i, b)| v | ((*b as u8) << i));
        print!("{value} {before} {bits} {mask} {was_single} {} {was_multi} {}",
               single.fingerprint, cms.get_count(value));
        for b in &multi.bytes { print!(" {b}"); }
        for count in cms.counts.iter().flatten() { print!(" {count}"); }
        println!();
    }
}
"""

CONCRETE = """
pub fn mask_i32(x: i32) -> u128 { mask_128(&mut DefaultHasher::new(), x) }
pub fn basic_i32(x: i32, y: i32) -> bool {
    let mut f = BasicBloomFilter::<8>::default();
    f.insert(x);
    f.contains(&y)
}
pub fn stream(x: i8, y: u64, z: i16) -> (u64, u64) {
    let mut h = DefaultHasher::new();
    x.hash(&mut h);
    let first = h.finish();
    y.hash(&mut h);
    z.hash(&mut h);
    (first, h.finish())
}
struct Custom(i16);
impl Hash for Custom {
    fn hash<H: Hasher>(&self, state: &mut H) { state.write_i16(self.0); }
}
pub fn unsupported(x: i16) -> u128 { mask_128(&mut DefaultHasher::new(), Custom(x)) }
pub mod unrelated {
    pub struct DefaultHasher;
    impl DefaultHasher { pub fn new() -> Self { Self } }
    pub fn other() -> DefaultHasher { DefaultHasher::new() }
}
"""


def oracle(root, source):
    library = BLOOM.read_text()
    if source == ORACLE:
        # Keep the pinned method bodies and substitute only the random key
        # provider. Share the imports between both source files.
        sketch = BLOOM.with_name("count_min_sketch.rs").read_text()
        library = SCRIPTED + library.replace(
            "use std::collections::hash_map::{DefaultHasher, RandomState};",
            "use std::hash::DefaultHasher; use Builder as RandomState;",
        ) + sketch.replace("use std::collections::hash_map::RandomState;", "").replace(
            "use std::hash::{BuildHasher, Hash};", ""
        )
    (root / "main.rs").write_text(library + source)
    subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", "main.rs"],
                   cwd=root, check=True)
    return subprocess.check_output([root / "main"], text=True).splitlines()


def wide(name, expected):
    return f"assert {name}.0 == {expected % (1 << 64)}u64 && {name}.1 == {expected >> 64}u64"


@unittest.skipUnless(installed() and BLOOM.exists(), "requires Blood and pinned TheAlgorithms")
class DefaultHasher(unittest.TestCase):
    def test_probabilistic(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            rows = oracle(root, ORACLE)
            self.assertEqual(len(rows), 8)
            out = root / "port"
            translate(CHECKOUT / "Cargo.toml", out)
            lines = [KEYS, f"""
struct Eight {{}}
struct Three {{}}
impl BaConst_usize for Eight {{ fn value() -> u64 {{ 8u64 }} }}
impl BaConst_usize for Three {{ fn value() -> u64 {{ 3u64 }} }}
test "probabilistic containers" {{
    provide {{ ScriptKeys }} {{
        let basic = {BASIC}default<Eight>()
        let single = SingleBinaryBloomFilter {{ fingerprint: (0u64, 0u64) }}
        let cms = {PREFIX}count_min_sketch__HashCountMinSketch_T__WIDTH__DEPTH__default<i32, Eight, Three>()
        let mf = MultiBinaryBloomFilter {{ filter_size: 64u64, bytes: Vec.filled(8u64, 0u8),
            hash_builders: cms.hashers.clone() }}
"""]
            for step, row in enumerate(rows):
                x, before, bits, mask, was_single, fingerprint, was_multi, expected, *state = row.split()
                self.assertEqual(len(state), 32)
                bitmap, counts = state[:8], state[8:]
                x += "i32"
                lines.extend([
                    f"assert {BASIC}contains<i32, Eight>(basic, {x}) == {before}",
                    f"{BASIC}insert<i32, Eight>(mut basic, {x})",
                    f"let m{step} = mask_128<i32>(mut baSipNew(), {x})",
                    wide(f"m{step}", int(mask)),
                    f"assert {PREFIX}bloom_filter__SingleBinaryBloomFilter_contains<i32>(single, {x}) == {was_single}",
                    f"{PREFIX}bloom_filter__SingleBinaryBloomFilter_insert<i32>(mut single, {x})",
                    f"assert {PREFIX}bloom_filter__SingleBinaryBloomFilter_contains<i32>(single, {x})",
                    wide("single.fingerprint", int(fingerprint)),
                    f"assert {MULTI}contains<i32>(mf, {x}) == {was_multi}",
                    f"{MULTI}insert<i32>(mut mf, {x})",
                    f"assert {MULTI}contains<i32>(mf, {x})",
                ])
                for i in range(8):
                    flag = str(bool(int(bits) & (1 << i))).lower()
                    lines.append(f"assert basic.vec[{i}] == {flag} && mf.bytes[{i}] == {bitmap[i]}u8")
                amount = 1 if step % 2 == 0 else step + 1
                op = "increment" if amount == 1 else "increment_by"
                extra = "" if amount == 1 else f", {amount}u64"
                lines.append(f"{SKETCH}{op}<i32, Eight, Three>(mut cms, {x}{extra})")
                for i, n in enumerate(counts):
                    lines.append(f"assert cms.counts[{i // 8}][{i % 8}] == {n}u64")
                lines.append(f"assert {SKETCH}get_count<i32, Eight, Three>(cms, {x}) == {expected}u64")
            lines.extend(["assert AuditKeys.draws() == 3", "}", "}"])
            native(self, out, "\n".join(lines), 1)

    def test_widths(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            funcs = ["use std::hash::{DefaultHasher, Hash, Hasher};"]
            calls = []
            for width in (8, 16, 32, 64):
                for sign in ("i", "u"):
                    ty = f"{sign}{width}"
                    funcs.append(f"""
pub fn digest_{ty}(value: {ty}) -> u64 {{
    let mut state = DefaultHasher::new();
    value.hash(&mut state);
    state.finish()
}}
""")
                    for value in ("MIN", "MAX", "0", "1", "113"):
                        x = f"{ty}::{value}" if value.isalpha() else f"{value}{ty}"
                        calls.append(f'println!("{ty} {{}} {{}}", {x}, digest_{ty}({x}));')
            source = root / "lib.rs"
            source.write_text("\n".join(funcs))
            (root / "main.rs").write_text(source.read_text() + "fn main() {\n" + "\n".join(calls) + "}")
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", "main.rs"],
                           cwd=root, check=True)
            rows = subprocess.check_output([root / "main"], text=True).splitlines()
            self.assertEqual(len(rows), 40)
            out = root / "port"
            translate(source, out)
            lines = ['test "integer widths" {']
            for row in rows:
                ty, value, expected = row.split()
                lines.append(f"assert digest_{ty}({value}{ty}) == {expected}u64")
            lines.append("}")
            native(self, out, "\n".join(lines), 1)

    def test_specialized(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            source.write_text(BLOOM.read_text() + CONCRETE)
            rows = oracle(root, CONCRETE + """
fn main() {
    for x in [-64i8, -1, 0, 1, 127] {
        let (a,b) = stream(x, u64::MAX, -302);
        println!("{x} {a} {b} {} {}", mask_i32(x.into()), basic_i32(x.into(), 1));
    }
}
""")
            out = root / "port"
            report = translate(source, out)
            todo = {f["rust"]: f["todo"] for f in report["functions"]}
            self.assertTrue(todo["unsupported"])
            self.assertIsNone(todo["unrelated::other"])
            self.assertEqual(len(rows), 5)
            text = (out / "port.blood").read_text()
            self.assertIn("fn mask_128__i32(", text)
            self.assertNotIn("baSipNew", text.split("fn other(", 1)[1].split("\n}", 1)[0])
            lines = ['test "concrete integer hash" {']
            for i, row in enumerate(rows):
                x, first, last, mask, found = row.split()
                lines.extend([
                    f"let s{i} = stream({x}i8, 18446744073709551615u64, -302i16)",
                    f"assert s{i}.0 == {first}u64 && s{i}.1 == {last}u64",
                    f"let m{i} = mask_i32({x}i32)",
                    wide(f"m{i}", int(mask)),
                    f"assert basic_i32({x}i32, 1i32) == {found}",
                ])
            lines.append("}")
            native(self, out, "\n".join(lines), 1)
