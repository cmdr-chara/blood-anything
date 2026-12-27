"""Direct Rust/Blood comparisons for Pixel::channels histogram readers."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed


HISTSET_SOURCE = '''struct HistSet {
    // One histogram per image channel.
    data: Vec<[u32; 256]>,
    // Calls to `median` will only return the correct answer
    // if there are `expected_count` entries in the relevant
    // histogram in `data`.
    expected_count: u32,
}

impl HistSet {
    fn new(num_channels: u8, expected_count: u32) -> HistSet {
        HistSet {
            data: vec![[0u32; 256]; num_channels.into()],
            expected_count,
        }
    }

    /// Safety: requires x and y to be within image bounds and P::CHANNEL_COUNT <= self.data.len()
    unsafe fn incr<P>(&mut self, image: &Image<P>, x: u32, y: u32)
    where
        P: Pixel<Subpixel = u8>,
    {
        unsafe {
            let pixel = image.unsafe_get_pixel(x, y);
            let channels = pixel.channels();
            for c in 0..channels.len() {
                let p = *channels.get_unchecked(c) as usize;
                let hist = self.data.get_unchecked_mut(c);
                *hist.get_unchecked_mut(p) += 1;
            }
        }
    }

    /// Safety: requires x and y to be within image bounds and P::CHANNEL_COUNT <= self.data.len()
    unsafe fn decr<P>(&mut self, image: &Image<P>, x: u32, y: u32)
    where
        P: Pixel<Subpixel = u8>,
    {
        unsafe {
            let pixel = image.unsafe_get_pixel(x, y);
            let channels = pixel.channels();
            for c in 0..channels.len() {
                let p = *channels.get_unchecked(c) as usize;
                let hist = self.data.get_unchecked_mut(c);
                *hist.get_unchecked_mut(p) -= 1;
            }
        }
    }

    /// Safety: requires P::CHANNEL_COUNT <= self.data.len()
    unsafe fn set_to_median<P>(&self, image: &mut Image<P>, x: u32, y: u32)
    where
        P: Pixel<Subpixel = u8>,
    {
        unsafe {
            let target = image.get_pixel_mut(x, y);
            let channels = target.channels_mut();
            for c in 0..channels.len() {
                *channels.get_unchecked_mut(c) = self.channel_median(c as u8);
            }
        }
    }

    /// Safety: requires c < self.data.len()
    unsafe fn channel_median(&self, c: u8) -> u8 {
        unsafe {
            let hist = self.data.get_unchecked(c as usize);
            let mut count = 0;
            for i in 0..256 {
                count += *hist.get_unchecked(i);
                if 2 * count >= self.expected_count {
                    return i as u8;
                }
            }
            255
        }
    }
}'''

INITIALISE_SOURCE = '''fn initialise_histogram_for_top_left_pixel<P>(
    image: &Image<P>,
    x_radius: u32,
    y_radius: u32,
) -> HistSet
where
    P: Pixel<Subpixel = u8>,
{
    let (width, height) = image.dimensions();

    let kernel_size = (2 * x_radius + 1) * (2 * y_radius + 1);
    let num_channels = P::CHANNEL_COUNT;

    let mut hist = HistSet::new(num_channels, kernel_size);
    let rx = x_radius as i32;
    let ry = y_radius as i32;

    for dy in -ry..(ry + 1) {
        // Safety note: 0 <= py <= height - 1
        let py = min(max(0, dy), height as i32 - 1) as u32;

        for dx in -rx..(rx + 1) {
            // Safety note: 0 <= px <= width - 1
            let px = min(max(0, dx), width as i32 - 1) as u32;

            // Safety: px and py are in bounds as explained in the 'Safety note' comments above
            unsafe {
                hist.incr(image, px, py);
            }
        }
    }

    hist
}'''

SLIDE_RIGHT_SOURCE = '''fn slide_right<P>(hist: &mut HistSet, image: &Image<P>, x: u32, y: u32, rx: u32, ry: u32)
where
    P: Pixel<Subpixel = u8>,
{
    let (width, height) = image.dimensions();

    // Safety note: unchecked indexing below relies on x and y being in bounds
    assert!(x < width);
    assert!(y < height);

    // Safety note: rx and ry are both >= 0 by construction
    let rx = rx as i32;
    let ry = ry as i32;

    // Safety note: 0 <= prev_x < width - rx - 1 < width
    let prev_x = max(0, x as i32 - rx - 1) as u32;
    // Safety note: 0 <= x + rx <= next_x <= width - 1
    let next_x = min(x as i32 + rx, width as i32 - 1) as u32;

    for dy in -ry..(ry + 1) {
        // Safety note: 0 <= py <= height - 1
        let py = min(max(0, y as i32 + dy), (height - 1) as i32) as u32;

        // Safety: prev_x and py are in bounds based on the 'Safety note' comments above
        unsafe {
            hist.decr(image, prev_x, py);
        }
        // Safety: next_x and py are in bounds based on the 'Safety note' comments above
        unsafe {
            hist.incr(image, next_x, py);
        }
    }
}'''

WITNESS = '''
impl BaTrait_std_clone_Clone for Ext_image__Luma<u8> {
    fn clone_op(p: Self) -> Self { p }
}
impl BaTrait_image_Pixel<u8> for Ext_image__Luma<u8> {
    fn CHANNEL_COUNT() -> u8 { 1u8 }
    fn channels(p: Self) -> [u8] { p.field0[..] }
    fn from_slice(data: [u8]) -> Self {
        assert data.len() == 1
        Ext_image__Luma<u8> { field0: [data[0]] }
    }
    fn map2__move_Self_Subpixel__move_Self_Subpixel_____Self_Subpixel(p: Self, b: Self, f: (move u8, move u8) -> u8) -> Self {
        Ext_image__Luma<u8> { field0: [f(move p.field0[0], move b.field0[0])] }
    }
    fn subpixel_clamp_f32(move x: f32) -> u8 {
        if x < 255.0f32 {
            if x > 0.0f32 { x.to_u8() } else { 0u8 }
        } else {
            255u8
        }
    }
    fn subpixel_from_P_Subpixel(move x: u8) -> f32 { x.to_f32() }
    fn subpixel_into_f32(move x: u8) -> f32 { x.to_f32() }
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
        self.assertIn(HISTSET_SOURCE, median)
        self.assertIn(INITIALISE_SOURCE, median)
        self.assertIn(SLIDE_RIGHT_SOURCE, median)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run([*CLI, checkout / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "filter__median__HistSet_incr",
                "filter__median__HistSet_decr",
                "initialise_histogram_for_top_left_pixel",
                "slide_right",
                "histogram",
                "cumulative_histogram",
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
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
''')
            (root / "src/main.rs").write_text(r'''
use imageproc::definitions::Image;
use imageproc::image::{GenericImageView, Luma, Pixel};
use imageproc::filter::bilateral::{ColorDistance, GaussianEuclideanColorDistance};
use imageproc::stats::{cumulative_histogram, histogram};
use std::cmp::{max, min};

''' + HISTSET_SOURCE + '\n\n' + INITIALISE_SOURCE + '\n\n' + SLIDE_RIGHT_SOURCE + r'''

fn blood_bytes(image: &Image<Luma<u8>>) -> String {
    image.as_raw().iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}

fn main() {
    let image = Image::<Luma<u8>>::from_fn(4, 3, |x, y| {
        Luma([((x * 47 + y * 29 + x * y * 11 + 5) % 251) as u8])
    });
    println!("namespace baport");
    println!("test \u{22}histset and channel histograms\u{22} {{");
    println!(
        "    let image: Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{ width: 4u32, height: 3u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{}] }}",
        blood_bytes(&image)
    );

    let hist = histogram(&image);
    println!("    let public_hist = histogram<Ext_image__Luma<u8>>(image)");
    println!("    assert public_hist.channels.len() == {}", hist.channels.len());
    for value in [5u8, 52, 93, 99, 134, 175, 216] {
        println!(
            "    assert public_hist.channels[0][{}] == {}u32",
            value, hist.channels[0][value as usize]
        );
    }
    let cumulative = cumulative_histogram(&image);
    println!("    let public_cumulative = cumulative_histogram<Ext_image__Luma<u8>>(image)");
    for value in [5u8, 52, 93, 99, 134, 175, 216, 250] {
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
    for value in [5u8, 52, 93, 99, 134, 175, 216] {
        println!(
            "    assert direct.data[0][{}] == {}u32",
            value, direct.data[0][value as usize]
        );
    }

    let mut initial = initialise_histogram_for_top_left_pixel(&image, 1, 1);
    println!("    let initial = initialise_histogram_for_top_left_pixel<Ext_image__Luma<u8>>(image, 1u32, 1u32)");
    println!("    assert initial.expected_count == {}u32", initial.expected_count);
    for value in [5u8, 52, 93, 99, 134, 175, 216] {
        println!(
            "    assert initial.data[0][{}] == {}u32",
            value, initial.data[0][value as usize]
        );
    }
    slide_right(&mut initial, &image, 1, 0, 1, 1);
    println!("    slide_right<Ext_image__Luma<u8>>(mut initial, image, 1u32, 0u32, 1u32, 1u32)");
    println!("    assert initial.expected_count == {}u32", initial.expected_count);
    for value in [5u8, 52, 93, 99, 134, 175, 216] {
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
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
