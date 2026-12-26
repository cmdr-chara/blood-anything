import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
IMAGE_ENV = os.environ.get("BA_IMAGE_CHECKOUT")
IMAGE = Path(IMAGE_ENV) if IMAGE_ENV else None


def installed():
    return (
        IMAGE is not None
        and IMAGE.exists()
        and shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and the pinned image checkout")
class ImageCicpZip(unittest.TestCase):
    def test_clamp_rgb_rgba_direct_generics_match_rust_extremes(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            patched = root / "patched-image"
            patched.mkdir()
            shutil.copytree(IMAGE / "src", patched / "src")
            for name in ["Cargo.toml", "Cargo.lock", "README.md", "LICENSE-APACHE", "LICENSE-MIT"]:
                source = IMAGE / name
                if source.exists():
                    shutil.copy(source, patched / name)
            metadata = patched / "src/metadata.rs"
            metadata.write_text(metadata.read_text().replace("pub(crate) mod cicp", "pub mod cicp", 1))
            cicp = patched / "src/metadata/cicp.rs"
            text = cicp.read_text()
            text = text.replace("pub(crate) trait ColorComponentForCicp", "pub trait ColorComponentForCicp", 1)
            for name in ["clamp_rgb", "clamp_rgba", "clamp_rgb_luma", "expand_luma_rgba", "clamp_rgba_luma"]:
                text = text.replace(f"pub(crate) fn {name}<", f"pub fn {name}<", 1)
            cicp.write_text(text)
            lib = patched / "src/lib.rs"
            lib.write_text(lib.read_text()
                .replace("mod traits;", "pub mod traits;", 1)
                .replace("mod primitive_sealed;", "pub mod primitive_sealed;", 1))
            primitive = patched / "src/primitive_sealed.rs"
            primitive.write_text(primitive.read_text().replace(
                "pub(crate) trait BgraSwizzle", "pub trait BgraSwizzle", 1
            ))
            traits = patched / "src/traits.rs"
            traits.write_text(traits.read_text().replace("pub(crate) mod private", "pub mod private", 1))
            text = cicp.read_text()
            text = text.replace("pub(crate) struct CicpRgb", "pub struct CicpRgb", 1)
            text = text.replace("    fn cast_pixels_by_fallback<", "    pub fn cast_pixels_by_fallback<", 1)
            cicp.write_text(text)

            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                """[package]
name = "image-cicp-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = { path = "%s", default-features = false }
"""
                % patched.as_posix()
            )
            (oracle / "src/main.rs").write_text(
                """use image::metadata::cicp::{CicpRgb, CicpTransform};
use image::traits::private::LayoutWithColor;
use image::primitive_sealed::BgraSwizzle;

fn main() {
    let mut channels = [1u8,2,3,4,5,6,7,8,9];
    u8::swizzle_rgb_bgr(&mut channels);
    println!("bgr={:?}", channels);
    let mut wide = [1u16,2,3,4,5,6,7,8,9];
    u16::swizzle_rgba_bgra(&mut wide);
    println!("bgra={:?}", wide);
    channels.copy_within(0..5, 2);
    println!("copied={:?}", channels);
    let input = [-1.0f32, 0.0, 0.5, 1.0, 2.0, 1000000.0];
    let mut rgb = [9u8; 6];
    CicpTransform::clamp_rgb::<u8>(&input, &mut rgb);
    println!("rgb={:?}", rgb);
    let mut rgba = [7u8; 8];
    CicpTransform::clamp_rgba::<u8>(&input[..4], &mut rgba);
    println!("rgba={:?}", rgba);
    let luma_input = [1.0f32, 0.0, 0.0, 2.0, -1.0, 1000000.0, 0.75];
    let mut luma = [9u8; 4];
    CicpTransform::clamp_rgb_luma::<u8>(&luma_input, &mut luma, [0.5, 0.25, 0.25]);
    println!("luma={:?}", luma);
    let mut short = [7u8; 1];
    CicpTransform::clamp_rgb_luma::<u8>(&luma_input, &mut short, [0.5, 0.25, 0.25]);
    println!("short={:?}", short);
    let pairs = [10u8, 200, 20, 128, 30, 255];
    let mut expanded = [0.0f32; 12];
    CicpTransform::expand_luma_rgba::<u8>(&pairs, &mut expanded);
    println!("expanded={:?}", expanded);
    let mut expanded_short = [0.0f32; 8];
    CicpTransform::expand_luma_rgba::<u8>(&pairs, &mut expanded_short);
    println!("expanded_short={:?}", expanded_short);
    let rgba_luma_input = [1.0f32, 0.0, 0.0, 0.5, 2.0, -1.0, 1000000.0, 0.75];
    let mut rgba_luma = [9u8; 4];
    CicpTransform::clamp_rgba_luma::<u8>(&rgba_luma_input, &mut rgba_luma, [0.5, 0.25, 0.25]);
    println!("rgba_luma={:?}", rgba_luma);
    let mut rgba_short = [7u8; 2];
    CicpTransform::clamp_rgba_luma::<u8>(&rgba_luma_input, &mut rgba_short, [0.5, 0.25, 0.25]);
    println!("rgba_short={:?}", rgba_short);
    let coef = [0.5, 0.25, 0.25];
    let mut rgb_to_rgba = [0u8; 8];
    CicpRgb::cast_pixels_by_fallback::<u8, u8>(&[255, 0, 0, 0, 255, 0], &mut rgb_to_rgba, LayoutWithColor::Rgb, LayoutWithColor::Rgba, coef);
    println!("fallback_rgb_to_rgba={:?}", rgb_to_rgba);
    let mut rgba_to_rgb = [0u8; 6];
    CicpRgb::cast_pixels_by_fallback::<u8, u8>(&[255, 0, 0, 128, 0, 255, 0, 64], &mut rgba_to_rgb, LayoutWithColor::Rgba, LayoutWithColor::Rgb, coef);
    println!("fallback_rgba_to_rgb={:?}", rgba_to_rgb);
    let mut rgb_to_luma = [0u8; 2];
    CicpRgb::cast_pixels_by_fallback::<u8, u8>(&[255, 0, 0, 0, 255, 0], &mut rgb_to_luma, LayoutWithColor::Rgb, LayoutWithColor::Luma, coef);
    println!("fallback_rgb_to_luma={:?}", rgb_to_luma);
    let mut rgba_to_luma_alpha = [0u8; 4];
    CicpRgb::cast_pixels_by_fallback::<u8, u8>(&[255, 0, 0, 128, 0, 255, 0, 64], &mut rgba_to_luma_alpha, LayoutWithColor::Rgba, LayoutWithColor::LumaAlpha, coef);
    println!("fallback_rgba_to_luma_alpha={:?}", rgba_to_luma_alpha);
}
"""
            )
            run = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=oracle, capture_output=True, text=True
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            values = {}
            for line in run.stdout.splitlines():
                name, data = line.split("=", 1)
                values[name] = data.strip()
            self.assertEqual(
                set(values),
                {
                    "bgr", "bgra", "copied",
                    "rgb", "rgba", "luma", "short", "expanded", "expanded_short", "rgba_luma", "rgba_short",
                    "fallback_rgb_to_rgba", "fallback_rgba_to_rgb", "fallback_rgb_to_luma", "fallback_rgba_to_luma_alpha",
                },
            )

            port = root / "port"
            result = subprocess.run(
                [*CLI, IMAGE / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertTrue(any(item["rust"].endswith("::from_pixel") and item["todo"]
                                for item in report["functions"]))
            for name in [
                "metadata__cicp__CicpTransform_clamp_rgb",
                "metadata__cicp__CicpTransform_clamp_rgba",
                "metadata__cicp__CicpTransform_clamp_rgb_luma",
                "metadata__cicp__CicpTransform_expand_luma_rgba",
                "metadata__cicp__CicpTransform_clamp_rgba_luma",
                "metadata__cicp__CicpRgb_cast_pixels_by_fallback",
                "metadata__cicp__CicpTransform_expand_rgb",
                "metadata__cicp__CicpTransform_expand_rgba",
                "ycbcr_to_rgb8",
            ]:
                self.assertIsNone(items[name]["todo"], name)

            blood_values = {}
            for name, data in values.items():
                suffix = "f32" if name.startswith("expanded") else "u8"
                if name == "bgra":
                    suffix = "u16"
                blood_values[name] = "[" + ", ".join(
                    f"{part.strip()}{suffix}" for part in data.strip("[]").split(",")
                ) + "]"
            (port / "cicp_zip_oracle.blood").write_text(
                """
namespace baport

test "cicp clamp zip right mutable direct generics" {
    let channels = [1u8,2u8,3u8,4u8,5u8,6u8,7u8,8u8,9u8]
    swizzle_rgb_bgr<u8>(mut channels)
    assert channels == %(bgr)s
    let specialized = [1u8,2u8,3u8,4u8,5u8,6u8,7u8,8u8,9u8]
    swizzle_rgb_bgr__u8(mut specialized)
    assert specialized == %(bgr)s
    let wide = [1u16,2u16,3u16,4u16,5u16,6u16,7u16,8u16,9u16]
    swizzle_rgba_bgra<u16>(mut wide)
    assert wide == %(bgra)s
    copy_within<u8>(mut channels, 0, 5, 2)
    assert channels == %(copied)s
    let rgb = [9u8, 9u8, 9u8, 9u8, 9u8, 9u8]
    metadata__cicp__CicpTransform_clamp_rgb<u8>([-1.0f32, 0.0f32, 0.5f32, 1.0f32, 2.0f32, 1000000.0f32], mut rgb)
    assert rgb == %(rgb)s
    let rgba = [7u8, 7u8, 7u8, 7u8, 7u8, 7u8, 7u8, 7u8]
    metadata__cicp__CicpTransform_clamp_rgba<u8>([-1.0f32, 0.0f32, 0.5f32, 1.0f32], mut rgba)
    assert rgba == %(rgba)s
    let luma = [9u8, 9u8, 9u8, 9u8]
    metadata__cicp__CicpTransform_clamp_rgb_luma<u8>([1.0f32, 0.0f32, 0.0f32, 2.0f32, -1.0f32, 1000000.0f32, 0.75f32], mut luma, [0.5f32, 0.25f32, 0.25f32])
    assert luma == %(luma)s
    let short = [7u8]
    metadata__cicp__CicpTransform_clamp_rgb_luma<u8>([1.0f32, 0.0f32, 0.0f32, 2.0f32, -1.0f32, 1000000.0f32, 0.75f32], mut short, [0.5f32, 0.25f32, 0.25f32])
    assert short == %(short)s
    let expanded = [0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32]
    metadata__cicp__CicpTransform_expand_luma_rgba<u8>([10u8, 200u8, 20u8, 128u8, 30u8, 255u8], mut expanded)
    assert expanded == %(expanded)s
    let expanded_short = [0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32]
    metadata__cicp__CicpTransform_expand_luma_rgba<u8>([10u8, 200u8, 20u8, 128u8, 30u8, 255u8], mut expanded_short)
    assert expanded_short == %(expanded_short)s
    let rgba_luma = [9u8, 9u8, 9u8, 9u8]
    metadata__cicp__CicpTransform_clamp_rgba_luma<u8>([1.0f32, 0.0f32, 0.0f32, 0.5f32, 2.0f32, -1.0f32, 1000000.0f32, 0.75f32], mut rgba_luma, [0.5f32, 0.25f32, 0.25f32])
    assert rgba_luma == %(rgba_luma)s
    let rgba_short = [7u8, 7u8]
    metadata__cicp__CicpTransform_clamp_rgba_luma<u8>([1.0f32, 0.0f32, 0.0f32, 0.5f32, 2.0f32, -1.0f32, 1000000.0f32, 0.75f32], mut rgba_short, [0.5f32, 0.25f32, 0.25f32])
    assert rgba_short == %(rgba_short)s
    let fb_rgb_to_rgba = [0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8]
    metadata__cicp__CicpRgb_cast_pixels_by_fallback<u8, u8>([255u8, 0u8, 0u8, 0u8, 255u8, 0u8], mut fb_rgb_to_rgba, .Rgb, .Rgba, [0.5f32, 0.25f32, 0.25f32])
    assert fb_rgb_to_rgba == %(fallback_rgb_to_rgba)s
    let fb_rgba_to_rgb = [0u8, 0u8, 0u8, 0u8, 0u8, 0u8]
    metadata__cicp__CicpRgb_cast_pixels_by_fallback<u8, u8>([255u8, 0u8, 0u8, 128u8, 0u8, 255u8, 0u8, 64u8], mut fb_rgba_to_rgb, .Rgba, .Rgb, [0.5f32, 0.25f32, 0.25f32])
    assert fb_rgba_to_rgb == %(fallback_rgba_to_rgb)s
    let fb_rgb_to_luma = [0u8, 0u8]
    metadata__cicp__CicpRgb_cast_pixels_by_fallback<u8, u8>([255u8, 0u8, 0u8, 0u8, 255u8, 0u8], mut fb_rgb_to_luma, .Rgb, .Luma, [0.5f32, 0.25f32, 0.25f32])
    assert fb_rgb_to_luma == %(fallback_rgb_to_luma)s
    let fb_rgba_to_luma_alpha = [0u8, 0u8, 0u8, 0u8]
    metadata__cicp__CicpRgb_cast_pixels_by_fallback<u8, u8>([255u8, 0u8, 0u8, 128u8, 0u8, 255u8, 0u8, 64u8], mut fb_rgba_to_luma_alpha, .Rgba, .LumaAlpha, [0.5f32, 0.25f32, 0.25f32])
    assert fb_rgba_to_luma_alpha == %(fallback_rgba_to_luma_alpha)s
}
"""
                % blood_values
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "cicp-check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "cicp-test-db"), "test", "--engine", "native", "cicp_zip_oracle.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)

    def test_generic_array_chunks_reject_noncopy_and_wide_elements(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "probe.rs"
            source.write_text(
                r'''
pub struct Owned(pub String);
pub fn read_owned(input: &[Owned]) -> usize {
    let mut total = 0;
    for pix in input.as_chunks::<2>().0.iter() {
        total += pix[0].0.len() + pix[1].0.len();
    }
    total
}
pub fn write_owned(input: &[f32], output: &mut [Owned]) {
    for (x, pix) in input.as_chunks::<2>().0.iter().zip(output.as_chunks_mut::<1>().0.iter_mut()) {
        pix[0] = Owned(x[0].to_string());
    }
}
pub fn read_wide(input: &[u128]) -> u128 {
    let mut total = 0;
    for pix in input.as_chunks::<2>().0.iter() {
        total += pix[0] + pix[1];
    }
    total
}
'''
            )
            port = root / "port"
            result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["read_owned"]["todo"], "method core::slice::<impl [T]>::as_chunks")
            self.assertIsNotNone(items["write_owned"]["todo"])
            self.assertEqual(items["read_wide"]["todo"], "method core::slice::<impl [T]>::as_chunks")

    def test_zip_right_mutable_rejects_non_indexable_other_side(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "probe.rs"
            source.write_text(
                r'''
pub fn bad_zip_mapped(input: &[u8], output: &mut [u8]) {
    for (component, out) in input.iter().map(|x| x + 1).zip(output) {
        *out = component;
    }
}
'''
            )
            port = root / "port"
            result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["bad_zip_mapped"]["todo"], "zip iterable")


if __name__ == "__main__":
    unittest.main()
