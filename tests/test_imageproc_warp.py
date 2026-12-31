"""Compare the warp and rotate family of the pinned imageproc crate with Rust."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, installed
from test_imageproc_projected_view import mutable_view
from test_imageproc_unsafe_mutable_methods import CICP


NAMES = [
    "interpolate_bicubic", "warp_inner", "warp", "warp_into", "warp_with", "warp_into_with",
    "rotate", "rotate_into", "rotate_about_center", "rotate_about_center_into",
    "rotate_about_center_no_crop",
]

RUST = r"""
use imageproc::geometric_transformations::*;
use imageproc::image::{ImageBuffer, Luma, Pixel, Rgb, Rgba};
use imageproc::definitions::Clamp;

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
type Img<P> = ImageBuffer<P, Vec<<P as Pixel>::Subpixel>>;

fn list<T: Lit>(v: &[T]) -> String {
    v.iter().map(|x| x.lit()).collect::<Vec<_>>().join(", ")
}
fn image<P: Pixel>(name: &str, i: &Img<P>) -> String where P::Subpixel: Lit {
    format!("mk_{name}({}u32, {}u32, move [{}])", i.width(), i.height(), list(i.as_raw()))
}

fn check<P>(name: &str, fill: P)
where P: Pixel + Send + Sync, P::Subpixel: Lit + Send + Sync + Into<f32> + Clamp<f32>
{
    let sub = <P::Subpixel as Lit>::TY;
    let ty = format!("Ext_image__{}<{sub}>", name.split('_').next().unwrap());
    let g = format!("<{sub}, {ty}>");
    let n = P::CHANNEL_COUNT as u32;
    let build = |w: u32, h: u32| -> Img<P> {
        ImageBuffer::from_raw(w, h, (0..w * h * n).map(|v| P::Subpixel::of(v + 3)).collect()).unwrap()
    };
    let borders = [
        (Border::Constant(fill), format!("Border<{ty}>.Constant {{ field0: {ty} {{ field0: [{}] }} }}", list(fill.channels()))),
        (Border::Replicate, format!("Border<{ty}>.Replicate")),
        (Border::Wrap, format!("Border<{ty}>.Wrap")),
    ];
    let modes = [(Interpolation::Nearest, "Nearest"), (Interpolation::Bilinear, "Bilinear"), (Interpolation::Bicubic, "Bicubic")];
    let matrices: [[f32; 9]; 3] = [
        [1.0, 0.0, 1.5, 0.0, 1.0, -0.75, 0.0, 0.0, 1.0],
        [0.8, -0.6, 0.4, 0.6, 0.9, -1.1, 0.0, 0.0, 1.0],
        [1.1, 0.2, -0.5, -0.1, 0.9, 0.3, 0.03, 0.05, 1.0],
    ];
    let mut id = 0;
    let mut emit = |what: &str, result: Img<P>, call: String, setup: String| {
        id += 1;
        println!("test \"{name} {id} {what}\" {{\n    let source = {setup}\n    {call}\n    same_{name}(actual, {}u32, {}u32, [{}])\n}}",
            result.width(), result.height(), list(result.as_raw()));
    };
    let img = build(5, 4);
    let one = build(1, 1);
    for (border, b) in borders {
        for (mode, m) in modes {
            for matrix in matrices {
                let p = Projection::from_matrix(matrix).unwrap();
                let pb = format!("projection([{}])", list(&matrix));
                emit("warp", warp(&img, p, mode, border),
                    format!("let actual = warp{g}(source, {pb}, Interpolation.{m}, move {b})"), image(name, &img));
                let mut out = build(3, 6);
                let start = image(name, &out);
                warp_into(&img, p, mode, border, &mut out);
                emit("warp_into", out,
                    format!("let actual = {start}\n    warp_into{g}(source, {pb}, Interpolation.{m}, move {b}, mut actual)"), image(name, &img));
            }
            let far = |x: f32, y: f32| if x == 1.0 { (f32::NAN, y) } else if x == 2.0 { (1.0e9, -1.0e9) } else { (y - 0.25, x * 1.5) };
            let farb = "{ (x: f32, y: f32) -> (f32, f32) => if x == 1.0f32 { (f32.from_bits(2143289344u32), y) } else { if x == 2.0f32 { (1000000000.0f32, -1000000000.0f32) } else { ((y - 0.25f32), (x * 1.5f32)) } } }";
            emit("warp_with", warp_with(&img, far, mode, border),
                format!("let actual = warp_with{g}(source, {farb}, Interpolation.{m}, move {b})"), image(name, &img));
            let mut out = build(4, 2);
            let start = image(name, &out);
            warp_into_with(&one, far, mode, border, &mut out);
            emit("warp_into_with", out,
                format!("let actual = {start}\n    warp_into_with{g}(source, {farb}, Interpolation.{m}, move {b}, mut actual)"), image(name, &one));
            let t = 0.7f32;
            emit("rotate", rotate(&img, (1.0, 2.5), t, mode, border),
                format!("let actual = provide {{ BaFfi }} {{ rotate{g}(source, (1.0f32, 2.5f32), {}, Interpolation.{m}, move {b}) }}", t.lit()), image(name, &img));
            emit("rotate_about_center", rotate_about_center(&img, t, mode, border),
                format!("let actual = provide {{ BaFfi }} {{ rotate_about_center{g}(source, {}, Interpolation.{m}, move {b}) }}", t.lit()), image(name, &img));
            emit("rotate_about_center_no_crop", rotate_about_center_no_crop(&img, t, mode, border),
                format!("let actual = provide {{ BaFfi }} {{ rotate_about_center_no_crop{g}(source, {}, Interpolation.{m}, move {b}) }}", t.lit()), image(name, &img));
            let empty: Img<P> = build(0, 3);
            emit("empty", warp_with(&empty, far, mode, border),
                format!("let actual = warp_with{g}(source, {farb}, Interpolation.{m}, move {b})"), image(name, &empty));
        }
    }
}

