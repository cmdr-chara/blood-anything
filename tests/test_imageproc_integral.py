"""Direct Rust/Blood comparison for imageproc integral sums and box_filter."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocIntegral(unittest.TestCase):
    def test_row_running_sum_matches_rust(self):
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
            for name in ["row_running_sum", "column_running_sum", "box_filter"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "imageproc-integral-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
''')
            (root / "src/main.rs").write_text(r'''
use imageproc::definitions::Image;
use imageproc::image::Luma;
use imageproc::filter::box_filter;
use imageproc::integral_image::{column_running_sum, row_running_sum};

fn blood_u8s(values: &[u8]) -> String {
    values.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}

fn main() {
    let image = Image::<Luma<u8>>::from_fn(4, 3, |x, y| {
        Luma([((x * 47 + y * 29 + x * y * 11 + 5) % 251) as u8])
    });
    println!("namespace baport");
    println!("test \u{22}integral sums and box filter\u{22} {{");
    println!(
        "    let image: Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{ width: 4u32, height: 3u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{}] }}",
        blood_u8s(image.as_raw())
    );
    for (case, row, padding, len) in [
        (0usize, 0u32, 0u32, 4usize),
        (1, 1, 1, 6),
        (2, 2, 2, 9),
        (3, 0, 3, 12),
    ] {
        let mut buffer = vec![0u32; len];
        row_running_sum(&image, row, &mut buffer, padding);
        println!("    let buffer{case}: Vec<u32> = [{}]", vec!["0u32"; len].join(", "));
        println!("    row_running_sum(image, {row}u32, mut buffer{case}[..], {padding}u32)");
        for (index, value) in buffer.iter().enumerate() {
            println!("    assert buffer{case}[{index}] == {value}u32");
        }
    }
    for (case, column, padding, len) in [
        (0usize, 0u32, 0u32, 4usize),
        (1, 1, 1, 6),
        (2, 3, 2, 9),
        (3, 2, 3, 12),
    ] {
        let mut buffer = vec![0u32; len];
        column_running_sum(&image, column, &mut buffer, padding);
        println!("    let colbuffer{case}: Vec<u32> = [{}]", vec!["0u32"; len].join(", "));
        println!("    column_running_sum(image, {column}u32, mut colbuffer{case}[..], {padding}u32)");
        for (index, value) in buffer.iter().enumerate() {
            println!("    assert colbuffer{case}[{index}] == {value}u32");
        }
    }
    for (case, x_radius, y_radius) in [
        (0usize, 0u32, 0u32),
        (1, 1, 1),
        (2, 2, 1),
        (3, 1, 2),
    ] {
        let filtered = box_filter(&image, x_radius, y_radius);
        println!("    let filtered{case} = box_filter(image, {x_radius}u32, {y_radius}u32)");
        println!("    assert filtered{case}.width == {}u32", filtered.width());
        println!("    assert filtered{case}.height == {}u32", filtered.height());
        for (index, value) in filtered.as_raw().iter().enumerate() {
            println!("    assert filtered{case}.data[{index}] == {value}u8");
        }
    }
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            (port / "integral_test.blood").write_text(oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "integral_test.blood", "--engine", "native", "--db", root / "native.db"],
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
