"""Machine zip pixel-diff iteration against the real pinned imageproc crate."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, TOOLCHAIN, installed
from test_imageproc_compute_intensity import WITNESSES

GENERIC_VIEW_WITNESS = r"""
@derive(Copy)
pub struct TestImage { width: u32, height: u32, data: [u8; 16] }

impl BaTrait_std_cmp_PartialEq for Ext_image__Luma<u8> {
    fn eq(a: Self, b: Self) -> bool { a.field0 == b.field0 }
    fn ne(a: Self, b: Self) -> bool { a.field0 != b.field0 }
}

impl BaTrait_image_GenericImageView<Ext_image__Luma<u8>> for TestImage {
    fn in_bounds(p: Self, move x: u32, move y: u32) -> bool { x < p.width && y < p.height }
    fn dimensions(arg0: Self) -> (u32, u32) { (arg0.width, arg0.height) }
    fn get_pixel(arg0: Self, move arg1: u32, move arg2: u32) -> Ext_image__Luma<u8> {
        let at: u64 = (arg2.wrapping_mul(arg0.width).wrapping_add(arg1)).to_u64()
        Ext_image__Luma<u8> { field0: [arg0.data[at]] }
    }
    fn height(arg0: Self) -> u32 { arg0.height }
    fn pixel_CHANNEL_COUNT() -> u8 { 1u8 }
    fn pixel_black() -> Ext_image__Luma<u8> { Ext_image__Luma<u8> { field0: [0u8] } }
    fn pixel_blend(mut arg0: Ext_image__Luma<u8>, arg1: Ext_image__Luma<u8>) -> () { arg0 = arg1 }
    fn pixel_eq(arg0: Ext_image__Luma<u8>, arg1: Ext_image__Luma<u8>) -> bool { arg0.field0[0] == arg1.field0[0] }
    fn pixel_white() -> Ext_image__Luma<u8> { Ext_image__Luma<u8> { field0: [255u8] } }
    fn pixels(arg0: Self) -> Ext_image__Pixels<Self> {
        Ext_image__Pixels<Self> { image: arg0, x: 0u32, y: 0u32, width: arg0.width, height: arg0.height }
    }
    fn unsafe_get_pixel(arg0: Self, move arg1: u32, move arg2: u32) -> Ext_image__Luma<u8> {
        let at: u64 = (arg2.wrapping_mul(arg0.width).wrapping_add(arg1)).to_u64()
        Ext_image__Luma<u8> { field0: [arg0.data[at]] }
    }
    fn width(arg0: Self) -> u32 { arg0.width }
}
"""

DIFFS_RUST = r'''
use imageproc::utils::{pixel_diff_summary, pixel_diffs, significant_pixel_diff_summary};
use imageproc::image::{ImageBuffer, Luma};

fn values(width: u32, height: u32, salt: u32) -> Vec<u8> {
    (0..width * height)
        .map(|index| ((index * 37 + width * 5 + height * 11 + salt) % 251) as u8)
        .collect()
}
fn print_image(name: &str, width: u32, height: u32, data: &[u8]) {
    let values = data.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ");
    let mut padded = data.to_vec();
    while padded.len() < 16 { padded.push(0); }
    let values = padded.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ");
    println!("    let {name} = TestImage {{ width: {width}u32, height: {height}u32, data: [{values}] }}");
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}pixel diffs machine zip\u{22} {{");
    for (case, width, height, salt) in [
        (0usize, 3u32, 2u32, 0u32),
        (1, 1, 1, 5),
        (2, 4, 1, 9),
        (3, 2, 3, 2),
    ] {
        let data_a = values(width, height, salt);
        let mut data_b = data_a.clone();
        if !data_b.is_empty() {
            data_b[0] = data_b[0].wrapping_add(3);
        }
        if data_b.len() > 2 {
            data_b[2] = data_b[2].wrapping_add(7);
        }
        let actual: ImageBuffer<Luma<u8>, Vec<u8>> = ImageBuffer::from_raw(width, height, data_a).unwrap();
        let expected: ImageBuffer<Luma<u8>, Vec<u8>> = ImageBuffer::from_raw(width, height, data_b).unwrap();
        print_image(&format!("actual{case}"), width, height, actual.as_raw());
        print_image(&format!("expected{case}"), width, height, expected.as_raw());
        let diffs = pixel_diffs(&actual, &expected, |p, q| p.2[0] != q.2[0]);
        println!("    let diffs{case} = pixel_diffs<TestImage, TestImage, Ext_image__Luma<u8>>(actual{case}, expected{case}, {{ (p: (u32, u32, Ext_image__Luma<u8>), q: (u32, u32, Ext_image__Luma<u8>)) -> bool => {{");
        println!("        p.2.field0[0] != q.2.field0[0]");
        println!("    }}}})");
        println!("    assert diffs{case}.len() == {}u64", diffs.len());
        for (index, diff) in diffs.iter().enumerate() {
            println!("    assert diffs{case}[{index}].x == {}u32", diff.x);
            println!("    assert diffs{case}[{index}].y == {}u32", diff.y);
            println!("    assert diffs{case}[{index}].actual.field0[0] == {}u8", diff.actual[0]);
            println!("    assert diffs{case}[{index}].expected.field0[0] == {}u8", diff.expected[0]);
        }
        let summary = significant_pixel_diff_summary(&actual, &expected, |p, q| p.2[0] != q.2[0]);
        println!("    let summary{case} = provide {{ BaFfi }} {{ significant_pixel_diff_summary<TestImage, TestImage, u8, Ext_image__Luma<u8>>(actual{case}, expected{case}, {{ (p: (u32, u32, Ext_image__Luma<u8>), q: (u32, u32, Ext_image__Luma<u8>)) -> bool => {{");
        println!("        p.2.field0[0] != q.2.field0[0]");
        println!("    }}}}) }}");
        assert_eq!(pixel_diff_summary(&actual, &expected), summary);
        println!("    let direct{case} = provide {{ BaFfi }} {{ pixel_diff_summary<TestImage, TestImage, u8, Ext_image__Luma<u8>>(actual{case}, expected{case}) }}");
        println!("    assert direct{case} == summary{case}");
        match &summary {
            Some(text) => {
                println!("    match summary{case} {{ .Some(text{case}) => {{");
                println!("        assert text{case} == {:?}", text);
                println!("    }}, .None => {{ assert 1u8 == 0u8 }} }}");
            }
            None => {
                println!("    match summary{case} {{ .Some(text{case}) => {{ assert 1u8 == 0u8 }}, .None => {{ assert 0u8 == 0u8 }} }}");
            }
        }
    }
    // Equal images produce no diffs and no summary.
    let same_data = values(2, 2, 4);
    let same_a: ImageBuffer<Luma<u8>, Vec<u8>> = ImageBuffer::from_raw(2, 2, same_data.clone()).unwrap();
    let same_b: ImageBuffer<Luma<u8>, Vec<u8>> = ImageBuffer::from_raw(2, 2, same_data).unwrap();
    print_image("samea", 2, 2, same_a.as_raw());
    print_image("sameb", 2, 2, same_b.as_raw());
    let no_diffs = pixel_diffs(&same_a, &same_b, |p, q| p.2[0] != q.2[0]);
    println!("    let nodiffs = pixel_diffs<TestImage, TestImage, Ext_image__Luma<u8>>(samea, sameb, {{ (p: (u32, u32, Ext_image__Luma<u8>), q: (u32, u32, Ext_image__Luma<u8>)) -> bool => {{");
    println!("        p.2.field0[0] != q.2.field0[0]");
    println!("    }}}})");
    println!("    assert nodiffs.len() == {}u64", no_diffs.len());
    let no_summary = significant_pixel_diff_summary(&same_a, &same_b, |p, q| p.2[0] != q.2[0]);
    println!("    let nosummary = provide {{ BaFfi }} {{ significant_pixel_diff_summary<TestImage, TestImage, u8, Ext_image__Luma<u8>>(samea, sameb, {{ (p: (u32, u32, Ext_image__Luma<u8>), q: (u32, u32, Ext_image__Luma<u8>)) -> bool => {{");
    println!("        p.2.field0[0] != q.2.field0[0]");
    println!("    }}}}) }}");
    assert!(no_summary.is_none());
    assert!(pixel_diff_summary(&same_a, &same_b).is_none());
    println!("    let direct = provide {{ BaFfi }} {{ pixel_diff_summary<TestImage, TestImage, u8, Ext_image__Luma<u8>>(samea, sameb) }}");
    println!("    assert direct == nosummary");
    println!("    match nosummary {{ .Some(textn) => {{ assert 1u8 == 0u8 }}, .None => {{ assert 0u8 == 0u8 }} }}");
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocPixelDiffs(unittest.TestCase):
    def test_pixel_diffs_family_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["pixel_diffs", "significant_pixel_diff_summary", "pixel_diff_summary"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            generated = (port / "port.blood").read_text()

            oracle_crate = root / "oracle"
            (oracle_crate / "src").mkdir(parents=True)
            (oracle_crate / "Cargo.toml").write_text(
                '[package]\nname="difforacle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'imageproc={{ path={json.dumps(str(checkout))} }}\n'
            )
            (oracle_crate / "src/main.rs").write_text(DIFFS_RUST)
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=oracle_crate, capture_output=True, text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertIn("assert diffs0.len()", oracle.stdout)

            (port / "port.blood").write_text(generated + WITNESSES + GENERIC_VIEW_WITNESS)
            (port / "pixel_diffs_test.blood").write_text(oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test.db"), "test", "--engine", "native", "pixel_diffs_test.blood"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, (native.stdout + native.stderr)[-3000:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()
