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
IMAGEPROC_ENV = os.environ.get("BA_IMAGEPROC_CHECKOUT")
IMAGEPROC = Path(IMAGEPROC_ENV) if IMAGEPROC_ENV else None


def installed():
    return (
        IMAGEPROC is not None
        and IMAGEPROC.exists()
        and shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and the pinned imageproc checkout")
class ImageprocMirOracle(unittest.TestCase):
    def test_verified_mir_pixel_bodies_have_native_oracles(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            self.assertIsNotNone(IMAGEPROC)
            result = subprocess.run(
                [*CLI, IMAGEPROC / "Cargo.toml", port],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "image__ImageBuffer_P__std__vec__Vec__P_as_image__Pixel___Subpixel___get_pixel_or_extend",
                "inside",
                "sum_image_pixels",
                "image__Luma_T__data",
            ]:
                self.assertIsNone(items[name]["todo"], name)
            # Rgb and Rgba need the private Enlargeable bound through their
            # Pixel impl. The caller only assumes Rgb<T>: Pixel, so using the
            # impl without proving that bound would be circular.
            for name in ["image__Rgb_T__data", "image__Rgba_T__data"]:
                self.assertEqual(items[name]["todo"], "method image::Pixel::channels", name)

            shutil.copy(ROOT / "benchmarks/imageproc_mir_oracle.blood", port / "mir_oracle.blood")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            diagnostics = json.loads(check.stdout)["diagnostics"]
            self.assertEqual(diagnostics, [])

            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "mir_oracle.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=2 passed=2 failed=0", native.stdout + native.stderr)


    def test_projected_subpixel_callback_mutation_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                """[package]
name = "imageproc-map-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
imageproc = { path = "%s", default-features = false }
image = { version = "0.25.8", default-features = false }
"""
                % IMAGEPROC.as_posix()
            )
            (oracle / "src/main.rs").write_text(
                """use image::{ImageBuffer, Luma};
use imageproc::map::map_subpixels_mut;

fn main() {
    let mut image = ImageBuffer::<Luma<u32>, Vec<u32>>::from_vec(2, 2, vec![1, 4, 9, 16]).unwrap();
    map_subpixels_mut(&mut image, |x| x + 10);
    println!("normal={:?}", image.as_raw());
    let mut zero = ImageBuffer::<Luma<u32>, Vec<u32>>::from_vec(0, 0, vec![]).unwrap();
    map_subpixels_mut(&mut zero, |x| x + 10);
    println!("zero={:?}", zero.as_raw());
}
"""
            )
            run = subprocess.run(
                ["cargo", "run", "--quiet"],
                cwd=oracle,
                capture_output=True,
                text=True,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            values = {}
            for line in run.stdout.splitlines():
                name, data = line.split("=", 1)
                values[name] = data.strip()
            self.assertEqual(set(values), {"normal", "zero"})

            port = root / "port"
            result = subprocess.run(
                [*CLI, IMAGEPROC / "Cargo.toml", port],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            item = next(item for item in report["functions"] if item["name"] == "map_subpixels_mut")
            self.assertIsNone(item["todo"])

            blood = (ROOT / "benchmarks/imageproc_mir_oracle.blood").read_text()
            blood += """
fn add_ten(x: u32) -> u32 { x + 10 }

test "projected callback mutates backing and handles zero dimensions" {
    let image = luma_image(2, 2, move [1, 4, 9, 16])
    map_subpixels_mut<u32, Ext_image__Luma<u32>>(mut image, add_ten)
    assert image.data == %s

    let zero = luma_image(0, 0, move [])
    map_subpixels_mut<u32, Ext_image__Luma<u32>>(mut zero, add_ten)
    assert zero.data == %s
}
""" % (values["normal"], values["zero"])
            (port / "map_mut_oracle.blood").write_text(blood)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "callback-check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "callback-test-db"), "test", "--engine", "native", "map_mut_oracle.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=3 passed=3 failed=0", native.stdout + native.stderr)

    def test_projected_callback_rejects_mutable_input(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "probe"
            (probe / "src").mkdir(parents=True)
            (probe / "Cargo.toml").write_text(
                """[package]
name = "projected-callback-negative"
version = "0.1.0"
edition = "2021"

[dependencies]
image = { version = "0.25.8", default-features = false }
"""
            )
            (probe / "src/lib.rs").write_text(
                """use image::Pixel;

pub fn apply<P: Pixel, F: Fn(P::Subpixel) -> P::Subpixel>(x: P::Subpixel, f: F) -> P::Subpixel {
    f(x)
}

pub fn mutcb<P: Pixel, F: Fn(&mut P::Subpixel) -> P::Subpixel>(x: P::Subpixel, f: F) -> P::Subpixel {
    let mut y = x;
    f(&mut y)
}

pub fn unused_output<P: Pixel, F: Fn(u8) -> P::Subpixel>(_f: F) -> u8 { 0 }
"""
            )
            out = root / "out"
            result = subprocess.run(
                [*CLI, probe / "Cargo.toml", out],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((out / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["apply"]["todo"])
            self.assertIsNone(items["unused_output"]["todo"])
            self.assertEqual(items["mutcb"]["todo"], "unsupported function parameter")
            blood = (out / "port.blood").read_text()
            self.assertIn(
                "pub fn unused_output<P_Subpixel: Copy, P: Copy + BaTrait_image_Pixel<P_Subpixel>>(_f: (u8) -> P_Subpixel) -> u8",
                blood,
            )


if __name__ == "__main__":
    unittest.main()
