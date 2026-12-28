"""Direct Rust/Blood comparison for image's private make_arena_row instances."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, ROOT, installed

IMAGE = Path(os.environ.get("BA_IMAGE_CHECKOUT", "~/repos/clones/image")).expanduser()


@unittest.skipUnless(installed() and IMAGE.exists(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageMakeArenaRow(unittest.TestCase):
    def test_make_arena_row_instances_match_rust(self):
        checkout = IMAGE.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/image"])
        filter_source = (checkout / "src/imageops/filter_1d.rs").read_text()
        start = filter_source.index("pub(crate) trait SafeMul")
        end = filter_source.index("trait ToStorage", start)
        common = filter_source[start:end]
        self.assertIn("fn make_arena_row", common)
        self.assertIn("row_buffer[pad_w..(pad_w + image_size.width)].copy_from_slice(source_row);", common)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            instances = {item["name"]: item for item in report["instances"]}
            for name in [
                "make_arena_row__u8_3",
                "make_arena_row__u16_2",
                "make_arena_row__f32_1",
            ]:
                self.assertIsNone(instances[name]["todo"], (name, instances[name]["todo"]))

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "image-arena-row-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = {{ path = {json.dumps(str(checkout))}, default-features = false }}
num-traits = "0.2"
''')
            (root / "src/main.rs").write_text('''
use image::error::{LimitError, LimitErrorKind};
use image::ImageError;
use num_traits::AsPrimitive;

''' + common + r'''

fn u8s(values: &[u8]) -> String {
    values.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}
fn u16s(values: &[u16]) -> String {
    values.iter().map(|value| format!("{value}u16")).collect::<Vec<_>>().join(", ")
}
fn f32s(values: &[f32]) -> String {
    values.iter().map(|value| format!("{value}f32")).collect::<Vec<_>>().join(", ")
}

fn print_u8_case(case: usize, width: usize, height: usize, kernel_width: usize, source_y: usize) {
    let channels = 3usize;
    let image: Vec<u8> = (0..width * height * channels).map(|x| ((x * 37 + case * 11 + 5) % 251) as u8).collect();
    let pad = (kernel_width / 2).max(1);
    let len = (width + pad * 2) * channels;
    let mut row = vec![(240 - case) as u8; len];
    make_arena_row::<u8, 3>(&image, &mut row, source_y, FilterImageSize { width, height }, KernelShape { width: kernel_width, height: 0 }).unwrap();
    println!("    let imageu8{case}: Vec<u8> = [{}]", u8s(&image));
    println!("    let rowu8{case}: Vec<u8> = [{}]", u8s(&vec![(240 - case) as u8; len]));
    println!("    let oku8{case}: bool = (try make_arena_row__u8_3(imageu8{case}, mut rowu8{case}[..], {source_y}u64, FilterImageSize {{ width: {width}u64, height: {height}u64 }}, KernelShape {{ width: {kernel_width}u64, height: 0u64 }})).is_ok()");
    println!("    assert oku8{case}");
    for (index, value) in row.iter().enumerate() {
        println!("    assert rowu8{case}[{index}] == {value}u8");
    }
}

fn main() {
    println!("namespace baport");
    println!("test \u{22}make arena row\u{22} {{");
    print_u8_case(0, 4, 3, 3, 0);
    print_u8_case(1, 4, 3, 1, 2);
    print_u8_case(2, 2, 4, 5, 3);

    let width = 3usize;
    let height = 2usize;
    let channels = 2usize;
    let image16: Vec<u16> = (0..width * height * channels).map(|x| (x * 101 + 7) as u16).collect();
    let len = (width + 2 * 2) * channels;
    let mut row16 = vec![999u16; len];
    make_arena_row::<u16, 2>(&image16, &mut row16, 1, FilterImageSize { width, height }, KernelShape { width: 5, height: 0 }).unwrap();
    println!("    let imageu16: Vec<u16> = [{}]", u16s(&image16));
    println!("    let rowu16: Vec<u16> = [{}]", u16s(&vec![999u16; len]));
    println!("    let oku16: bool = (try make_arena_row__u16_2(imageu16, mut rowu16[..], 1u64, FilterImageSize {{ width: 3u64, height: 2u64 }}, KernelShape {{ width: 5u64, height: 0u64 }})).is_ok()");
    println!("    assert oku16");
    for (index, value) in row16.iter().enumerate() {
        println!("    assert rowu16[{index}] == {value}u16");
    }

    let width = 5usize;
    let height = 2usize;
    let imagef: Vec<f32> = (0..width * height).map(|x| x as f32 * 0.5 + 1.0).collect();
    let len = width + 2;
    let mut rowf = vec![99.0f32; len];
    make_arena_row::<f32, 1>(&imagef, &mut rowf, 0, FilterImageSize { width, height }, KernelShape { width: 3, height: 0 }).unwrap();
    println!("    let imagef32: Vec<f32> = [{}]", f32s(&imagef));
    println!("    let rowf32: Vec<f32> = [{}]", f32s(&vec![99.0f32; len]));
    println!("    let okf32: bool = (try make_arena_row__f32_1(imagef32, mut rowf32[..], 0u64, FilterImageSize {{ width: 5u64, height: 2u64 }}, KernelShape {{ width: 3u64, height: 0u64 }})).is_ok()");
    println!("    assert okf32");
    for (index, value) in rowf.iter().enumerate() {
        println!("    assert rowf32[{index}] == {value}f32");
    }
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            (port / "arena_row_test.blood").write_text(oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "arena_row_test.blood", "--engine", "native", "--db", root / "native.db"],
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
