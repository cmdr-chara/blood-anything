"""Run the pinned binary descriptor matcher with a deterministic descriptor."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import IMAGEPROC, ROOT, installed
from test_quicksort3_rand_range import TESTRNG, blood_check, blood_test, translate, write_oracle_package
from test_rand_free_random_range import LCG_LAYER


# The low byte repeats 16 times. Distinguish equal features by the remaining
# bits, and put the sampled subset in the high limb of each u128 key.
ORACLE = r'''
impl BinaryDescriptor for u32 {
    fn get_size(&self) -> u32 { 128 }
    fn hamming_distance(&self, other: &Self) -> u32 {
        ((self ^ other) & 255).count_ones() * 16
    }
    fn get_bit_subset(&self, bits: &[u32]) -> u128 {
        let value = bits.iter().fold(0u128, |v, b| 2 * v + ((self >> (b % 8)) & 1) as u128);
        value << 64
    }
    fn position(&self) -> Point<u32> { Point(*self) }
}

fn main() {
    scripted::reset(3900000000);
    let short = [256u32, 511, 350, 384];
    let long = [513, 514, 515, 538, 589, 600, 678, 699, 767];
    for (a, b, threshold, seed) in [
        (&[][..], &long[..], 129, None),
        (&short[..], &[][..], 129, None),
        (&[0], &[7], 48, Some(0)),
        (&[0], &[7], 49, Some(0)),
        (&[0, 256], &[1, 257, 513], 17, Some(99)),
        (&[0], &[255, 511], u32::MAX, Some(0)),
        (&short, &long, 129, Some(0)),
        (&short, &long, 129, Some(u64::MAX)),
        (&long, &short, 129, Some(1)),
        (&short, &long, 129, None),
    ] {
        let pairs = match_binary_descriptors(a, b, threshold, seed);
        let seed = seed.map(|n| n.to_string()).unwrap_or("null".into());
        let pairs: Vec<_> = pairs.iter().map(|(x, y)| [**x, **y]).collect();
        println!("[{a:?}, {b:?}, {threshold}, {seed}, {pairs:?}, {}]", scripted::count());
    }
}
'''

WITNESS = '''
impl BaTrait_binary_descriptors_BinaryDescriptor for u32 {
    fn get_size(arg0: Self) -> u32 { 128u32 }
    fn hamming_distance(arg0: Self, arg1: Self) -> u32 {
        let score = 0u32
        for i in 0u32..8u32 { score += (((arg0 ^ arg1) >> i) & 1u32) * 16u32 }
        score
    }
    fn get_bit_subset(arg0: Self, arg1: [u32]) -> (u64, u64) {
        let value = 0u64
        for b in arg1 { value = value * 2u64 + ((arg0 >> (b % 8u32)) & 1u32).to_u64() }
        (0u64, value)
    }
}
'''


def cases(rows):
    yield "namespace baport"
    yield LCG_LAYER
    yield WITNESS
    yield 'test "seeded and unseeded descriptor matches" {'
    yield '    provide { LcgRandom } {'
    for i, row in enumerate(rows):
        a, b, threshold, seed, pairs, count = json.loads(row)
        option = "None" if seed is None else f"Some({seed}u64)"
        yield f"        let a{i}: Vec<u32> = {a}"
        yield f"        let b{i}: Vec<u32> = {b}"
        yield (f"        let result{i} = match_binary_descriptors<u32>("
               f"a{i}[..], b{i}[..], {threshold}u32, Option<u64>.{option})")
        yield f"        assert result{i}.len() == {len(pairs)}u64"
        for j, (x, y) in enumerate(pairs):
            yield f"        assert result{i}[{j}] == ({x}u32, {y}u32)"
        yield f"        assert RandAudit.draws() == {count}u64"
    yield "    }\n}"


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocBinaryDescriptors(unittest.TestCase):
    def test_pinned_matcher(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        self.assertEqual(subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=checkout, text=True
        ).strip(), pinned["image-rs/imageproc"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            report = translate(checkout / "Cargo.toml", port)
            item = next(f for f in report["functions"]
                        if f["rust"] == "binary_descriptors::match_binary_descriptors")
            self.assertIsNone(item["todo"], item["todo"])
            self.assertEqual(item["needs"], ["BaRandom"])

            # Isolate the original trait and matcher, substituting only the
            # entropy source of rand::make_rng for reproducible None seeds.
            module = (checkout / "src/binary_descriptors/mod.rs").read_text()
            matcher = module.split("pub trait BinaryDescriptor", 1)[1].split("#[cfg(test)]", 1)[0]
            matcher = matcher.replace("rand::make_rng()", "StdRng::from_rng(&mut scripted::rng())")
            main = ("mod scripted {\n" + TESTRNG + "}\n"
                    "use rand::{RngExt, SeedableRng, rngs::StdRng};\n"
                    "use std::collections::HashMap;\npub struct Point<T>(T);\n"
                    "pub trait BinaryDescriptor" + matcher + ORACLE)
            oracle = write_oracle_package(root, main)
            rows = subprocess.check_output([oracle], text=True).splitlines()
            test = port / "descriptors_test.blood"
            test.write_text("\n".join(cases(rows)) + "\n")
            self.assertEqual(blood_check(port, root / "check.db")["diagnostics"], [])
            native = blood_test(port, root / "test.db", test.name)
            self.assertEqual(native.returncode, 0, (native.stdout + native.stderr)[:2000])
            self.assertIn("executed=1 passed=1", native.stdout)

    def test_bucket_loan_does_not_escape(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "buckets.rs"
            source.write_text(r'''
use std::collections::HashMap;
pub fn alias(value: &u32) {
    let mut m = HashMap::<u128, Vec<&u32>>::new();
    if let Some(bucket) = m.get_mut(&1) {
        let other = bucket;
        other.push(value);
    }
}
pub fn different_bucket(value: &u32) {
    let mut m = HashMap::<u128, Vec<&u32>>::new();
    let mut other = Vec::new();
    if let Some(_bucket) = m.get_mut(&1) {
        other.push(value);
    }
}
pub fn interior(value: &std::cell::Cell<u32>) {
    let mut m = HashMap::<u128, Vec<&std::cell::Cell<u32>>>::new();
    if let Some(bucket) = m.get_mut(&1) {
        bucket.push(value);
    }
}
''')
            report = translate(source, root / "port")
            todos = {f["rust"]: f["todo"] for f in report["functions"]}
            for name in ("alias", "different_bucket", "interior"):
                self.assertIsNotNone(todos[name], name)
