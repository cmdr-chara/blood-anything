import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

from witness_stubs import complete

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


ALPHA_TEST = """
namespace baport

impl BaTrait_traits_Pixel<u8> for LumaA<u8> {
    fn alpha(p: Self) -> u8 { color__LumaA_T__alpha__u8(p) }
    fn pixels_from_channels(data: [u8]) -> [Self] { assert false }
    fn channels(p: Self) -> [u8] { p.field0[..] }
    fn CHANNEL_COUNT() -> u8 { 2u8 }
    fn HAS_ALPHA() -> bool { true }
    fn apply(mut p: Self, f: (u8) -> u8) { color__LumaA_T__apply<u8>(mut p, f) }
    fn apply2(mut p: Self, other: Self, f: (u8, u8) -> u8) { color__LumaA_T__apply2<u8>(mut p, other, f) }
    fn apply_with_alpha(mut p: Self, f: (u8) -> u8, g: (u8) -> u8) { color__LumaA_T__apply_with_alpha<u8>(mut p, f, g) }
    fn apply_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(mut p: Self, f: (u8) -> u8, g: (move u8) -> u8) {
        color__LumaA_T__apply_with_alpha<u8>(mut p, f, { (x: u8) -> u8 => g(move x) })
    }
    fn map_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(p: Self, f: (u8) -> u8, g: (move u8) -> u8) -> Self {
        map_with_alpha<u8, LumaA<u8>>(move p, f, { (x: u8) -> u8 => g(move x) })
    }
    fn broadcast(move x: u8) -> Self { color__LumaA_T__broadcast<u8>(move x) }
    fn from_slice(data: [u8]) -> Self { color__LumaA_T__from_slice<u8>(data) }
    fn subpixel_DEFAULT_MAX_VALUE() -> u8 { 255u8 }
    fn subpixel_bitxor(move a: u8, move b: u8) -> u8 { a ^ b }
    fn subpixel_into_u64(move a: u8) -> u64 { a.to_u64() }
    fn subpixel_zero() -> u8 { 0u8 }
    fn to_luma_alpha(p: Self) -> LumaA<u8> { LumaA<u8> { field0: [p.field0[0], p.field0[1]] } }
}

impl BaTrait_traits_Pixel<u8> for Rgba<u8> {
    fn alpha(p: Self) -> u8 { color__Rgba_T__alpha__u8(p) }
    fn pixels_from_channels(data: [u8]) -> [Self] { assert false }
    fn channels(p: Self) -> [u8] { p.field0[..] }
    fn CHANNEL_COUNT() -> u8 { 4u8 }
    fn HAS_ALPHA() -> bool { true }
    fn apply(mut p: Self, f: (u8) -> u8) { color__Rgba_T__apply<u8>(mut p, f) }
    fn apply2(mut p: Self, other: Self, f: (u8, u8) -> u8) { color__Rgba_T__apply2<u8>(mut p, other, f) }
    fn apply_with_alpha(mut p: Self, f: (u8) -> u8, g: (u8) -> u8) { color__Rgba_T__apply_with_alpha<u8>(mut p, f, g) }
    fn apply_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(mut p: Self, f: (u8) -> u8, g: (move u8) -> u8) {
        color__Rgba_T__apply_with_alpha<u8>(mut p, f, { (x: u8) -> u8 => g(move x) })
    }
    fn map_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(p: Self, f: (u8) -> u8, g: (move u8) -> u8) -> Self {
        map_with_alpha<u8, Rgba<u8>>(move p, f, { (x: u8) -> u8 => g(move x) })
    }
    fn broadcast(move x: u8) -> Self { color__Rgba_T__broadcast<u8>(move x) }
    fn from_slice(data: [u8]) -> Self { color__Rgba_T__from_slice<u8>(data) }
    fn subpixel_DEFAULT_MAX_VALUE() -> u8 { 255u8 }
    fn subpixel_bitxor(move a: u8, move b: u8) -> u8 { a ^ b }
    fn subpixel_into_u64(move a: u8) -> u64 { a.to_u64() }
    fn subpixel_zero() -> u8 { 0u8 }
    fn to_luma_alpha(p: Self) -> LumaA<u8> {
        let luma: u32 = (p.field0[0].to_u32() * 3566837u32 + p.field0[1].to_u32() * 11999065u32 + p.field0[2].to_u32() * 1211315u32 + 8388608u32) >> 24u32
        LumaA<u8> { field0: [luma.to_u8(), p.field0[3]] }
    }
}

test "apply without alpha preserves callback state" {
    let px = LumaA<u8> { field0: [10, 40] }
    let n: u8 = 0
    apply_without_alpha<u8, LumaA<u8>>(mut px, { (x: u8) -> u8 => {
        n += 1
        x + n
    } })
    assert px.field0 == [11, 40]
    assert n == 1
}

test "rgba applies mutable callback once per non-alpha channel" {
    let px = Rgba<u8> { field0: [10, 40, 10, 40] }
    let n: u8 = 0
    apply_without_alpha<u8, Rgba<u8>>(mut px, { (x: u8) -> u8 => {
        n += 1
        x + n
    } })
    assert px.field0 == [11, 42, 13, 40]
    assert n == 3
}


test "map without alpha reuses stateful callback and leaves input unchanged" {
    let px = LumaA<u8> { field0: [10, 40] }
    let n: u8 = 0
    let mapped = map_without_alpha<u8, LumaA<u8>>(px, { (x: u8) -> u8 => {
        n += 1
        x + n
    } })
    assert mapped.field0 == [11, 40]
    assert px.field0 == [10, 40]
    assert n == 1
}

test "rgba map without alpha invokes callback three times outside alpha" {
    let px = Rgba<u8> { field0: [10, 40, 10, 40] }
    let n: u8 = 0
    let mapped = map_without_alpha<u8, Rgba<u8>>(px, { (x: u8) -> u8 => {
        n += 1
        x + n
    } })
    assert mapped.field0 == [11, 42, 13, 40]
    assert px.field0 == [10, 40, 10, 40]
    assert n == 3
}
"""


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class PixelAlphaCallbacks(unittest.TestCase):
    def test_captureless_default_closure_and_mutable_callback_effects(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "probe.rs"
            probe.write_text("""
pub trait Pix: Copy {
    type Subpixel: Copy;
    fn apply_with_alpha<F, G>(&mut self, f: F, g: G)
    where
        F: FnMut(Self::Subpixel) -> Self::Subpixel,
        G: FnMut(Self::Subpixel) -> Self::Subpixel;
    fn apply_id<F>(&mut self, f: F)
    where
        F: FnMut(Self::Subpixel) -> Self::Subpixel,
    {
        self.apply_with_alpha(f, |x| x);
    }
    fn apply_captureful<F>(&mut self, f: F, base: Self::Subpixel)
    where
        F: FnMut(Self::Subpixel) -> Self::Subpixel,
    {
        self.apply_with_alpha(f, |x| base);
    }
}

pub struct Marker;
impl Drop for Marker {
    fn drop(&mut self) {}
}

pub trait MixedCallbacks: Copy {
    type Input: Copy;
    type Other: Copy;
    fn apply_mixed<F>(&mut self, f: F)
    where
        F: FnMut(Self::Input, Self::Other) -> Self::Input;
    fn map_mixed<F>(&self, f: F) -> Self
    where
        F: FnMut(Self::Input, Self::Other) -> Self::Input,
    {
        let mut x = *self;
        x.apply_mixed(f);
        x
    }
    fn map_mixed_default<F>(&self, f: F) -> Self
    where
        F: FnMut(Self::Input, Self::Other) -> Self::Input,
    {
        self.map_mixed(f)
    }
}

pub trait BadCallbacks: Copy {
    type Input: Copy + 'static;
    type Output: Drop;
    fn apply_mut_input<F>(&mut self, x: &mut Self::Input, mut f: F)
    where
        F: FnMut(&mut Self::Input) -> Self::Input,
    {
        let _ = f(x);
    }
    fn apply_ref_output<F>(&mut self, x: Self::Input, mut f: F)
    where
        F: FnMut(Self::Input) -> &'static Self::Input,
    {
        let _ = f(x);
    }
    fn apply_drop_output<F>(&mut self, x: Self::Input, mut f: F)
    where
        F: FnMut(Self::Input) -> Self::Output,
    {
        let _ = f(x);
    }
}
""")
            probe_port = root / "probe-port"
            result = subprocess.run(
                [*CLI, probe, probe_port], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            probe_report = json.loads((probe_port / "translation.json").read_text())
            probe_items = {item["name"]: item for item in probe_report["functions"]}
            self.assertIsNone(probe_items["apply_id"]["todo"])
            self.assertEqual(probe_items["apply_captureful"]["todo"], "generic trait operation")
            self.assertEqual(probe_items["map_mixed"]["todo"], "generic trait operation")
            self.assertEqual(probe_items["map_mixed_default"]["todo"], "blocked by map_mixed")
            for negative in ("apply_mut_input", "apply_ref_output", "apply_drop_output"):
                self.assertIsNotNone(probe_items[negative]["todo"], negative)

            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                """[package]
name = "pixel-alpha-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = { path = "%s", default-features = false }
"""
                % IMAGE.as_posix()
            )
            (oracle / "src/main.rs").write_text(
                """use image::{LumaA, Pixel};

fn main() {
    let mut px = LumaA([10u8, 40]);
    let mut n = 0u8;
    px.apply_without_alpha(|x| {
        n += 1;
        x + n
    });
    println!("{:?} {}", px.0, n);

    let mut rgba = image::Rgba([10u8, 40, 10, 40]);
    let mut n = 0u8;
    rgba.apply_without_alpha(|x| {
        n += 1;
        x + n
    });
    println!("{:?} {}", rgba.0, n);

    let lumaa = LumaA([10u8, 40]);
    let mut n = 0u8;
    let mapped = lumaa.map_without_alpha(|x| {
        n += 1;
        x + n
    });
    println!("{:?} {:?} {}", mapped.0, lumaa.0, n);

    let rgba = image::Rgba([10u8, 40, 10, 40]);
    let mut n = 0u8;
    let mapped = rgba.map_without_alpha(|x| {
        n += 1;
        x + n
    });
    println!("{:?} {:?} {}", mapped.0, rgba.0, n);
}
"""
            )
            run = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=oracle, capture_output=True, text=True
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("[11, 40] 1", run.stdout)
            self.assertIn("[11, 42, 13, 40] 3", run.stdout)
            self.assertIn("[11, 40] [10, 40] 1", run.stdout)
            self.assertIn("[11, 42, 13, 40] [10, 40, 10, 40] 3", run.stdout)

            port = root / "port"
            result = subprocess.run(
                [*CLI, IMAGE / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["apply_without_alpha"]["todo"])
            self.assertIsNone(items["map_without_alpha"]["todo"])

            (port / "alpha_test.blood").write_text(complete((port / "port.blood").read_text(), ALPHA_TEST))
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
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "alpha_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=4 passed=4 failed=0", native.stdout + native.stderr)
