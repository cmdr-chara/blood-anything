"""Direct Rust/Blood comparison for real imageproc map_enumerated_pixels."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed
from test_imageproc_compute_intensity import WITNESSES

OWNED_WITNESSES = r'''
impl BaOwned_BaTrait_image_Pixel_channels<u8> for Ext_image__Luma<u8> {
    fn snapshot(p: Self) -> Vec<u8> { [p.field0[0]] }
}
impl BaOwned_BaTrait_image_Pixel_channels<u8> for Ext_image__Rgb<u8> {
    fn snapshot(p: Self) -> Vec<u8> { [p.field0[0], p.field0[1], p.field0[2]] }
}
'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocMapEnumeratedPixels(unittest.TestCase):
    def test_map_enumerated_pixels_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        source = (checkout / "src/map.rs").read_text()
        start = source.index("pub fn map_enumerated_pixels")
        end = source.index("#[doc=generate_mut_doc_comment!(\"map_enumerated_pixels\")]", start)
        body = source[start:end].strip()

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["map_enumerated_pixels"]["todo"], items["map_enumerated_pixels"]["todo"])
            generated = (port / "port.blood").read_text()
            self.assertIn("let baGridX: u32 = 0u32", generated)
            self.assertIn("BaTrait_image_Pixel.from_slice<P>(baChunk)", generated)
            function_body = generated[generated.index("pub fn map_enumerated_pixels<"):]
            conversion = function_body.index("BaTrait_image_Pixel.from_slice<P>(baChunk)")
            increment = function_body.index("baGridX = baGridX + 1u32")
            self.assertLess(increment, conversion)

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "imageproc-enumerated-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
''')
            (root / "src/main.rs").write_text('''
use imageproc::definitions::Image;
use imageproc::image::{ImageBuffer, Luma, Pixel};

''' + body + r'''

fn blood_u8s(values: &[u8]) -> String {
    values.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}
fn print_case(case: usize, width: u32, height: u32) {
    let image = Image::<Luma<u8>>::from_fn(width, height, |x, y| {
        Luma([((x * 47 + y * 29 + x * y * 11 + width * 7 + height * 13 + 5) % 251) as u8])
    });
    println!(
        "    let input{case} = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{ width: {width}u32, height: {height}u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{}] }}",
        blood_u8s(image.as_raw())
    );
    println!("    let out{case} = map_enumerated_pixels<u8, Ext_image__Luma<u8>, u8, Ext_image__Luma<u8>>(input{case}, {{ (x: u32, y: u32, p: Ext_image__Luma<u8>) -> Ext_image__Luma<u8> => {{");
    println!("        let base: u32 = p.field0[0].to_u32()");
    println!("        let value = ((base + x + (y * 3u32)) % 251u32).to_u8()");
    println!("        Ext_image__Luma<u8> {{ field0: [value] }}");
    println!("    }} }})");
    let mapped = map_enumerated_pixels(&image, |x, y, p| {
        Luma([((u32::from(p[0]) + x + y * 3) % 251) as u8])
    });
    println!("    assert out{case}.width == {}u32", mapped.width());
    println!("    assert out{case}.height == {}u32", mapped.height());
    println!("    assert out{case}.data.len() == {}u64", mapped.as_raw().len());
    for (index, value) in mapped.as_raw().iter().enumerate() {
        println!("    assert out{case}.data[{index}] == {value}u8");
    }
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}map enumerated pixels coordinates\u{22} {{");
    for (case, width, height) in [
        (0usize, 0u32, 0u32),
        (1, 0, 2),
        (2, 3, 0),
        (3, 1, 1),
        (4, 1, 4),
        (5, 4, 1),
        (6, 2, 2),
        (7, 4, 3),
    ] {
        print_case(case, width, height);
    }
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            (port / "port.blood").write_text(generated + WITNESSES + OWNED_WITNESSES)
            (port / "map_enumerated_test.blood").write_text(oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            verdict = json.loads(check.stdout)
            self.assertTrue(verdict["ok"])
            self.assertEqual(verdict["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "map_enumerated_test.blood", "--engine", "native", "--db", root / "native.db"],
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
