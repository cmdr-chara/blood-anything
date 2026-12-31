"""Compare the indirect Gaussian pipeline with the pinned Rust implementation."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, ROOT, TOOLCHAIN, installed


ORACLE = r"""
use image::{ImageBuffer, Luma, LumaA, Rgb, Rgba};
use image::imageops::{blur_advanced, GaussianBlurParameters};

fn main() {
    macro_rules! run {
        ($pixel:ident, $ty:ty, $n:literal) => {{
            for (w, h) in [(1, 1), (6, 4)] {
                let input: Vec<$ty> = (0..w*h*$n)
                    .map(|x| ((x * 29 + 5) % 241) as $ty).collect();
                let img = ImageBuffer::<$pixel<$ty>, _>::from_raw(w, h, input).unwrap();
                let params = GaussianBlurParameters::new_anisotropic_kernel_size(3., 5.);
                let out = blur_advanced(&img, params);
                println!("{} {} {w} {h} {:?} {:?}", stringify!($pixel), stringify!($ty),
                         img.as_raw(), out.as_raw());
            }
        }};
    }
    run!(Luma, u8, 1);
    run!(LumaA, u16, 2);
    run!(Rgb, f32, 3);
    run!(Rgba, u8, 4);
}
"""


def blood_case(line):
    pixel, ty, w, h, values = line.split(" ", 4)
    raw, expected = values.split("] [")
    constructor = (
        "images__buffer__ImageBuffer_P__std__vec__Vec__P_as_traits__Pixel___Subpixel___new__color__"
        f"{pixel}_{ty}_"
    )
    function = f"blur_advanced__images__buffer__ImageBuffer_color__{pixel}_{ty}___std__vec__Vec_{ty}__"

    def vec(text):
        return "[" + ", ".join(x + ty for x in text.split(", ")) + "]"

    return f'''test "Gaussian {pixel} {ty} {w} {h}" {{
    let img = {constructor}({w}u32, {h}u32)
    img.data = {vec(raw[1:])}
    let params = imageops__sample__GaussianBlurParameters_new_anisotropic_kernel_size(3.0f32, 5.0f32)
    let out = provide {{ BaFfi }} {{ {function}(img, params) }}
    assert out.width == {w}u32 && out.height == {h}u32
    assert out.data == {vec(expected[:-1])}
    assert img.data == {vec(raw[1:])}
}}'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageGaussianChunks(unittest.TestCase):
    def test_gaussian_instances(self):
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=IMAGE, text=True)
        self.assertEqual(head.strip(), pinned["image-rs/image"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translation = subprocess.run(
                CLI + [IMAGE / "Cargo.toml", port], capture_output=True, text=True,
            )
            self.assertEqual(translation.returncode, 0, translation.stdout + translation.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for name, count in (("gaussian_blur_indirect_impl", 48), ("gaussian_blur_indirect", 12),
                                ("blur_advanced", 12), ("blur", 0)):
                path = "imageops::sample::" + name
                self.assertIsNone(functions[path]["todo"], path)
                found = [i for i in report["instances"] if i["rust"] == path]
                self.assertGreaterEqual(len(found), count)
                for item in found:
                    self.assertIsNone(item["todo"], (item["name"], item["todo"]))
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname = "gaussian-oracle"\nversion = "0.1.0"\nedition = "2021"\n'
                f'[dependencies]\nimage = {{ path = "{IMAGE.resolve()}", default-features = false }}\n'
            )
            (root / "src/main.rs").write_text(ORACLE)
            run = subprocess.run(
                ["cargo", "+" + TOOLCHAIN, "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(run.returncode, 0, run.stderr)
            cases = [blood_case(line) for line in run.stdout.splitlines()]
            self.assertEqual(len(cases), 8)
            (port / "gaussian.blood").write_text("namespace baport\n\n" + "\n".join(cases) + "\n")
            result = subprocess.run(
                ["blood", "test", "gaussian.blood", "--engine", "native", "--db", root / "db"],
                cwd=port, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, (result.stdout + result.stderr)[-5000:])
            self.assertIn("executed=8 passed=8 failed=0 skipped=0 refused=0",
                          result.stdout + result.stderr)

    def test_local_zip_keeps_cursor_order_and_rejects_overrides(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            source = root / "cursor.rs"
            source.write_text(r"""
pub struct Counter(pub u64);
impl Iterator for Counter {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.0 == 0 { return None; }
        self.0 -= 1;
        Some(self.0)
    }
}
pub fn consume(n: u64) -> u64 {
    let mut dst = [99u64; 7];
    let parts = dst.as_chunks_mut::<2>().0.iter_mut();
    for (x, row) in Counter(n % 7).zip(parts) {
        row[0] = x;
        if x == 3 { continue; }
        row[1] = x + 8;
    }
    dst[0] + 2 * dst[1] + 3 * dst[2] + 4 * dst[3] + 5 * dst[4] + 6 * dst[5] + dst[6]
}
pub struct Custom;
impl Iterator for Custom {
    type Item = u64;
    fn next(&mut self) -> Option<u64> { None }
    fn zip<U: IntoIterator>(self, _: U) -> std::iter::Zip<Self, U::IntoIter> {
        panic!("different adapter")
    }
}
pub fn overridden(dst: &mut [u64]) {
    for (x, row) in Custom.zip(dst.as_chunks_mut::<2>().0.iter_mut()) {
        row[0] = x;
    }
}
pub struct OwnedCursor(pub Counter);
impl Iterator for OwnedCursor {
    type Item = u64;
    fn next(&mut self) -> Option<u64> { self.0.next() }
}
impl Drop for OwnedCursor {
    fn drop(&mut self) { panic!("observable drop"); }
}
pub fn dropping(dst: &mut [u64]) {
    for (x, row) in OwnedCursor(Counter(3)).zip(dst.as_chunks_mut::<2>().0.iter_mut()) {
        row[0] = x;
    }
}
""")
            result = subprocess.run(
                CLI + [source, port, "--verify", "--edges", "--count", "20"],
                capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, (result.stdout + result.stderr)[-5000:])
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f for f in report["functions"]}
            self.assertIsNone(items["consume"]["todo"])
            self.assertIn("consume", report["verified_symbols"])
            for name in ("overridden", "dropping"):
                self.assertIsNotNone(items[name]["todo"], name)


if __name__ == "__main__":
    unittest.main()