fn main() {
    check("Luma_u8", Luma([200u8]));
    check("Rgb_u8", Rgb([200u8, 3, 90]));
    check("Rgba_u8", Rgba([200u8, 3, 90, 17]));
    check("Rgb_f32", Rgb([2.5f32, -0.0, 90.25]));
}
"""


def witness(name, channels, sub):
    ty = f"Ext_image__{name}<{sub}>"
    pixel = lambda parts: f"{ty} {{ field0: [{', '.join(parts)}] }}"
    n = range(channels)
    alpha = "p.field0[3]" if channels == 4 else "1.0f32" if sub == "f32" else "255u8"
    rgba = ", ".join(f"p.field0[{i}]" for i in ([0] * 3 if channels == 1 else range(3))) + ", " + alpha
    clamp = "x" if sub == "f32" else "if x < 255.0f32 { if x > 0.0f32 { x.to_u8() } else { 0u8 } } else { 255u8 }"
    saturate = "x" if sub == "f32" else "if x > 0.0f32 { if x < 255.0f32 { x.to_u8() } else { 255u8 } } else { 0u8 }"
    widen = "x" if sub == "f32" else "x.to_f32()"
    same = "a.data[i].to_bits() == data[i].to_bits()" if sub == "f32" else "a.data[i] == data[i]"
    buffer = f"Ext_image__ImageBuffer<{ty}, Vec<{sub}>>"
    return f"""
