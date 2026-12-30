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


def blood_vec(text, suffix=""):
    if text == "[]":
        return text
    parts = [part.strip() for part in text.strip("[]").split(",")]
    return "[" + ", ".join(part + suffix for part in parts) + "]"


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and the pinned image checkout")
class ImageStaticFloatMethods(unittest.TestCase):
    def test_static_float_method_bodies_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            patched = root / "patched-image"
            patched.mkdir()
            shutil.copytree(IMAGE / "src", patched / "src")
            for name in ["Cargo.toml", "Cargo.lock", "README.md", "LICENSE-APACHE", "LICENSE-MIT"]:
                source = IMAGE / name
                if source.exists():
                    shutil.copy(source, patched / name)
            fast_blur = patched / "src/imageops/fast_blur.rs"
            fast_blur.write_text(
                fast_blur.read_text().replace(
                    "fn boxes_for_gauss(", "pub fn boxes_for_gauss(", 1
                )
            )
            sample = patched / "src/imageops/sample.rs"
            sample.write_text(
                sample.read_text().replace(
                    "fn get_gaussian_kernel_1d(", "pub fn get_gaussian_kernel_1d(", 1
                )
            )
            decoder = patched / "src/codecs/hdr/decoder.rs"
            decoder.write_text(
                decoder.read_text()
                .replace("pub(crate) struct Rgbe8Pixel", "pub struct Rgbe8Pixel", 1)
                .replace("pub(crate) c: [u8; 3],", "pub c: [u8; 3],", 1)
                .replace("pub(crate) e: u8,", "pub e: u8,", 1)
            )
            encoder = patched / "src/codecs/hdr/encoder.rs"
            encoder.write_text(
                encoder.read_text().replace(
                    "pub(crate) fn to_rgbe8(", "pub fn to_rgbe8(", 1
                )
            )
            imageops = patched / "src/imageops/mod.rs"
            imageops.write_text(
                imageops.read_text()
                .replace(
                    "pub use self::fast_blur::fast_blur;",
                    "pub use self::fast_blur::{boxes_for_gauss, fast_blur};",
                    1,
                )
                .replace(
                    "sample_bilinear, sample_nearest, thumbnail, unsharpen, FilterType, GaussianBlurParameters,",
                    "get_gaussian_kernel_1d, sample_bilinear, sample_nearest, thumbnail, unsharpen, FilterType, GaussianBlurParameters,",
                    1,
                )
            )

            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                """[package]
name = "image-static-float-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = { path = "%s", default-features = false, features = ["hdr"] }
"""
                % patched.as_posix()
            )
            box_cases = [(0.5, 1), (1.0, 3), (2.0, 3), (3.7, 5), (25.0, 4), (0.0, 3), (1.0, 0)]
            kernel_cases = [(0, 1.0), (1, 0.5), (3, 1.0), (5, 2.0), (8, 0.75)]
            rgbe_cases = [
                (0.0, 0.0, 0.0),
                (-1.0, 0.0, 0.5),
                (1.0, 0.5, 0.25),
                (0.001953125, 0.0078125, 0.0009765625),
                (100.0, 20.0, 3.0),
                (65536.0, 1.0, 0.0),
            ]
            lines = []
            for index, (sigma, count) in enumerate(box_cases):
                lines.append(
                    f'    println!("b{index}={{:?}}", boxes_for_gauss({sigma}f32, {count}usize));'
                )
            for index, (width, sigma) in enumerate(kernel_cases):
                lines.append(
                    f'    println!("k{index}={{:?}}", get_gaussian_kernel_1d({width}usize, {sigma}f32));'
                )
            for index, (r, g, b) in enumerate(rgbe_cases):
                lines.append(
                    f'    let rgbe = to_rgbe8(Rgb([{r}f32, {g}f32, {b}f32]));\n'
                    f'    println!("r{index}=({{:?}},{{}})", rgbe.c, rgbe.e);'
                )
            rust_lines = lines
            (oracle / "src/main.rs").write_text(
                """use image::codecs::hdr::to_rgbe8;
use image::imageops::{boxes_for_gauss, get_gaussian_kernel_1d};
use image::Rgb;

fn main() {
%s
}
"""
                % "\n".join(rust_lines)
            )
            run = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=oracle, capture_output=True, text=True
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            values = {}
            for line in run.stdout.splitlines():
                name, data = line.split("=", 1)
                values[name] = data.strip()
            self.assertEqual(len(values), len(box_cases) + len(kernel_cases) + len(rgbe_cases))

            port = root / "port"
            result = subprocess.run(
                [*CLI, IMAGE / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["boxes_for_gauss", "get_gaussian_kernel_1d", "to_rgbe8"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))

            assertions = []
            for index, (sigma, count) in enumerate(box_cases):
                assertions.append(
                    f"        assert boxes_for_gauss({sigma}f32, {count}) == {blood_vec(values[f'b{index}'])}"
                )
            for index, (width, sigma) in enumerate(kernel_cases):
                assertions.append(
                    f"        assert get_gaussian_kernel_1d({width}, {sigma}f32) == {blood_vec(values[f'k{index}'], 'f32')}"
                )
            for index, (r, g, b) in enumerate(rgbe_cases):
                data = values[f"r{index}"]
                channels, exponent = data.rsplit(",", 1)
                expected = (
                    "Rgbe8Pixel { c: "
                    + blood_vec(channels.strip()[1:], "u8")
                    + f", e: {exponent.strip().strip(')')}u8 }}"
                )
                assertions.append(
                    f"        let rgbe{index}: Rgbe8Pixel = to_rgbe8(Rgb {{ field0: [{r}f32, {g}f32, {b}f32] }})\n"
                    f"        assert rgbe{index}.c == {blood_vec(channels.strip()[1:], 'u8')}\n"
                    f"        assert rgbe{index}.e == {exponent.strip().strip(')')}u8"
                )
            (port / "static_float_oracle.blood").write_text(
                """namespace baport

test "static float methods direct bodies" {
    provide { BaFfi } {
%s
    }
}
"""
                % "\n".join(assertions)
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "static-check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "static-test-db"), "test", "--engine", "native", "static_float_oracle.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)


    def test_qualified_float_nan_bits_and_signed_zeroes(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "probe.rs"
            probe.write_text(
                r"""
pub fn edge_bits() -> [u64; 28] {
    let nan32 = f32::from_bits(0x7fc00001);
    let nan64 = f64::from_bits(0x7ff8000000000001);
    [
        f32::sqrt(-0.0f32).to_bits() as u64,
        f32::powf(-0.0f32, 3.0).to_bits() as u64,
        f32::powi(-0.0f32, 3).to_bits() as u64,
        f32::trunc(-0.5f32).to_bits() as u64,
        f32::floor(nan32).to_bits() as u64,
        f32::sqrt(nan32).to_bits() as u64,
        f64::sqrt(-0.0f64).to_bits(),
        f64::powf(-0.0f64, 3.0).to_bits(),
        f64::floor(nan64).to_bits(),
        f64::powi(-0.0f64, 3).to_bits(),
        f32::log(8.0f32, 2.0f32).to_bits() as u64,
        8.0f32.log(2.0f32).to_bits() as u64,
        0.0f32.log(10.0f32).to_bits() as u64,
        (-0.0f32).log(10.0f32).to_bits() as u64,
        (-1.0f32).log(10.0f32).to_bits() as u64,
        nan32.log(2.0f32).to_bits() as u64,
        8.0f32.log(nan32).to_bits() as u64,
        f64::log(8.0f64, 2.0f64).to_bits(),
        8.0f64.log(2.0f64).to_bits(),
        0.0f64.log(10.0f64).to_bits(),
        (-0.0f64).log(10.0f64).to_bits(),
        (-1.0f64).log(10.0f64).to_bits(),
        nan64.log(2.0f64).to_bits(),
        8.0f64.log(nan64).to_bits(),
        f64::MAX.log(2.0f64).to_bits(),
        f64::MIN_POSITIVE.log(10.0f64).to_bits(),
        1.0f64.log(1.0f64).to_bits(),
        f64::INFINITY.log(2.0f64).to_bits(),
    ]
}
"""
            )
            runner = root / "runner.rs"
            runner.write_text(
                """include!("probe.rs");
fn main() { println!("{:?}", edge_bits()); }
"""
            )
            compile_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", str(runner), "-o", str(root / "runner")],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compile_run.returncode, 0, compile_run.stdout + compile_run.stderr)
            run = subprocess.run([str(root / "runner")], capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            values = [
                part.strip() + "u64"
                for part in run.stdout.strip().strip("[]").split(",")
            ]
            self.assertEqual(len(values), 28)

            port = root / "port"
            result = subprocess.run([*CLI, probe, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["edge_bits"]["todo"])
            (port / "edge_bits_oracle.blood").write_text(
                """namespace baport

test "qualified float nan bits and signed zeroes" {
    provide { BaFfi } {
        assert edge_bits() == [%s]
    }
}
"""
                % ", ".join(values)
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "edge-check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "edge-test-db"), "test", "--engine", "native", "edge_bits_oracle.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)

    def test_qualified_static_log_matches_rust_bits(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "probe.rs"
            source.write_text(
                r'''
pub fn static_log() -> f64 {
    f64::log(100.0, 10.0)
}
'''
            )
            oracle = root / "oracle.rs"
            oracle.write_text(
                r'''
fn main() { println!("{}", f64::log(100.0, 10.0).to_bits()); }
'''
            )
            binary = root / "oracle"
            compiled = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle, "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            expected = subprocess.check_output([binary], text=True).strip()
            port = root / "port"
            result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["static_log"]["todo"])
            (port / "static_log.blood").write_text(
                f'''namespace baport

test "qualified static log bits" {{
    provide {{ BaFfi }} {{
        assert static_log().to_bits() == {expected}u64
    }}
}}
'''
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "--db", str(root / "log-test-db"), "test", "--engine", "native", "static_log.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()
