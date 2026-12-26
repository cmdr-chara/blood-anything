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
            for name in ["clamp_rgb", "clamp_rgba", "clamp_rgb_luma"]:
                text = text.replace(f"pub(crate) fn {name}<", f"pub fn {name}<", 1)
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
                """use image::metadata::cicp::CicpTransform;

fn main() {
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
            self.assertEqual(set(values), {"rgb", "rgba", "luma", "short"})

            port = root / "port"
            result = subprocess.run(
                [*CLI, IMAGE / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "metadata__cicp__CicpTransform_clamp_rgb",
                "metadata__cicp__CicpTransform_clamp_rgba",
                "metadata__cicp__CicpTransform_clamp_rgb_luma",
                "metadata__cicp__CicpTransform_expand_rgb",
                "metadata__cicp__CicpTransform_expand_rgba",
                "ycbcr_to_rgb8",
            ]:
                self.assertIsNone(items[name]["todo"], name)

            blood_values = {
                name: "[" + ", ".join(f"{part.strip()}u8" for part in data.strip("[]").split(",")) + "]"
                for name, data in values.items()
            }
            (port / "cicp_zip_oracle.blood").write_text(
                """
namespace baport

test "cicp clamp zip right mutable direct generics" {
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
