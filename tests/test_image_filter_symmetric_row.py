"""Direct Rust/Blood comparison for the pinned symmetric row and column filters."""

import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, ROOT, installed


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageFilterSymmetricRow(unittest.TestCase):
    def test_pinned_instances_match_rust(self):
        checkout = IMAGE.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/image"])
        source = (checkout / "src/imageops/filter_1d.rs").read_text()
        trait_start = source.index("trait ToStorage<S>")
        trait_end = source.index("\n/// Performs column convolution", trait_start)
        storage = source[trait_start:trait_end].strip()
        size_start = source.index("#[derive(Debug, Clone, Copy)]\npub(crate) struct FilterImageSize")
        size = source[size_start:source.index("\n/// Pads an image row", size_start)]
        column_start = source.index("fn filter_symmetric_column<T, F>")
        column = source[column_start:source.index("\n/// Performs horizontal", column_start)]
        row_start = source.index("fn filter_symmetric_row<T, F, const N: usize>")
        row_end = source.index("\ntrait KernelTransformer", row_start)
        row_body = source[row_start:row_end].strip()
        self.assertIn("dst_row.as_chunks_mut::<4>()", row_body)
        self.assertIn("multiply_accumulate(k0", row_body)
        math_source = (checkout / "src/math/utils.rs").read_text()
        math_start = math_source.index("#[cfg(any(")
        math_end = math_source.index("\n/// Calculates the width", math_start)
        multiply_accumulate_source = math_source[math_start:math_end].strip()

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["filter_symmetric_row"]["todo"], items["filter_symmetric_row"]["todo"])
            self.assertIsNone(items["filter_symmetric_column"]["todo"])
            self.assertIsNone(items["filter_2d_separable_ring_queue"]["todo"])
            blood = (port / "port.blood").read_text()
            for instance in [
                "filter_symmetric_row__u8_u32_1",
                "filter_symmetric_row__u8_u32_2",
                "filter_symmetric_row__u16_u32_3",
            ]:
                self.assertIn(f"fn {instance}", blood)

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text('''
[package]
name = "image-row-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
num-traits = "0.2.19"
''')
            (root / "src/main.rs").write_text('''
use num_traits::{AsPrimitive, MulAdd};
use std::ops::{Add, Mul};
use std::mem::size_of;

''' + multiply_accumulate_source + '''

''' + size + "\n" + storage + "\n\n" + column + "\n\n" + row_body + r'''

fn print_u8s(name: &str, values: &[u8]) {
    println!("    assert {name} == [{}]", values.iter().map(|x| format!("{x}u8")).collect::<Vec<_>>().join(", "));
}
fn print_u16s(name: &str, values: &[u16]) {
    println!("    assert {name} == [{}]", values.iter().map(|x| format!("{x}u16")).collect::<Vec<_>>().join(", "));
}
fn blood_vec<T: ToString>(values: &[T], suffix: &str) -> String {
    values.iter().map(|x| format!("{}{}", x.to_string(), suffix)).collect::<Vec<_>>().join(", ")
}

fn main() {
    let arena1: Vec<u8> = (0..80u32).map(|x| ((x * 7 + 3) % 61) as u8).collect();
    let arena2: Vec<u8> = (0..90u32).map(|x| ((x * 5 + 11) % 67) as u8).collect();
    let arena3: Vec<u16> = (0..100u32).map(|x| ((x * 13 + 17) % 701) as u16).collect();
    let kernel3 = [9000u32, 12000, 9000];
    let kernel5 = [300u32, 2000, 7000, 2000, 300];

    let mut out0 = [0u8; 9];
    filter_symmetric_row::<u8, u32, 1>(&arena1, &mut out0, &kernel3);
    let mut out1 = [0u8; 7];
    filter_symmetric_row::<u8, u32, 2>(&arena2, &mut out1, &kernel5);
    let mut out2 = [0u16; 6];
    filter_symmetric_row::<u16, u32, 3>(&arena3, &mut out2, &kernel3);

    // Hit the 32-, 16-, and 4-wide paths and the scalar remainder in one row.
    let mut column = [0u8; 55];
    filter_symmetric_column::<u8, u32>(
        &[&arena1, &arena2, &arena1], &mut column, FilterImageSize { width: 55, height: 3 }, &kernel3, 1
    );

    println!("namespace baport");
    println!("test \u{22}symmetric row pinned instances\u{22} {{");
    println!("    let arena0 = [{}]", blood_vec(&arena1, "u8"));
    println!("    let arena1 = [{}]", blood_vec(&arena2, "u8"));
    println!("    let arena2 = [{}]", blood_vec(&arena3, "u16"));
    println!("    let kernel0 = [{}]", blood_vec(&kernel3, "u32"));
    println!("    let kernel1 = [{}]", blood_vec(&kernel5, "u32"));
    println!("    let out0 = [0u8; 9]");
    println!("    filter_symmetric_row__u8_u32_1(arena0, mut out0, kernel0)");
    println!("    let out1 = [0u8; 7]");
    println!("    filter_symmetric_row__u8_u32_2(arena1, mut out1, kernel1)");
    println!("    let out2 = [0u16; 6]");
    println!("    filter_symmetric_row__u16_u32_3(arena2, mut out2, kernel0)");
    println!("    let generic0 = [0u8; 9]");
    println!("    filter_symmetric_row<u8, u32, K1>(arena0, mut generic0, kernel0)");
    println!("    let generic1 = [0u8; 7]");
    println!("    filter_symmetric_row<u8, u32, K2>(arena1, mut generic1, kernel1)");
    print_u8s("generic0", &out0);
    print_u8s("generic1", &out1);
    println!("    let rows: Vec<[u8]> = [arena0[..], arena1[..], arena0[..]]");
    println!("    let column = [0u8; 55]");
    println!("    filter_symmetric_column<u8, u32>(rows, mut column, FilterImageSize {{ width: 55u64, height: 3u64 }}, kernel0, 1u64)");
    print_u8s("column", &column);
    print_u8s("out0", &out0);
    print_u8s("out1", &out1);
    print_u16s("out2", &out2);
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            witnesses = r"""
struct K1 {}
struct K2 {}
impl BaConst_usize for K2 { fn value() -> u64 { 2u64 } }
impl BaConst_usize for K1 { fn value() -> u64 { 1u64 } }
impl BaTrait_std_default_Default for u32 { fn default() -> u32 { 0u32 } }
impl BaTrait_num_traits_AsPrimitive<u32> for u8 {
    fn as__T(move arg0: u8) -> u32 { (arg0).to_u32() }
}
impl BaTrait_imageops_filter_1d_ToStorage<u8> for u32 {
    fn to__S(move arg0: u32) -> u8 { u32_to_(arg0) }
}
"""
            # The pinned image source calls MulAdd on AArch64 NEON and
            # x86 FMA, but uses + and * on other hosts. The generic u32 test
            # supplies the same integer witness as num-traits (with checked
            # debug arithmetic); the specialized functions remain independent.
            if re.search(r"pub trait BaTrait_num_traits_MulAdd<[^>]+>\s*\{\s*fn mul_add\(", blood) and (
                "impl BaTrait_num_traits_MulAdd<u32> for u32" not in blood
            ):
                witnesses += r"""
impl BaTrait_num_traits_MulAdd<u32> for u32 {
    fn mul_add(move arg0: u32, move arg1: u32, move arg2: u32) -> u32 {
        assert (try arg0.checked_mul(arg1)).is_err() == false
        let product = arg0.wrapping_mul(arg1)
        assert (try product.checked_add(arg2)).is_err() == false
        product.wrapping_add(arg2)
    }
}
"""
            blood_test = oracle.stdout.replace("namespace baport", "namespace baport\n" + witnesses, 1)
            (port / "symmetric_row_test.blood").write_text(blood_test)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "symmetric_row_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output)
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
