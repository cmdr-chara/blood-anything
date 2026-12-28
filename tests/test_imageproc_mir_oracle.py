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
                "image__Rgb_T__data",
                "image__Rgba_T__data",
            ]:
                self.assertIsNone(items[name]["todo"], name)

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
                """use image::{ImageBuffer, Luma, Rgb, Rgba};
use imageproc::integral_image::ArrayData;
use imageproc::map::map_subpixels_mut;

fn main() {
    println!("rgb={:?}", Rgb([1u8, 127, 255]).data());
    println!("rgba={:?}", Rgba([255u8, 21, 42, 0]).data());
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
            self.assertEqual(set(values), {"normal", "zero", "rgb", "rgba"})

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

test "shared channel reads preserve order and alpha" {
    assert image__Rgb_T__data<u8>(Ext_image__Rgb<u8> { field0: [1, 127, 255] }) == %s
    assert image__Rgba_T__data<u8>(Ext_image__Rgba<u8> { field0: [255, 21, 42, 0] }) == %s
}

test "projected callback mutates backing and handles zero dimensions" {
    let image = luma_image(2, 2, move [1, 4, 9, 16])
    map_subpixels_mut<u32, Ext_image__Luma<u32>>(mut image, add_ten)
    assert image.data == %s

    let zero = luma_image(0, 0, move [])
    map_subpixels_mut<u32, Ext_image__Luma<u32>>(mut zero, add_ten)
    assert zero.data == %s
}
""" % (values["rgb"], values["rgba"], values["normal"], values["zero"])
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
            expected_tests = len(re.findall(r"^test\s", blood, re.MULTILINE))
            self.assertIn(
                f"executed={expected_tests} passed={expected_tests} failed=0",
                native.stdout + native.stderr,
            )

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



    def test_copy_capture_map2_pixelops_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            patched = root / "patched-imageproc"
            patched.mkdir()
            shutil.copytree(IMAGEPROC / "src", patched / "src")
            for name in ["Cargo.toml", "Cargo.lock", "README.md", "LICENSE"]:
                source = IMAGEPROC / name
                if source.exists():
                    shutil.copy(source, patched / name)
            geometry = patched / "src/geometric_transformations.rs"
            geometry_text = geometry.read_text()
            for name in ["blend_bilinear", "interpolate_bilinear", "interpolate_nearest"]:
                geometry_text = geometry_text.replace(
                    f"fn {name}<",
                    f"/// Test visibility for the private interpolation helper.\npub fn {name}<",
                    1,
                )
            geometry.write_text(geometry_text)

            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                """[package]
name = "imageproc-pixelops-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
imageproc = { path = "%s", default-features = false }
image = { version = "0.25.8", default-features = false }
"""
                % patched.as_posix()
            )
            (oracle / "src/main.rs").write_text(
                """use image::Rgb;
use imageproc::geometric_transformations::{blend_bilinear, interpolate_bilinear, interpolate_nearest, Border};
use imageproc::pixelops::{interpolate, weighted_sum};

fn main() {
    let left = Rgb([10u8, 20, 30]);
    let right = Rgb([100u8, 80, 60]);
    println!("ws={:?}", weighted_sum(left, right, 0.7, 0.3).0);
    println!("it={:?}", interpolate(left, right, 0.7).0);
    let tl = Rgb([10u8, 20, 30]);
    let tr = Rgb([100u8, 80, 60]);
    let bl = Rgb([50u8, 60, 70]);
    let br = Rgb([200u8, 150, 100]);
    println!("bb={:?}", blend_bilinear(&tl, &tr, &bl, &br, 0.25, 0.75).0);
    println!("bbx={:?}", blend_bilinear(&tl, &tr, &bl, &br, 1.5, -0.25).0);
    println!("wshi={:?}", weighted_sum(Rgb([255u8, 255, 255]), Rgb([255u8, 255, 255]), 1.5, 1.5).0);
    println!("wslo={:?}", weighted_sum(Rgb([0u8, 0, 0]), Rgb([0u8, 0, 0]), -1.0, 0.0).0);
    println!("ithi={:?}", interpolate(Rgb([255u8, 255, 255]), Rgb([0u8, 0, 0]), 1.5).0);
    println!("itlo={:?}", interpolate(Rgb([255u8, 255, 255]), Rgb([0u8, 0, 0]), -0.5).0);
    let image = image::ImageBuffer::<Rgb<u8>, Vec<u8>>::from_vec(
        2,
        2,
        vec![10, 20, 30, 100, 80, 60, 50, 60, 70, 200, 150, 100],
    )
    .unwrap();
    let border = Border::Constant(Rgb([0u8, 0, 0]));
    println!(
        "ib={:?}",
        interpolate_bilinear(&image, 0.25, 0.75, border).0
    );
    println!("in={:?}", interpolate_nearest(&image, 0.25, 0.75, border).0);
    println!(
        "out={:?}",
        interpolate_nearest(&image, -4.0, 8.0, border).0
    );
    println!(
        "ibr={:?}",
        interpolate_bilinear(&image, -4.0, 8.0, Border::Replicate).0
    );
    println!(
        "inw={:?}",
        interpolate_nearest(&image, -4.0, 8.0, Border::Wrap).0
    );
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
                {"ws", "it", "bb", "bbx", "wshi", "wslo", "ithi", "itlo", "ib", "in", "out", "ibr", "inw"},
            )

            port = root / "port"
            result = subprocess.run(
                [*CLI, IMAGEPROC / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["weighted_sum", "interpolate", "blend_bilinear"]:
                self.assertIsNone(items[name]["todo"], name)

            blood = """
namespace baport

impl BaTrait_std_convert_Into<f32> for u8 {
    fn into_T(move x: u8) -> f32 { x.to_f32() }
}

impl BaTrait_definitions_Clamp<f32> for u8 {
    fn clamp_T(move x: f32) -> u8 {
        if x < 255.0f32 {
            if x > 0.0f32 { x.to_u8() } else { 0u8 }
        } else {
            255u8
        }
    }
}

impl BaTrait_std_clone_Clone for Ext_image__Rgb<u8> {
    fn clone_op(p: Self) -> Self {
        Ext_image__Rgb<u8> { field0: [p.field0[0], p.field0[1], p.field0[2]] }
    }
}

impl BaTrait_image_Pixel<u8> for Ext_image__Rgb<u8> {
    fn CHANNEL_COUNT() -> u8 { 3u8 }
    fn channels(p: Self) -> [u8] { p.field0[..] }
    fn from_slice(data: [u8]) -> Self {
        Ext_image__Rgb<u8> { field0: [data[0], data[1], data[2]] }
    }
    fn map2__move_Self_Subpixel__move_Self_Subpixel_____Self_Subpixel(p: Self, b: Self, f: (move u8, move u8) -> u8) -> Self {
        let a0: u8 = p.field0[0]
        let a1: u8 = p.field0[1]
        let a2: u8 = p.field0[2]
        let b0: u8 = b.field0[0]
        let b1: u8 = b.field0[1]
        let b2: u8 = b.field0[2]
        Ext_image__Rgb<u8> { field0: [f(move a0, move b0), f(move a1, move b1), f(move a2, move b2)] }
    }
    fn subpixel_clamp_f32(move x: f32) -> u8 { BaTrait_definitions_Clamp.clamp_T<u8>(move x) }
    fn subpixel_from_P_Subpixel(move x: u8) -> f32 { BaTrait_std_convert_Into.into_T<u8>(move x) }
}

test "weighted sum and interpolate direct generics" {
    let left = Ext_image__Rgb<u8> { field0: [10, 20, 30] }
    let right = Ext_image__Rgb<u8> { field0: [100, 80, 60] }
    let ws = weighted_sum<u8, Ext_image__Rgb<u8>>(move left, move right, 0.7f32, 0.3f32)
    assert ws.field0 == %(ws)s
    let it = interpolate<u8, Ext_image__Rgb<u8>>(move left, move right, 0.7f32)
    assert it.field0 == %(it)s
}

fn rgb_image(width: u32, height: u32, move data: Vec<u8>) -> Ext_image__ImageBuffer<Ext_image__Rgb<u8>, Vec<u8>> {
    Ext_image__ImageBuffer<Ext_image__Rgb<u8>, Vec<u8>> {
        width: width,
        height: height,
        _phantom: (),
        color: Ext_image__metadata__cicp__CicpRgb {
            primaries: .SRgb,
            transfer: .SRgb,
            luminance: .Constant,
        },
        data: data,
    }
}

test "blend bilinear direct generic" {
    let tl = Ext_image__Rgb<u8> { field0: [10, 20, 30] }
    let tr = Ext_image__Rgb<u8> { field0: [100, 80, 60] }
    let bl = Ext_image__Rgb<u8> { field0: [50, 60, 70] }
    let br = Ext_image__Rgb<u8> { field0: [200, 150, 100] }
    let bb = blend_bilinear<u8, Ext_image__Rgb<u8>>(tl, tr, bl, br, 0.25f32, 0.75f32)
    assert bb.field0 == %(bb)s
    let bbx = blend_bilinear<u8, Ext_image__Rgb<u8>>(tl, tr, bl, br, 1.5f32, -0.25f32)
    assert bbx.field0 == %(bbx)s
}

test "channel clamp extremes direct generics" {
    let high = Ext_image__Rgb<u8> { field0: [255, 255, 255] }
    let low = Ext_image__Rgb<u8> { field0: [0, 0, 0] }
    let wshi = weighted_sum<u8, Ext_image__Rgb<u8>>(move high, move high, 1.5f32, 1.5f32)
    assert wshi.field0 == %(wshi)s
    let wslo = weighted_sum<u8, Ext_image__Rgb<u8>>(move low, move low, -1.0f32, 0.0f32)
    assert wslo.field0 == %(wslo)s
    let ithi = interpolate<u8, Ext_image__Rgb<u8>>(move high, move low, 1.5f32)
    assert ithi.field0 == %(ithi)s
    let itlo = interpolate<u8, Ext_image__Rgb<u8>>(move high, move low, -0.5f32)
    assert itlo.field0 == %(itlo)s
}

test "interpolate bilinear and nearest direct generics" {
    let image = rgb_image(2, 2, move [10, 20, 30, 100, 80, 60, 50, 60, 70, 200, 150, 100])
    let zero = Ext_image__Rgb<u8> { field0: [0, 0, 0] }
    let border = Border<Ext_image__Rgb<u8>>.Constant { field0: zero }
    let ib = interpolate_bilinear<u8, Ext_image__Rgb<u8>>(image, 0.25f32, 0.75f32, move border)
    assert ib.field0 == %(ib)s
    let inside = interpolate_nearest<u8, Ext_image__Rgb<u8>>(image, 0.25f32, 0.75f32, move border)
    assert inside.field0 == %(in)s
    let outside = interpolate_nearest<u8, Ext_image__Rgb<u8>>(image, -4.0f32, 8.0f32, move border)
    assert outside.field0 == %(out)s
    let replicate = Border<Ext_image__Rgb<u8>>.Replicate
    let ibr = interpolate_bilinear<u8, Ext_image__Rgb<u8>>(image, -4.0f32, 8.0f32, move replicate)
    assert ibr.field0 == %(ibr)s
    let wrap = Border<Ext_image__Rgb<u8>>.Wrap
    let inw = interpolate_nearest<u8, Ext_image__Rgb<u8>>(image, -4.0f32, 8.0f32, move wrap)
    assert inw.field0 == %(inw)s
}
""" % values
            (port / "pixelops_oracle.blood").write_text(blood)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "pixelops-check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "pixelops-test-db"), "test", "--engine", "native", "pixelops_oracle.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=4 passed=4 failed=0", native.stdout + native.stderr)


    def test_operation_closure_capture_hardening(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            patched = root / "patched-imageproc"
            patched.mkdir()
            shutil.copytree(IMAGEPROC / "src", patched / "src")
            for name in ["Cargo.toml", "Cargo.lock", "README.md", "LICENSE"]:
                source = IMAGEPROC / name
                if source.exists():
                    shutil.copy(source, patched / name)
            pixelops = patched / "src/pixelops.rs"
            pixelops.write_text(pixelops.read_text() + r'''

use std::cell::Cell;
use std::sync::atomic::{AtomicU8, Ordering};

static CAPTURE_CLONES: AtomicU8 = AtomicU8::new(0);
struct EffectfulCapture(u8);
impl Clone for EffectfulCapture {
    fn clone(&self) -> Self {
        CAPTURE_CLONES.fetch_add(1, Ordering::Relaxed);
        Self(self.0)
    }
}

fn probe_cell_capture<P: Pixel>(left: P, right: P) -> P {
    let cell = Cell::new(1u8);
    left.map2(&right, |a, _b| {
        let _seen = cell.get();
        a
    })
}

fn probe_effectful_capture<P: Pixel>(left: P, right: P) -> P {
    let effectful = EffectfulCapture(1);
    left.map2(&right, |a, _b| {
        let _seen = &effectful;
        a
    })
}

fn probe_projected_alias_capture<P: Pixel>(left: P, right: P, weight: f32) -> P {
    let scale = if weight > 0.5 { 3u8 } else { 4u8 };
    let alias = &scale;
    left.map2(&right, |a, b| if *alias == 3 { a } else { b })
}

fn probe_short_lived_capture<P: Pixel>(left: P, right: P) -> P {
    left.map2(&right, {
        let temporary = (2u8, 3u8);
        move |a, _b| {
            let _seen = temporary.0;
            a
        }
    })
}
''')
            port = root / "port"
            result = subprocess.run(
                [*CLI, patched / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["weighted_sum"]["todo"])
            for name in [
                "probe_cell_capture",
                "probe_effectful_capture",
                "probe_projected_alias_capture",
                "probe_short_lived_capture",
            ]:
                self.assertEqual(items[name]["todo"], "generic trait operation", name)

    def test_operation_closure_rejects_mutable_capture(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "probe.rs"
            source.write_text(r'''
pub trait Pairwise: Copy {
    type Item: Copy;
    fn apply2<F: FnMut(Self::Item, Self::Item) -> Self::Item>(&mut self, other: &Self, f: F);
    fn map2<F: FnMut(Self::Item, Self::Item) -> Self::Item>(&self, other: &Self, f: F) -> Self {
        let mut copy = *self;
        copy.apply2(other, f);
        copy
    }
}
pub fn bad_mutable_capture<T: Pairwise>(x: T, y: T, mut scale: f32) -> T {
    x.map2(&y, |a, _b| {
        scale += 1.0;
        a
    })
}
''')
            port = root / "port"
            result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["bad_mutable_capture"]["todo"], "generic trait operation")

if __name__ == "__main__":
    unittest.main()
