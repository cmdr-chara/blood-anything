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

PROBE = r'''
pub(crate) trait Sw: Sized {
    fn swizzle(pixels: &mut [Self]) {
        for pixel in pixels.as_chunks_mut::<3>().0 {
            pixel.swap(0, 2);
        }
    }
}
impl Sw for u8 {}
impl Sw for u16 {}

pub fn use_sw(pixels: &mut [u8]) { <u8 as Sw>::swizzle(pixels) }

pub fn free_generic<T: Sw>(pixels: &mut [T]) {
    for pixel in pixels.as_chunks_mut::<2>().0 {
        pixel.swap(0, 1);
    }
}

pub(crate) trait Bad: Sized {
    fn chunks(pixels: &mut [Self]) {
        for pixel in pixels.as_chunks_mut::<2>().0 {
            pixel.swap(0, 1);
        }
    }
}
pub struct Owned(pub String);
impl Bad for Owned {}
impl Bad for u8 {}

pub trait PubSw: Sized {
    fn chunks(pixels: &mut [Self]) {
        for pixel in pixels.as_chunks_mut::<2>().0 {
            pixel.swap(0, 1);
        }
    }
}
impl PubSw for u8 {}

pub fn free_pub<T: PubSw>(pixels: &mut [T]) {
    for pixel in pixels.as_chunks_mut::<2>().0 {
        pixel.swap(0, 1);
    }
}
'''


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ClosedCopyChunks(unittest.TestCase):
    def test_closed_copy_trait_matches_rust_and_open_or_noncopy_traits_stay_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "probe.rs"
            probe.write_text(PROBE)
            runner = root / "runner.rs"
            runner.write_text(
                '''include!("probe.rs");
fn main() {
    let mut rgb = [1u8, 2, 3, 4, 5, 6, 7];
    <u8 as Sw>::swizzle(&mut rgb);
    println!("rgb={:?}", rgb);
    let mut wide = [1u16, 2, 3, 4];
    <u16 as Sw>::swizzle(&mut wide);
    println!("wide={:?}", wide);
    let mut pair = [1u8, 2, 3, 4, 5];
    free_generic(&mut pair);
    println!("pair={:?}", pair);
}
'''
            )
            compile_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", str(runner), "-o", str(root / "runner")],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compile_run.returncode, 0, compile_run.stdout + compile_run.stderr)
            run = subprocess.run([str(root / "runner")], capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            oracle = {}
            for part in run.stdout.replace(", ", ",").split():
                key, value = part.split("=", 1)
                oracle[key] = value

            port = root / "port"
            result = subprocess.run([*CLI, probe, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["swizzle", "use_sw", "free_generic"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertIsNotNone(items["chunks"]["todo"])
            self.assertIsNotNone(items["free_pub"]["todo"])
            text = (port / "port.blood").read_text()
            self.assertIn("fn swizzle<BaSelf: Copy + BaTrait_Sw + std.Storable>", text)
            self.assertIn("fn free_generic<T: Copy + std.Storable>", text)

            def blood_array(name, suffix):
                return "[" + ", ".join(x.strip() + suffix for x in oracle[name].strip("[]").split(",")) + "]"

            (port / "closed_copy_test.blood").write_text(
                f'''namespace baport

test "closed Copy trait permits exact generic chunks" {{
    let direct_rgb = [1u8, 2u8, 3u8, 4u8, 5u8, 6u8, 7u8]
    swizzle<u8>(mut direct_rgb)
    assert direct_rgb == {blood_array("rgb", "u8")}
    let spec_rgb = [1u8, 2u8, 3u8, 4u8, 5u8, 6u8, 7u8]
    swizzle__u8(mut spec_rgb)
    assert spec_rgb == {blood_array("rgb", "u8")}
    let direct_wide = [1u16, 2u16, 3u16, 4u16]
    swizzle<u16>(mut direct_wide)
    assert direct_wide == {blood_array("wide", "u16")}
    let direct_pair = [1u8, 2u8, 3u8, 4u8, 5u8]
    free_generic<u8>(mut direct_pair)
    assert direct_pair == {blood_array("pair", "u8")}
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
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "closed_copy_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)

    @unittest.skipUnless(os.environ.get("BA_IMAGE_CHECKOUT"), "requires pinned image checkout")
    def test_image_bgra_swizzle_direct_generic_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            image = Path(os.environ["BA_IMAGE_CHECKOUT"])
            patched = root / "patched-image"
            patched.mkdir()
            shutil.copytree(image / "src", patched / "src")
            for name in ["Cargo.toml", "Cargo.lock", "README.md", "LICENSE-APACHE", "LICENSE-MIT"]:
                source = image / name
                if source.exists():
                    shutil.copy(source, patched / name)
            lib = patched / "src/lib.rs"
            lib.write_text(lib.read_text().replace("mod primitive_sealed;", "pub mod primitive_sealed;", 1))
            sealed = patched / "src/primitive_sealed.rs"
            sealed.write_text(sealed.read_text().replace("pub(crate) trait BgraSwizzle", "pub trait BgraSwizzle", 1))

            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                """[package]
name = "image-swizzle-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = { path = "%s", default-features = false }
"""
                % patched.as_posix()
            )
            (oracle / "src/main.rs").write_text(
                """use image::primitive_sealed::BgraSwizzle;
fn main() {
    let mut rgb = [1u16, 2, 3, 4, 5, 6, 7];
    <u16 as BgraSwizzle>::swizzle_rgb_bgr(&mut rgb);
    println!("rgb={:?}", rgb);
    let mut rgba = [1u16, 2, 3, 4, 5, 6, 7, 8, 9];
    <u16 as BgraSwizzle>::swizzle_rgba_bgra(&mut rgba);
    println!("rgba={:?}", rgba);
}
"""
            )
            run = subprocess.run(["cargo", "run", "--quiet"], cwd=oracle, capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            values = {}
            for line in run.stdout.splitlines():
                name, data = line.split("=", 1)
                values[name] = "[" + ", ".join(part.strip() + "u16" for part in data.strip().strip("[]").split(",")) + "]"

            port = root / "port"
            result = subprocess.run([*CLI, image / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["swizzle_rgb_bgr", "swizzle_rgba_bgra"]:
                self.assertIsNone(items[name]["todo"], (name, items[name].get("todo")))
            (port / "swizzle_oracle.blood").write_text(
                f"""namespace baport

test "image swizzle direct generic bodies match Rust" {{
    let rgb = [1u16, 2u16, 3u16, 4u16, 5u16, 6u16, 7u16]
    swizzle_rgb_bgr<u16>(mut rgb)
    assert rgb == {values['rgb']}
    let rgba = [1u16, 2u16, 3u16, 4u16, 5u16, 6u16, 7u16, 8u16, 9u16]
    swizzle_rgba_bgra<u16>(mut rgba)
    assert rgba == {values['rgba']}
}}
"""
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "image-check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "image-test-db"), "test", "--engine", "native", "swizzle_oracle.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()
