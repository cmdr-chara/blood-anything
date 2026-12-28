"""Direct Rust/Blood comparisons for concrete dependency-trait instantiations."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocContrastStats(unittest.TestCase):
    def test_contrast_stats_match_rust_without_manual_pixel_witness(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "otsu_level",
                "kapur_level",
                "match_histogram",
                "match_histogram_mut",
                "equalize_histogram",
                "equalize_histogram_mut",
                "percentile",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            blood = (port / "port.blood").read_text()
            self.assertIn("fn histogram__image__Luma_u8_", blood)
            self.assertIn("fn cumulative_histogram__image__Luma_u8_", blood)
            self.assertIn("histogram__image__Luma_u8_(image)", blood)

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "imageproc-contrast-stats-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))} }}
''')
            (root / "src/main.rs").write_text(r'''
use imageproc::contrast::{equalize_histogram, equalize_histogram_mut, kapur_level, match_histogram, otsu_level};
use imageproc::definitions::Image;
use imageproc::image::Luma;
use imageproc::stats::percentile;

fn blood_bytes(image: &Image<Luma<u8>>) -> String {
    image.as_raw().iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}

fn main() {
    let image = Image::<Luma<u8>>::from_fn(5, 4, |x, y| {
        Luma([((x * 47 + y * 29 + x * y * 11 + 5) % 251) as u8])
    });
    let target = Image::<Luma<u8>>::from_fn(5, 4, |x, y| {
        Luma([((x * 19 + y * 71 + x * y * 5 + 113) % 251) as u8])
    });
    println!("namespace baport");
    println!("test \u{22}contrast stats concrete instantiations\u{22} {{");
    println!("    provide {{ BaFfi }} {{");
    for (name, value) in [("image", &image), ("target", &target)] {
        println!(
            "    let {name}: Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{ width: 5u32, height: 4u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{}] }}",
            blood_bytes(value)
        );
    }
    println!("    assert otsu_level(image) == {}u8", otsu_level(&image));
    println!("    assert kapur_level(image) == {}u8", kapur_level(&image));
    for p in [0u8, 10, 50, 100] {
        println!("    assert percentile(image, {p}u8) == {}u8", percentile(&image, p));
    }
    let equalized = equalize_histogram(&image);
    println!("    let equalized = equalize_histogram(image)");
    println!("    assert equalized.width == 5u32");
    println!("    assert equalized.height == 4u32");
    for (index, value) in equalized.as_raw().iter().enumerate() {
        println!("    assert equalized.data[{}] == {}u8", index, value);
    }
    println!("    assert image.width == 5u32");
    println!("    assert image.height == 4u32");
    for (index, value) in image.as_raw().iter().enumerate() {
        println!("    assert image.data[{}] == {}u8", index, value);
    }
    let mut direct = image.clone();
    equalize_histogram_mut(&mut direct);
    for name in ["direct_original", "direct_mut"] {
        println!(
            "    let {name}: Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{ width: 5u32, height: 4u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{}] }}",
            blood_bytes(&image)
        );
    }
    println!("    equalize_histogram_mut(mut direct_mut)");
    println!("    assert direct_mut.width == 5u32");
    println!("    assert direct_mut.height == 4u32");
    for (index, value) in direct.as_raw().iter().enumerate() {
        println!("    assert direct_mut.data[{}] == {}u8", index, value);
    }
    println!("    assert direct_original.width == 5u32");
    println!("    assert direct_original.height == 4u32");
    for (index, value) in image.as_raw().iter().enumerate() {
        println!("    assert direct_original.data[{}] == {}u8", index, value);
    }
    let matched = match_histogram(&image, &target);
    println!("    let matched = match_histogram(image, target)");
    println!("    assert matched.width == 5u32");
    println!("    assert matched.height == 4u32");
    for (index, value) in matched.as_raw().iter().enumerate() {
        println!("    assert matched.data[{}] == {}u8", index, value);
    }
    println!("    }}");
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            (port / "contrast_stats_test.blood").write_text(oracle.stdout)

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "contrast_stats_test.blood", "--engine", "native", "--db", root / "native.db"],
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
