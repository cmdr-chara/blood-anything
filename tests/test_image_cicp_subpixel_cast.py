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
class ImageCicpSubpixelCast(unittest.TestCase):
    def test_fixed_chunk_subpixel_casts_match_rust(self):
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
            text = text.replace("pub(crate) struct CicpRgb", "pub struct CicpRgb", 1)
            for name in [
                "subpixel_cast_rgb_to_rgba",
                "subpixel_cast_rgba_to_rgb",
                "subpixel_cast_luma_to_luma_alpha",
                "subpixel_cast_luma_alpha_to_luma",
            ]:
                text = text.replace(f"    fn {name}<", f"    pub fn {name}<", 1)
            cicp.write_text(text)

            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                """[package]
name = "image-cicp-subpixel-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = { path = "%s", default-features = false }
"""
                % patched.as_posix()
            )
            (oracle / "src/main.rs").write_text(
                """use image::metadata::cicp::CicpRgb;
fn main() {
    let mut rgb = Vec::<u16>::new();
    CicpRgb::subpixel_cast_rgb_to_rgba::<u8, u16>(&mut rgb, &[1,2,3,4,5,6,7]);
    println!("rgb={:?}", rgb);
    let mut rgba = Vec::<u8>::new();
    CicpRgb::subpixel_cast_rgba_to_rgb::<u16, u8>(&mut rgba, &[1,256,4096,65535,7,1024,32768,40000,999]);
    println!("rgba={:?}", rgba);
    let mut luma = vec![7u16];
    CicpRgb::subpixel_cast_luma_alpha_to_luma::<u8, u16>(&mut luma, &[1,2,3,4,5]);
    println!("luma={:?}", luma);
    let mut expanded = vec![9u16];
    CicpRgb::subpixel_cast_luma_to_luma_alpha::<u8, u16>(&mut expanded, &[1,2,255]);
    println!("expanded={:?}", expanded);
}
"""
            )
            run = subprocess.run(["cargo", "run", "--quiet"], cwd=oracle, capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            oracle_values = {}
            for line in run.stdout.splitlines():
                name, data = line.split("=", 1)
                oracle_values[name] = data.strip()

            port = root / "port"
            result = subprocess.run([*CLI, IMAGE / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for rust in [
                "metadata::cicp::CicpRgb::subpixel_cast_rgb_to_rgba",
                "metadata::cicp::CicpRgb::subpixel_cast_rgba_to_rgb",
                "metadata::cicp::CicpRgb::subpixel_cast_luma_to_luma_alpha",
                "metadata::cicp::CicpRgb::subpixel_cast_luma_alpha_to_luma",
            ]:
                self.assertIsNone(items[rust]["todo"], (rust, items[rust]["todo"]))

            text = (port / "port.blood").read_text()
            self.assertIn("pub fn u16_from_primitive_2", text)
            self.assertIn("pub fn u8_from_primitive_2", text)
            text += '''
impl BaTrait_color_FromPrimitive<u8> for u16 {
    fn from_primitive_Component(move x: u8) -> Self { u16_from_primitive_2(x) }
}
impl BaTrait_color_FromPrimitive<u16> for u8 {
    fn from_primitive_Component(move x: u16) -> Self { u8_from_primitive_2(x) }
}
'''
            (port / "port.blood").write_text(text)

            def blood_array(name, suffix):
                return "[" + ", ".join(part.strip() + suffix for part in oracle_values[name].strip("[]").split(",")) + "]"

            (port / "subpixel_cast_test.blood").write_text(
                f'''namespace baport

test "CICP fixed chunk subpixel casts" {{
    let rgb: Vec<u16> = []
    metadata__cicp__CicpRgb_subpixel_cast_rgb_to_rgba<u8, u16>(mut rgb, [1u8,2u8,3u8,4u8,5u8,6u8,7u8])
    assert rgb == {blood_array("rgb", "u16")}
    let rgba: Vec<u8> = []
    metadata__cicp__CicpRgb_subpixel_cast_rgba_to_rgb<u16, u8>(mut rgba, [1u16,256u16,4096u16,65535u16,7u16,1024u16,32768u16,40000u16,999u16])
    assert rgba == {blood_array("rgba", "u8")}
    let luma: Vec<u16> = [7u16]
    metadata__cicp__CicpRgb_subpixel_cast_luma_alpha_to_luma<u8, u16>(mut luma, [1u8,2u8,3u8,4u8,5u8])
    assert luma == {blood_array("luma", "u16")}
    let expanded: Vec<u16> = [9u16]
    metadata__cicp__CicpRgb_subpixel_cast_luma_to_luma_alpha<u8, u16>(mut expanded, [1u8,2u8,255u8])
    assert expanded == {blood_array("expanded", "u16")}
}}
'''
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "subpixel_cast_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()
