"""Direct Rust/Blood comparisons for Pixel::channels histogram readers."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed
from test_imageproc_render_pixel import RGB_WITNESS


WITNESS = '''
impl BaTrait_std_clone_Clone for Ext_image__Luma<u8> {
    fn clone_from(mut dst: Self, src: Self) -> () { dst = src }
    fn clone_op(p: Self) -> Self { p }
}
impl BaTrait_image_Pixel<u8> for Ext_image__Luma<u8> {
    fn blend(mut dst: Self, src: Self) -> () { dst = src }
    fn subpixel_zero() -> u8 { 0u8 }
    fn CHANNEL_COUNT() -> u8 { 1u8 }
    fn channels(p: Self) -> [u8] { p.field0[..] }
    fn map_without_alpha__move_u8_____u8(p: Self, f: (move u8) -> u8) -> Self {
        Ext_image__Luma<u8> { field0: [f(move p.field0[0])] }
    }
    fn from_slice(data: [u8]) -> Self {
        assert data.len() == 1
        Ext_image__Luma<u8> { field0: [data[0]] }
    }
    fn map2__move_Self_Subpixel__move_Self_Subpixel_____Self_Subpixel(p: Self, b: Self, f: (move u8, move u8) -> u8) -> Self {
        Ext_image__Luma<u8> { field0: [f(move p.field0[0], move b.field0[0])] }
    }
    fn subpixel_as__P_Subpixel(move x: f32) -> u8 { if x > 0.0f32 { if x < 255.0f32 { x.to_u8() } else { 255u8 } } else { 0u8 } }
    fn subpixel_clamp_f32(move x: f32) -> u8 {
        if x < 255.0f32 {
            if x > 0.0f32 { x.to_u8() } else { 0u8 }
        } else {
            255u8
        }
    }
    fn subpixel_from_P_Subpixel(move x: u8) -> f32 { x.to_f32() }
    fn subpixel_into_f32(move x: u8) -> f32 { x.to_f32() }
    fn subpixel_into_f64(move x: u8) -> f64 { x.to_f64() }
    fn subpixel_max_value() -> u8 { 255u8 }
    fn to_rgba(p: Self) -> Ext_image__Rgba<u8> { Ext_image__Rgba<u8> { field0: [p.field0[0], p.field0[0], p.field0[0], 255u8] } }
    fn to_luma(p: Self) -> Ext_image__Luma<u8> { p }
}
'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocHistogram(unittest.TestCase):
    def test_histset_and_channel_histograms_match_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        median = (checkout / "src/filter/median.rs").read_text()
        # Exercise the pinned crate's private methods alongside the public API.
        hist_set = median[median.index("struct HistSet {"):median.index("#[cfg(not(miri))]")]
        start = median.index("fn initialise_histogram_for_top_left_pixel")
        windows = median[start:median.index("\n}", median.index("fn slide_right", start)) + 2]
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run([*CLI, checkout / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "filter__median__HistSet_incr",
                "filter__median__HistSet_decr",
                "initialise_histogram_for_top_left_pixel",
                "slide_right",
                "histogram",
                "cumulative_histogram",
                "percentile",
                "min_max",
                "otsu_level",
                "kapur_level",
                "equalize_histogram",
                "equalize_histogram_mut",
                "match_histogram",
                "match_histogram_mut",
                "filter__bilateral__GaussianEuclideanColorDistance_color_distance",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "imageproc-histogram-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false, features = ["rayon"] }}
''')
            (root / "src/main.rs").write_text(r'''
use imageproc::definitions::Image;
use imageproc::image::{GenericImageView, Luma, Pixel, Rgb};
use imageproc::filter::bilateral::{ColorDistance, GaussianEuclideanColorDistance};
use imageproc::contrast::{equalize_histogram, equalize_histogram_mut, kapur_level, match_histogram, match_histogram_mut, otsu_level};
use imageproc::stats::{cumulative_histogram, histogram, min_max, percentile};
use std::cmp::{max, min};

''' + hist_set + '\n' + windows + r'''

fn blood_bytes<P: Pixel<Subpixel = u8>>(image: &Image<P>) -> String {
    image.as_raw().iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}

fn contrast_case(index: usize, values: Vec<u8>, target: &Image<Luma<u8>>) {
    let mut input = Image::<Luma<u8>>::from_raw(values.len() as u32, 1, values).unwrap();
    println!("test \"grayscale statistics and matching {index}\" {{");
    for (name, image) in [("input", &input), ("target", target)] {
        println!(
            "    let {name} = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{ width: {}u32, height: {}u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{}] }}",
            image.width(), image.height(), blood_bytes(image)
        );
    }
    let extrema = min_max(&input);
    println!("    let extrema = min_max<Ext_image__Luma<u8>, u8>(input)");
    println!("    assert extrema.len() == 1u64");
    println!("    assert extrema[0].min == {}u8", extrema[0].min);
    println!("    assert extrema[0].max == {}u8", extrema[0].max);
    println!("    assert otsu_level(input) == {}u8", otsu_level(&input));
    println!("    provide {{ BaFfi }} {{ assert kapur_level(input) == {}u8 }}", kapur_level(&input));
    for p in [0, 1, 25, 50, 75, 99, 100] {
        println!("    assert percentile(input, {p}u8) == {}u8", percentile(&input, p));
    }
    let equalized = equalize_histogram(&input);
    println!("    let equalized = equalize_histogram(input)");
    println!("    assert equalized.width == {}u32", equalized.width());
    println!("    assert equalized.height == {}u32", equalized.height());
    println!("    assert equalized.data == [{}]", blood_bytes(&equalized));
    println!("    assert input.data == [{}]", blood_bytes(&input));
    let mut direct = input.clone();
    equalize_histogram_mut(&mut direct);
    println!("    let direct = input.clone()");
    println!("    equalize_histogram_mut(mut direct)");
    println!("    assert direct.width == {}u32", direct.width());
    println!("    assert direct.height == {}u32", direct.height());
    println!("    assert direct.data == [{}]", blood_bytes(&direct));
    println!("    assert input.data == [{}]", blood_bytes(&input));
    let matched = match_histogram(&input, target);
    println!("    let matched = match_histogram(input, target)");
    println!("    assert matched.width == {}u32", matched.width());
    println!("    assert matched.height == {}u32", matched.height());
    println!("    assert matched.data == [{}]", blood_bytes(&matched));
    println!("    assert input.data == [{}]", blood_bytes(&input));
    match_histogram_mut(&mut input, target);
    println!("    match_histogram_mut(mut input, target)");
    println!("    assert input.data == [{}]", blood_bytes(&input));
    println!("    assert target.data == [{}]", blood_bytes(target));
    println!("}}");
}

fn main() {
    let empty = Image::<Luma<u8>>::new(0, 1);
    assert!(std::panic::catch_unwind(|| min_max(&empty)).is_err());
    let image = Image::<Luma<u8>>::from_fn(4, 3, |x, y| {
        Luma([((x * 47 + y * 29 + x * y * 11 + 5) % 251) as u8])
    });
    println!("namespace baport");
    for (index, values) in [
        vec![0], vec![255; 5], vec![0, 255], vec![1, 2, 2, 2, 220, 221],
        vec![3, 80, 20, 255, 0, 80, 20, 80], (0..=255).collect()
    ].into_iter().enumerate() {
        contrast_case(index, values, &image);
    }
    println!("test \u{22}histset and channel histograms\u{22} {{");
    let rgb = Image::<Rgb<u8>>::from_raw(2, 2, vec![0, 71, 18, 85, 4, 18, 9, 255, 0, 1, 18, 19]).unwrap();
    println!("    let rgb = Ext_image__ImageBuffer<Ext_image__Rgb<u8>, Vec<u8>> {{ width: 2u32, height: 2u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{}] }}", blood_bytes(&rgb));
    println!("    let extrema = min_max<Ext_image__Rgb<u8>, u8>(rgb)");
    println!("    assert extrema.len() == 3u64");
    for (i, channel) in min_max(&rgb).iter().enumerate() {
        println!("    assert extrema[{i}].min == {}u8", channel.min);
        println!("    assert extrema[{i}].max == {}u8", channel.max);
    }
    println!("    assert rgb.data == [{}]", blood_bytes(&rgb));
    println!(
        "    let image: Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{ width: 4u32, height: 3u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{}] }}",
        blood_bytes(&image)
    );

    let hist = histogram(&image);
    println!("    let public_hist = histogram<Ext_image__Luma<u8>>(image)");
    println!("    let concrete_hist = histogram__image__Luma_u8_(image)");
    println!("    assert concrete_hist.channels == public_hist.channels");
    println!("    assert public_hist.channels.len() == {}", hist.channels.len());
    for value in 0..=255u8 {
        println!(
            "    assert public_hist.channels[0][{}] == {}u32",
            value, hist.channels[0][value as usize]
        );
    }
    let cumulative = cumulative_histogram(&image);
    println!("    let public_cumulative = cumulative_histogram<Ext_image__Luma<u8>>(image)");
    println!("    let concrete_cumulative = cumulative_histogram__image__Luma_u8_(image)");
    println!("    assert concrete_cumulative.channels == public_cumulative.channels");
    for value in 0..=255u8 {
        println!(
            "    assert public_cumulative.channels[0][{}] == {}u32",
            value, cumulative.channels[0][value as usize]
        );
    }

    let mut direct = HistSet::new(1, 4);
    unsafe {
        direct.incr(&image, 0, 0);
        direct.incr(&image, 1, 0);
        direct.incr(&image, 2, 1);
        direct.incr(&image, 3, 2);
        direct.decr(&image, 1, 0);
    }
    println!("    let direct = filter__median__HistSet_new(1u8, 4u32)");
    println!("    filter__median__HistSet_incr<Ext_image__Luma<u8>>(mut direct, image, 0u32, 0u32)");
    println!("    filter__median__HistSet_incr<Ext_image__Luma<u8>>(mut direct, image, 1u32, 0u32)");
    println!("    filter__median__HistSet_incr<Ext_image__Luma<u8>>(mut direct, image, 2u32, 1u32)");
    println!("    filter__median__HistSet_incr<Ext_image__Luma<u8>>(mut direct, image, 3u32, 2u32)");
    println!("    filter__median__HistSet_decr<Ext_image__Luma<u8>>(mut direct, image, 1u32, 0u32)");
    println!("    assert direct.expected_count == {}u32", direct.expected_count);
    for value in 0..=255u8 {
        println!(
            "    assert direct.data[0][{}] == {}u32",
            value, direct.data[0][value as usize]
        );
    }

    let mut initial = initialise_histogram_for_top_left_pixel(&image, 1, 1);
    println!("    let initial = initialise_histogram_for_top_left_pixel<Ext_image__Luma<u8>>(image, 1u32, 1u32)");
    println!("    assert initial.expected_count == {}u32", initial.expected_count);
    for value in 0..=255u8 {
        println!(
            "    assert initial.data[0][{}] == {}u32",
            value, initial.data[0][value as usize]
        );
    }
    slide_right(&mut initial, &image, 1, 0, 1, 1);
    println!("    slide_right<Ext_image__Luma<u8>>(mut initial, image, 1u32, 0u32, 1u32, 1u32)");
    println!("    assert initial.expected_count == {}u32", initial.expected_count);
    for value in 0..=255u8 {
        println!(
            "    assert initial.data[0][{}] == {}u32",
            value, initial.data[0][value as usize]
        );
    }
    let distance = GaussianEuclideanColorDistance::new(10.0);
    println!("    let distance = filter__bilateral__GaussianEuclideanColorDistance_new(10.0f32)");
    for (left, right) in [(5u8, 5u8), (5, 52), (93, 216), (250, 5)] {
        let expected = distance.color_distance(&Luma([left]), &Luma([right]));
        println!(
            "    assert filter__bilateral__GaussianEuclideanColorDistance_color_distance<u8, Ext_image__Luma<u8>>(distance, Ext_image__Luma<u8> {{ field0: [{}u8] }}, Ext_image__Luma<u8> {{ field0: [{}u8] }}) == {:?}f32",
            left, right, expected
        );
    }
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            (port / "histogram_test.blood").write_text(oracle.stdout)
            with (port / "port.blood").open("a") as output:
                output.write(WITNESS)
                output.write(RGB_WITNESS)

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "histogram_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=7 executed=7 passed=7 failed=0 skipped=0 refused=0",
                output,
            )
            negative = port / "empty_test.blood"
            negative.write_text("""namespace baport
test "empty image has no extrema" {
    let blank = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {
        width: 0u32, height: 1u32, _phantom: (),
        color: Ext_image__metadata__cicp__CicpRgb { primaries: .SRgb, transfer: .Bt709, luminance: .Constant },
        data: []
    }
    let ranges = min_max<Ext_image__Luma<u8>, u8>(blank)
    assert ranges.len() == 0
}
""")
            trap = subprocess.run(
                ["blood", "test", negative.name, "--engine", "native", "--db", root / "empty.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = trap.stdout + trap.stderr
            self.assertNotEqual(trap.returncode, 0)
            self.assertIn("assertion_failed in baport:baport.min_max", output, output)
            self.assertIn("picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
