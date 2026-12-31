"""Exercise both translated sampling passes against imageops::resize."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_colorops_copies import samples, witnesses
from test_image_resize_dimensions import CLI, IMAGE, ROOT, TOOLCHAIN, installed
from witness_stubs import complete


FILTERS = [
    ("Nearest", 0), ("Triangle", 1), ("CatmullRom", 2), ("Gaussian", 3), ("Lanczos3", 3)
]
CASES = [(w, h, tag, method, support) for w, h in [(4, 5), (1, 2)]
         for tag, (method, support) in enumerate(FILTERS)]
DATA = ", ".join(samples("u8", 4 * 2 * 3))


def rust_oracle():
    lines = [
        "use image::{RgbaImage, imageops::{resize, FilterType}};",
        "fn main() {",
        f"    let image = RgbaImage::from_raw(2, 3, vec![{DATA}]).unwrap();",
    ]
    for width, height, _, method, _ in CASES:
        lines.append(
            f'    println!("{{:?}}", resize(&image, {width}, {height}, FilterType::{method}).into_raw());'
        )
    return "\n".join(lines + ["}"])


ADAPTERS = """
layer Reserve: BaVecReserve_u64 {
    fn exact(mut source: Vec<u64>, size: u64, align: u64, additional: u64) -> std.Result<(), Ext_std__collections__TryReserveError> {
        assert source.len() == 0 && size == 8 && align == 8
        let items = std.buf.filled<u64>(additional, 0u64)
        items.truncate(0)
        source = std.Vec<u64> { items: items }
        .Ok(())
    }
}
impl BaTrait_primitive_sealed_NearestFrom<f32> for u8 {
    fn clamp_nearest_from_T(move v: f32) -> u8 { u8_clamp_nearest_from(v) }
    fn nearest_from_T(move v: f32) -> u8 { u8_nearest_from(v) }
}
"""


def blood_case(case, expected):
    width, height, tag, method, support = case
    return f'''test "resize {width} {height} {method}" {{
    provide {{ BaFfi, Reserve }} {{
        let data: Vec<u8> = [{DATA}]
        let image: ImageBuffer<Rgba<u8>, Vec<u8>> = match images__buffer__ImageBuffer_P__Container__from_raw__color__Rgba_u8__std__vec__Vec_u8_(2u32, 3u32, move data) {{
            .Some(value) => value, .None => {{ assert false }}
        }}
        let filter: Filter = Filter {{ kernel: BaCallback_Filter_kernel.Item{tag}, support: {support}.0f32 }}
        let middle: ImageBuffer<Rgba<f32>, Vec<f32>> = vertical_sample<ImageBuffer<Rgba<u8>, Vec<u8>>, Rgba<u8>, u8>(image, {height}u32, mut filter)
        let out: ImageBuffer<Rgba<u8>, Vec<u8>> = horizontal_sample<Rgba<u8>, u8>(middle, {width}u32, mut filter)
        let want: Vec<u8> = {expected}
        assert out.width == {width}u32 && out.height == {height}u32
        assert out.data == want
    }}
}}'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageSamplingPasses(unittest.TestCase):
    def test_scale_matches_rust(self):
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=IMAGE, text=True)
        self.assertEqual(head.strip(), pinned["image-rs/image"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                '[package]\nname = "image-resize-oracle"\nversion = "0.1.0"\nedition = "2021"\n\n'
                f'[dependencies]\nimage = {{ path = "{IMAGE.resolve().as_posix()}", default-features = false }}\n'
            )
            (oracle / "src/main.rs").write_text(rust_oracle())
            expected = subprocess.check_output(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], cwd=oracle, text=True,
            ).splitlines()
            self.assertEqual(len(expected), len(CASES))
            port = root / "port"
            result = subprocess.run([*CLI, IMAGE / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, (result.stdout + result.stderr)[-3000:])
            functions = json.loads((port / "translation.json").read_text())["functions"]
            for name in ("vertical_sample", "horizontal_sample"):
                item = next(f for f in functions if f["rust"] == "imageops::sample::" + name)
                self.assertIsNone(item["todo"], item)
            # Both passes are crate-private. Keep the tests with their definitions.
            file = port / "port.blood"
            adapters = complete(file.read_text(), witnesses() + ADAPTERS)
            with file.open("a") as out:
                out.write("\n" + adapters + "\n")
                for case, want in zip(CASES, expected):
                    out.write(blood_case(case, want) + "\n")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db"],
                cwd=port, capture_output=True, text=True,
                env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            log = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, log[-3000:])
            count = len(CASES)
            self.assertIn(f"picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0", log)