impl BaTrait_std_clone_Clone for {ty} {{
    fn clone_from(mut dst: Self, src: Self) -> () {{ dst = src }}
    fn clone_op(p: Self) -> Self {{ p }}
}}
impl BaTrait_image_Pixel<{sub}> for {ty} {{
    fn CHANNEL_COUNT() -> u8 {{ {channels}u8 }}
    fn blend(mut dst: Self, src: Self) -> () {{ assert false }}
    fn channels(p: Self) -> [{sub}] {{ p.field0[..] }}
    fn from_slice(data: [{sub}]) -> Self {{
        assert data.len() == {channels}
        {pixel([f"data[{i}]" for i in n])}
    }}
    fn map2__move_Self_Subpixel__move_Self_Subpixel_____Self_Subpixel(p: Self, b: Self, f: (move {sub}, move {sub}) -> {sub}) -> Self {{
        {pixel([f"f(move p.field0[{i}], move b.field0[{i}])" for i in n])}
    }}
    fn map_without_alpha__move_u8_____u8(p: Self, f: (move u8) -> u8) -> Self {{ assert false }}
    fn subpixel_as__P_Subpixel(move x: f32) -> {sub} {{ {saturate} }}
    fn subpixel_clamp_f32(move x: f32) -> {sub} {{ {clamp} }}
    fn subpixel_from_P_Subpixel(move x: {sub}) -> f32 {{ {widen} }}
    fn subpixel_into_f32(move x: {sub}) -> f32 {{ {widen} }}
    fn subpixel_into_f64(move x: {sub}) -> f64 {{ x.to_f64() }}
    fn subpixel_max_value() -> {sub} {{ assert false }}
    fn subpixel_zero() -> {sub} {{ {"0.0f32" if sub == "f32" else "0u8"} }}
    fn to_rgba(p: Self) -> Ext_image__Rgba<{sub}> {{
        Ext_image__Rgba<{sub}> {{ field0: [{rgba}] }}
    }}
    fn to_luma(p: Self) -> Ext_image__Luma<{sub}> {{ assert false }}
}}
impl BaIndex_BaTrait_image_Pixel_channels<{sub}> for {ty} {{
    fn get(p: Self, at: u64) -> {sub} {{ p.field0[at] }}
}}
impl BaIndex_BaTrait_image_Pixel_channels_mut<{sub}> for {ty} {{
    fn put(mut p: Self, at: u64, move value: {sub}) -> () {{ p.field0[at] = value }}
}}
{mutable_view(ty, channels, sub)}
fn mk_{name}_{sub}(width: u32, height: u32, move data: Vec<{sub}>) -> {buffer} {{
    {buffer} {{ width: width, height: height, _phantom: (), color: {CICP}, data: move data }}
}}
fn same_{name}_{sub}(a: {buffer}, width: u32, height: u32, data: [{sub}]) -> () {{
    assert a.width == width
    assert a.height == height
    assert a.data.len() == data.len()
    for i in 0..data.len() {{ assert {same} }}
}}
"""


@unittest.skipUnless(installed(), "needs the pinned tools and imageproc")
class ImageprocWarp(unittest.TestCase):
    def test_warp_family_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run([*CLI, IMAGEPROC / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            items = {f["name"]: f for f in json.loads((port / "translation.json").read_text())["functions"]}
            for name in NAMES:
                self.assertIsNone(items[name]["todo"], name)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(f"""
[package]
name = "imageproc-warp-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
imageproc = {{ path = {json.dumps(str(IMAGEPROC))}, default-features = false, features = ["rayon"] }}
""")
            (oracle / "src/main.rs").write_text(RUST)
            run = subprocess.run(["cargo", "run", "--quiet"], cwd=oracle, capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr)
            count = run.stdout.count('test "')
            witnesses = "".join(witness(*args) for args in [
                ("Luma", 1, "u8"), ("Rgb", 3, "u8"), ("Rgba", 4, "u8"), ("Rgb", 3, "f32"),
            ])
            (port / "warp_oracle.blood").write_text("namespace baport\n" + witnesses + """
fn projection(matrix: [f32; 9]) -> Projection {
    match geometric_transformations__Projection_from_matrix(matrix) {
        .Some(value) => value,
        .None => { assert false }
    }
}
""" + run.stdout)
            native = subprocess.run(
                ["blood", "--db", str(root / "db"), "test", "--engine", "native", "warp_oracle.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            if keep := os.environ.get("BA_KEEP"):
                Path(keep).write_text(output)
                Path(keep + ".blood").write_text((port / "warp_oracle.blood").read_text())
            self.assertEqual(native.returncode, 0, output[-6000:])
            self.assertIn(f"executed={count} passed={count} failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
