"""Compare the bilateral filter of the pinned imageproc crate with Rust."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, installed
from test_imageproc_warp import witness


PIXELS = [("Luma", 1, "u8"), ("Rgb", 3, "u8"), ("Rgba", 4, "u8"), ("Rgb", 3, "f32")]

RUST = r"""
use imageproc::filter::bilateral::{bilateral_filter, ColorDistance, GaussianEuclideanColorDistance};
use imageproc::image::{ImageBuffer, Luma, Pixel, Rgb, Rgba};
use num::cast::AsPrimitive;

trait Lit: Copy { fn lit(self) -> String; fn of(v: u32) -> Self; const TY: &'static str; }
impl Lit for u8 {
    fn lit(self) -> String { format!("{self}u8") }
    fn of(v: u32) -> u8 { (v * 37 % 256) as u8 }
    const TY: &'static str = "u8";
}
impl Lit for f32 {
    fn lit(self) -> String { format!("f32.from_bits({}u32)", self.to_bits()) }
    fn of(v: u32) -> f32 { (v * 37 % 101) as f32 / 7.0 - 5.5 }
    const TY: &'static str = "f32";
}
fn list<T: Lit>(v: &[T]) -> String {
    v.iter().map(|x| x.lit()).collect::<Vec<_>>().join(", ")
}

struct Skewed(f32);
impl<P: Pixel> ColorDistance<P> for Skewed where f32: From<P::Subpixel> {
    fn color_distance(&self, a: &P, b: &P) -> f32 {
        (f32::from(a.channels()[0]) - f32::from(b.channels()[0]) * 0.5) * self.0
    }
}

fn check<P>(id: &mut u32, name: &str)
where P: Pixel, P::Subpixel: Lit + 'static, f32: From<P::Subpixel> + AsPrimitive<P::Subpixel>
{
    let sub = <P::Subpixel as Lit>::TY;
    let ty = format!("Ext_image__{name}<{sub}>");
    let n = P::CHANNEL_COUNT as u32;
    let make = "filter__bilateral__GaussianEuclideanColorDistance_new(9.5f32)";
    let gaussian = if name == "Luma" {
        (make.to_string(), "GaussianEuclideanColorDistance".to_string())
    } else {
        (format!("Gaussian_{name}_{sub} {{ inner: {make} }}"), format!("Gaussian_{name}_{sub}"))
    };
    for (w, h) in [(1, 1), (5, 4), (1, 7), (6, 2)] {
        for seed in [3, 50] {
            let data: Vec<P::Subpixel> = (0..w * h * n).map(|v| P::Subpixel::of(v * v + seed)).collect();
            let img: ImageBuffer<P, Vec<P::Subpixel>> = ImageBuffer::from_raw(w, h, data).unwrap();
            for (radius, sigma) in [(0u8, 1.0f32), (1, 0.7), (2, 3.0)] {
                for kind in 0..4 {
                    let scale = [0.0, 0.013, f32::MAX][kind.max(1) - 1];
                    let (out, distance, dt) = if kind == 0 {
                        (bilateral_filter(&img, radius, sigma, GaussianEuclideanColorDistance::new(9.5)),
                         gaussian.0.clone(), gaussian.1.clone())
                    } else {
                        (bilateral_filter(&img, radius, sigma, Skewed(scale)), format!("Skewed_{name}_{sub} {{ scale: {} }}", scale.lit()), format!("Skewed_{name}_{sub}"))
                    };
                    *id += 1;
                    println!("test \"bilateral {name} {sub} {id}\" {{\n    let source = mk_{name}_{sub}({w}u32, {h}u32, move [{}])\n    let actual = provide {{ BaFfi }} {{ bilateral_filter<Ext_image__ImageBuffer<{ty}, Vec<{sub}>>, {sub}, {ty}, {dt}>(source, {radius}u8, {}, move {distance}) }}\n    near_{name}_{sub}(actual, {}u32, {}u32, [{}])\n}}",
                        list(img.as_raw()), sigma.lit(), out.width(), out.height(), list(out.as_raw()));
                }
            }
        }
    }
}

fn main() {
    let id = &mut 0;
    check::<Luma<u8>>(id, "Luma");
    check::<Rgb<u8>>(id, "Rgb");
    check::<Rgba<u8>>(id, "Rgba");
    check::<Rgb<f32>>(id, "Rgb");
}
"""

def grid(name, channels, sub):
    ty = f"Ext_image__{name}<{sub}>"
    view = f"Ext_image__ImageBuffer<{ty}, Vec<{sub}>>"
    widen = "x" if sub == "f32" else "x.to_f32()"
    pixel = ", ".join(f"p.data[i + {n}]" for n in range(channels))
    first = lambda p: widen.replace("x", f"{p}.field0[0]", 1)
    same = (
        "a.data[i].to_bits() == data[i].to_bits() || a.data[i] != a.data[i] && data[i] != data[i]"
        if sub == "f32" else "a.data[i] == data[i]"
    )
    distance = f"filter__bilateral__GaussianEuclideanColorDistance_color_distance<{sub}, {ty}>"
    holder, inner = ("GaussianEuclideanColorDistance", "p") if name == "Luma" else (f"Gaussian_{name}_{sub}", "p.inner")
    gaussian = "" if name == "Luma" else f"pub struct {holder} {{ inner: GaussianEuclideanColorDistance }}"
    gaussian += f"""
impl BaTrait_filter_bilateral_ColorDistance<{ty}> for {holder} {{
    fn color_distance_P(p: Self, a: {ty}, b: {ty}) -> f32 {{ {distance}({inner}, a, b) }}
}}"""
    return f"""
impl BaTrait_image_GenericImageView<{ty}> for {view} {{
    fn dimensions(p: Self) -> (u32, u32) {{ (p.width, p.height) }}
    fn width(p: Self) -> u32 {{ p.width }}
    fn height(p: Self) -> u32 {{ p.height }}
    fn in_bounds(p: Self, move x: u32, move y: u32) -> bool {{ x < p.width && y < p.height }}
    fn get_pixel(p: Self, move x: u32, move y: u32) -> {ty} {{ assert false }}
    fn unsafe_get_pixel(p: Self, move x: u32, move y: u32) -> {ty} {{
        let i: u64 = (y * p.width + x).to_u64() * {channels}
        {ty} {{ field0: [{pixel}] }}
    }}
    fn pixels(p: Self) -> Ext_image__Pixels<{view}> {{ assert false }}
    fn pixel_CHANNEL_COUNT() -> u8 {{ {channels}u8 }}
    fn pixel_black() -> {ty} {{ assert false }}
    fn pixel_white() -> {ty} {{ assert false }}
    fn pixel_blend(mut dst: {ty}, src: {ty}) -> () {{ assert false }}
    fn pixel_eq(a: {ty}, b: {ty}) -> bool {{ assert false }}
}}
impl BaScope_BaTrait_image_Pixel_channels_mut<{sub}> for {ty} {{
    fn with_slice(mut p: Self, action: (mut [{sub}]) -> ()) -> () {{ action(mut p.field0) }}
}}
pub struct Skewed_{name}_{sub} {{ scale: f32 }}
impl BaTrait_filter_bilateral_ColorDistance<{ty}> for Skewed_{name}_{sub} {{
    fn color_distance_P(p: Self, a: {ty}, b: {ty}) -> f32 {{ ({first("a")} - {first("b")} * 0.5f32) * p.scale }}
}}
{gaussian}
fn near_{name}_{sub}(a: Ext_image__ImageBuffer<{ty}, Vec<{sub}>>, width: u32, height: u32, data: [{sub}]) -> () {{
    assert a.width == width
    assert a.height == height
    assert a.data.len() == data.len()
    for i in 0..data.len() {{ assert {same} }}
}}
"""


TRAPS = [(0, 3, "1u8", "1.0f32"), (3, 0, "1u8", "1.0f32"), (2, 2, "1u8", "0.0f32"), (2, 2, "91u8", "1.0f32")]


@unittest.skipUnless(installed(), "needs the pinned tools and imageproc")
class ImageprocBilateral(unittest.TestCase):
    def test_bilateral_filter_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run([*CLI, IMAGEPROC / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            items = {f["name"]: f for f in json.loads((port / "translation.json").read_text())["functions"]}
            self.assertIsNone(items["bilateral_filter"]["todo"])
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(f"""
[package]
name = "imageproc-bilateral-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
num = "0.4"
imageproc = {{ path = {json.dumps(str(IMAGEPROC))}, default-features = false }}
""")
            (oracle / "src/main.rs").write_text(RUST)
            run = subprocess.run(["cargo", "run", "--quiet"], cwd=oracle, capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr)
            count = run.stdout.count('test "')
            witnesses = "namespace baport\n" + "".join(witness(*p) for p in PIXELS) + "".join(grid(*p) for p in PIXELS)

            def native(source):
                (port / "bilateral_oracle.blood").write_text(source)
                done = subprocess.run(
                    ["blood", "--db", str(root / "db"), "test", "--engine", "native", "bilateral_oracle.blood"],
                    cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
                )
                return done.returncode, done.stdout + done.stderr

            code, output = native(witnesses + run.stdout)
            if keep := os.environ.get("BA_KEEP"):
                Path(keep).write_text(output)
            self.assertEqual(code, 0, output[-6000:])
            self.assertIn(f"executed={count} passed={count} failed=0 skipped=0 refused=0", output)

            traps = "".join(f"""
test "trap {n}" {{
    let source = mk_Luma_u8({w}u32, {h}u32, move [{", ".join(["0u8"] * (w * h))}])
    let actual = provide {{ BaFfi }} {{ bilateral_filter<Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>>, u8, Ext_image__Luma<u8>, Skewed_Luma_u8>(source, {radius}, {sigma}, move Skewed_Luma_u8 {{ scale: 1.0f32 }}) }}
}}
""" for n, (w, h, radius, sigma) in enumerate(TRAPS))
            code, output = native(witnesses + traps)
            self.assertNotEqual(code, 0)
            self.assertIn(f"executed={len(TRAPS)} passed=0 failed={len(TRAPS)} skipped=0 refused=0", output, output[-3000:])


if __name__ == "__main__":
    unittest.main()
