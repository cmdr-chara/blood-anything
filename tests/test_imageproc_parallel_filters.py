"""Concrete scalar function items invoked inside ordered Rayon maps."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, installed
from test_imageproc_projected_view import image_value


ORACLE = """
use imageproc::filter::{laplacian_filter_parallel, sharpen3x3_parallel};
use imageproc::image::GrayImage;

fn main() {
    for (w, h) in [(0, 0), (0, 3), (3, 0), (1, 1), (1, 6), (7, 1), (3, 3), (6, 5)] {
        let data = (0..w*h).map(|i| match i % 4 {
            0 => 0, 1 => 255, _ => ((i * 43 + w * 7 + h) % 256) as u8,
        }).collect();
        let image = GrayImage::from_raw(w, h, data).unwrap();
        println!("{w} {h} {:?};{:?};{:?}", image.as_raw(),
                 sharpen3x3_parallel(&image).as_raw(), laplacian_filter_parallel(&image).as_raw());
    }
}
"""


def oracle_cases(lines):
    yield "namespace baport"
    for line in lines:
        width, height, arrays = line.split(" ", 2)
        source, sharp, laplacian = map(json.loads, arrays.split(";"))
        for name, ty, expected in [
            ("sharpen3x3_parallel", "u8", sharp),
            ("laplacian_filter_parallel", "i16", laplacian),
        ]:
            yield f'test "{name} {width}x{height}" {{'
            yield "    let image = " + image_value("Ext_image__Luma<u8>", width, height, source)
            yield f"    let out = {name}(image)"
            yield f"    assert out.width == {width}u32"
            yield f"    assert out.height == {height}u32"
            yield f"    assert out.data.len() == {len(expected)}u64"
            for index, value in enumerate(expected):
                yield f"    assert out.data[{index}] == ({value}{ty})"
            yield "}"


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocParallelFilters(unittest.TestCase):
    def test_selected_clamps_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, IMAGEPROC / "Cargo.toml", port], capture_output=True, text=True,
            )
            self.assertEqual(translated.returncode, 0, translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            funcs = {f["name"]: f for f in report["functions"]}
            for name in ("sharpen3x3_parallel", "laplacian_filter_parallel"):
                self.assertIsNone(funcs[name]["todo"], name)
            rows = [f for f in report["instances"] if f["rust"] == "filter::filter_parallel"]
            self.assertEqual(len(rows), 2)
            for row in rows:
                self.assertIsNone(row["todo"], row)

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f"""
[package]
name = "parallel-filters-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
imageproc = {{ path = {json.dumps(str(IMAGEPROC.resolve()))}, default-features = false, features = ["rayon"] }}
""")
            (root / "src/main.rs").write_text(ORACLE)
            run = subprocess.run(["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr)
            cases = "\n".join(oracle_cases(run.stdout.splitlines()))
            self.assertEqual(cases.count('test "'), 16)
            (port / "filters_test.blood").write_text(cases)
            native = subprocess.run(
                ["blood", "--db", str(root / "test.db"), "test", "--engine", "native", "filters_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-4000:])
            self.assertIn("executed=16 passed=16 failed=0 skipped=0 refused=0", output)

    def test_map_rejects_observable_items(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text("""
[package]
name = "parallel-items"
version = "0.1.0"
edition = "2021"
[dependencies]
rayon = "1.10"
""")
            (root / "src/lib.rs").write_text("""
use rayon::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};

fn mapped<F: Sync + Fn(i32) -> u8>(n: i32, f: F) -> Vec<u8> {
    (0..n).into_par_iter().map(|x| f(x)).collect()
}

fn limited(x: i32) -> u8 {
    if x < u8::MAX as i32 { if x > u8::MIN as i32 { x as u8 } else { u8::MIN } }
    else { u8::MAX }
}

fn failing(x: i32) -> u8 { assert!(x > 0); x as u8 }

static COUNT: AtomicUsize = AtomicUsize::new(0);
fn count(x: i32) -> u8 {
    COUNT.fetch_add(1, Ordering::SeqCst);
    x as u8
}
pub fn ok(n: i32) -> Vec<u8> { mapped(n, limited) }
pub fn side_effect(n: i32) -> Vec<u8> { mapped(n, count) }
pub fn panic_on_zero(n: i32) -> Vec<u8> { mapped(n, failing) }
""")
            port = root / "port"
            translated = subprocess.run(
                [*CLI, root / "Cargo.toml", port], capture_output=True, text=True,
            )
            self.assertEqual(translated.returncode, 0, translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            funcs = {f["name"]: f for f in report["functions"]}
            self.assertIsNone(funcs["ok"]["todo"])
            rejected = [item["todo"] for item in report["instances"] if item["todo"]]
            self.assertEqual(rejected, ["unproven parallel function item"] * 2)
            for name in ("side_effect", "panic_on_zero"):
                self.assertIsNotNone(funcs[name]["todo"], name)


if __name__ == "__main__":
    unittest.main()
