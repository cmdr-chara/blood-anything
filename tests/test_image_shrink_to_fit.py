"""Direct Rust/Blood comparison for image's real shrink_to_fit bodies."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, ROOT, installed


PIXEL_WITNESS = '''
impl BaTrait_traits_Pixel<u8> for Luma<u8> {
    fn channels(p: Self) -> [u8] { p.field0[..] }
    fn CHANNEL_COUNT() -> u8 { 1u8 }
    fn HAS_ALPHA() -> bool { false }
    fn apply(mut arg0: Luma<u8>, arg1: (u8) -> u8) -> () { arg0.field0[0] = arg1(arg0.field0[0]) }
    fn apply2(mut arg0: Luma<u8>, arg1: Luma<u8>, arg2: (u8, u8) -> u8) -> () { arg0.field0[0] = arg2(arg0.field0[0], arg1.field0[0]) }
    fn apply_with_alpha(mut arg0: Luma<u8>, arg1: (u8) -> u8, arg2: (u8) -> u8) -> () { arg0.field0[0] = arg1(arg0.field0[0]) }
    fn apply_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(mut arg0: Luma<u8>, arg1: (u8) -> u8, arg2: (move u8) -> u8) -> () { arg0.field0[0] = arg1(arg0.field0[0]) }
    fn broadcast(move arg0: u8) -> Luma<u8> { Luma<u8> { field0: [arg0] } }
    fn from_slice(arg0: [u8]) -> Luma<u8> { assert arg0.len() == 1
        Luma<u8> { field0: [arg0[0]] } }
    fn map_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(arg0: Luma<u8>, arg1: (u8) -> u8, arg2: (move u8) -> u8) -> Luma<u8> { Luma<u8> { field0: [arg1(arg0.field0[0])] } }
    fn subpixel_DEFAULT_MAX_VALUE() -> u8 { 255u8 }
    fn subpixel_zero() -> u8 { 0u8 }
    fn to_luma_alpha(arg0: Luma<u8>) -> LumaA<u8> { LumaA<u8> { field0: [arg0.field0[0], 255u8] } }
}
'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageShrinkToFit(unittest.TestCase):
    def test_real_generic_instance_and_dynamic_caller_match_rust(self):
        checkout = IMAGE.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/image"])
        buffer_source = (checkout / "src/images/buffer.rs").read_text()
        dynamic_source = (checkout / "src/images/dynimage.rs").read_text()
        self.assertIn("self.data.truncate(need);", buffer_source)
        self.assertIn("self.data.shrink_to_fit();", buffer_source)
        self.assertIn("pub fn shrink_to_fit(&mut self)", dynamic_source)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run([*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            generic = "images__buffer__ImageBuffer_P__std__vec__Vec__P_as_traits__Pixel___Subpixel___shrink_to_fit"
            dynamic = "images__dynimage__DynamicImage_shrink_to_fit"
            self.assertIsNone(functions[generic]["todo"], functions[generic]["todo"])
            self.assertIsNone(functions[dynamic]["todo"], functions[dynamic]["todo"])
            instances = {item["name"]: item for item in report["instances"]}
            for pixel in ["Luma_u8", "Rgb_u16", "Rgba_u8"]:
                name = generic + "__color__" + pixel + "_"
                self.assertIsNone(instances[name]["todo"], (name, instances[name]["todo"]))

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "image-shrink-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = {{ path = {json.dumps(str(checkout))} }}
''')
            (root / "src/main.rs").write_text('''
use image::{DynamicImage, ImageBuffer, Luma, Rgb, Rgba};
fn main() {
    let mut gray = ImageBuffer::<Luma<u8>, Vec<u8>>::from_raw(2, 1, vec![7u8, 9, 11, 13]).unwrap();
    gray.shrink_to_fit();
    println!("gray {}", gray.into_raw().iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","));
    let mut rgb = ImageBuffer::<Rgb<u16>, Vec<u16>>::from_raw(1, 1, vec![1u16, 2, 3, 4, 5]).unwrap();
    rgb.shrink_to_fit();
    println!("rgb {}", rgb.into_raw().iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","));
    let rgba = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(1, 1, vec![9u8, 8, 7, 6, 5]).unwrap();
    let mut dynamic = DynamicImage::ImageRgba8(rgba);
    dynamic.shrink_to_fit();
    if let DynamicImage::ImageRgba8(shrunk) = dynamic {
        println!("dyn {}", shrunk.into_raw().iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","));
    }
}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet", "--release"], cwd=root, capture_output=True, text=True, timeout=240
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            rows = {}
            for line in oracle.stdout.splitlines():
                tag, values = line.split(" ", 1)
                rows[tag] = [int(x) for x in values.split(",") if x]
            self.assertEqual(rows["gray"], [7, 9])
            self.assertEqual(rows["rgb"], [1, 2, 3])
            self.assertEqual(rows["dyn"], [9, 8, 7, 6])

            def assertions(prefix, values, scalar):
                return "\n".join(
                    [f"    assert {prefix}.len() == {len(values)}"]
                    + [f"    assert {prefix}[{index}] == {value}{scalar}" for index, value in enumerate(values)]
                )

            test = f'''namespace baport
{PIXEL_WITNESS}
test "image shrink to fit" {{
    let cicp = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}
    let generic = ImageBuffer<Luma<u8>, Vec<u8>> {{ width: 2u32, height: 1u32, _phantom: (), color: cicp, data: [7u8, 9u8, 11u8, 13u8] }}
    images__buffer__ImageBuffer_P__std__vec__Vec__P_as_traits__Pixel___Subpixel___shrink_to_fit<u8, Luma<u8>>(mut generic)
{assertions("generic.data", rows["gray"], "u8")}
    let direct = ImageBuffer<Rgb<u16>, Vec<u16>> {{ width: 1u32, height: 1u32, _phantom: (), color: cicp, data: [1u16, 2u16, 3u16, 4u16, 5u16] }}
    images__buffer__ImageBuffer_P__std__vec__Vec__P_as_traits__Pixel___Subpixel___shrink_to_fit__color__Rgb_u16_(mut direct)
{assertions("direct.data", rows["rgb"], "u16")}
    let rgba = ImageBuffer<Rgba<u8>, Vec<u8>> {{ width: 1u32, height: 1u32, _phantom: (), color: cicp, data: [9u8, 8u8, 7u8, 6u8, 5u8] }}
    let dynamic = DynamicImage.ImageRgba8 {{ field0: rgba }}
    images__dynimage__DynamicImage_shrink_to_fit(mut dynamic)
    match dynamic {{ .ImageRgba8 {{ field0: shrunk }} => {{
{assertions("shrunk.data", rows["dyn"], "u8")}
    }}, _ => {{ assert false }} }}
}}
'''
            (port / "shrink_test.blood").write_text(test)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "shrink_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2200:])
            self.assertIn("executed=1 passed=1", output)


if __name__ == "__main__":
    unittest.main()
