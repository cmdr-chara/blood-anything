"""Run text drawing with a mutable canvas shared across both visitors."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, TOOLCHAIN, installed
from test_imageproc_projected_view import image_value, mutable_view
from test_imageproc_text import ORACLE, WITNESSES


# A separate generic canvas makes an escaped, copied or reordered mutation
# observable even if two successive samples write the same color.
PROBE = r"""
pub trait Surface {
    fn stamp(&mut self, x: i32, y: i32, coverage: f32);
}
pub fn paint<T: Surface>(surface: &mut T, scale: impl Into<PxScale> + Copy, font: &impl Font, text: &str) {
    layout_glyphs(scale, font, text, |g, bb| {
        let left = bb.min.x as i32;
        let top = bb.min.y as i32;
        g.draw(|x, y, v| surface.stamp(x as i32 + left, y as i32 + top, v))
    });
}
pub fn reject_move<T: Surface>(surface: &mut T, scale: impl Into<PxScale> + Copy, font: &impl Font, text: &str) {
    layout_glyphs(scale, font, text, move |g, _| {
        g.draw(|x, y, v| surface.stamp(x as i32, y as i32, v))
    });
}
pub fn reject_field<T: Surface>(pair: &mut (T,T), scale: impl Into<PxScale> + Copy, font: &impl Font, text: &str) {
    layout_glyphs(scale, font, text, |g, _| {
        g.draw(|x, y, v| pair.1.stamp(x as i32, y as i32, v))
    });
}
"""

ORACLE_DRAW = r"""
impl Clamp<f32> for u8 {
    fn clamp(x: f32) -> u8 { x.clamp(0.0, 255.0) as u8 }
}
struct Recorder(Vec<(i32, i32, u32)>);
impl Surface for Recorder {
    fn stamp(&mut self, x: i32, y: i32, v: f32) { self.0.push((x, y, v.to_bits())); }
}
fn main() {
    for (text, x, y) in [("", 1, 0), (" ", 0, 1), ("A", 0, 0), ("AV", 1, 1), ("A é", -2, -1), ("角VA", 1, -2)] {
        let mut trace = Recorder(Vec::new());
        paint(&mut trace, 4.0, &Demo, text);
        let mut gray = image::GrayImage::from_pixel(5, 4, image::Luma([17]));
        let mut alpha = image::GrayAlphaImage::from_pixel(5, 4, image::LumaA([17, 91]));
        let copy = draw_text(&gray, image::Luma([200]), x, y, 4.0, &Demo, text);
        draw_text_mut(&mut gray, image::Luma([200]), x, y, 4.0, &Demo, text);
        assert_eq!(copy, gray);
        draw_text_mut(&mut alpha, image::LumaA([200, 145]), x, y, 4.0, &Demo, text);
        println!("{text}|{x}|{y}|{:?}|{:?}|{:?}", trace.0, gray.as_raw(), alpha.as_raw());
    }
}
"""

# Demo at four pixels has a 3x3 rectangle and half-pixel advances.
RASTER = r"""
layer Rectangular: BaGlyphRaster {
    fn pixels(glyph: Ext_ab_glyph__OutlinedGlyph) -> Vec<(u32, u32, f32)> {
        let w = (glyph.px_bounds.max.x - glyph.px_bounds.min.x).to_u32()
        let samples: Vec<(u32, u32, f32)> = []
        for y in 0u32..3u32 {
            for x in 0u32..w {
                let v = if w == 4u32 && (x == 0u32 || x == 3u32) { 0.5f32 } else { 1.0f32 }
                samples.push(move (x, y, v))
            }
        }
        samples
    }
}
struct Recorder { samples: Vec<(i32, i32, u32)> }
impl BaTrait_Surface for Recorder {
    fn stamp(mut out: Self, move x: i32, move y: i32, move v: f32) -> () {
        out.samples.push(move (x, y, v.to_bits()))
    }
}
"""


# The image dependency is release 0.25.9. Its LumaA<u8> blend truncates
# after normalizing and composing in f32.
SCALAR = """
impl BaTrait_std_clone_Clone for Demo {
    fn clone_op(p: Self) -> Self { p }
}
impl BaTrait_Clamp<f32> for u8 {
    fn clamp_T(move x: f32) -> Self {
        if x <= 0.0f32 { 0u8 } else { if x >= 255.0f32 { 255u8 } else { x.to_u8() } }
    }
}
impl BaTrait_std_convert_Into<f32> for u8 {
    fn into_T(move x: Self) -> f32 { x.to_f32() }
}
"""
BLEND = """
        let ba = dst.field0[1].to_f32() / 255.0f32
        let fa = src.field0[1].to_f32() / 255.0f32
        let bg = dst.field0[0].to_f32() / 255.0f32
        let fg = src.field0[0].to_f32() / 255.0f32
        let a = ba + fa - ba * fa
        if a != 0.0f32 {
            let luma = (fg * fa + bg * ba * (1.0f32 - fa)) / a
            dst.field0[0] = (255.0f32 * luma).to_u8()
            dst.field0[1] = (255.0f32 * a).to_u8()
        }
"""


def pixel(ty, count):
    yes = str(count == 2).lower()
    merge = BLEND if count == 2 else "dst = src"
    read = ", ".join(f"data[{j}]" for j in range(count))
    mapped = ", ".join(f"f(move p.field0[{j}], move q.field0[{j}])" for j in range(count))
    adjust = "f(move p.field0[0])" + (", g(move p.field0[1])" if count == 2 else "")
    source = f"""
@derive(Copy)
struct {ty} {{ field0: [u8; {count}] }}
impl BaTrait_std_clone_Clone for {ty} {{
    fn clone_op(p: Self) -> Self {{ p }}
}}
impl BaPixelHasAlpha for {ty} {{
    fn has_alpha() -> bool {{ {yes} }}
}}
impl BaPixelMapAlpha<u8> for {ty} {{
    fn map_with_alpha(p: Self, f: (move u8) -> u8, g: (move u8) -> u8) -> Self {{
        {ty} {{ field0: [{adjust}] }}
    }}
}}
impl BaTrait_image_Pixel<u8> for {ty} {{
    fn blend(mut dst: Self, src: Self) -> () {{ {merge} }}
    fn map2__move_Self_Subpixel__move_Self_Subpixel_____Self_Subpixel(p: Self, q: Self, f: (move u8, move u8) -> u8) -> Self {{
        {ty} {{ field0: [{mapped}] }}
    }}
    fn CHANNEL_COUNT() -> u8 {{ {count}u8 }}
    fn from_slice(data: [u8]) -> Self {{ {ty} {{ field0: [{read}] }} }}
    fn subpixel_zero() -> u8 {{ 0u8 }}
}}
@derive(Copy)
struct {ty}View {{ data: [{ty}; 20] }}
impl BaTrait_std_clone_Clone for {ty}View {{
    fn clone_op(p: Self) -> Self {{ p }}
}}
impl BaTrait_image_GenericImageView<{ty}> for {ty}View {{
    fn dimensions(p: Self) -> (u32, u32) {{ (5u32, 4u32) }}
    fn width(p: Self) -> u32 {{ 5u32 }}
    fn height(p: Self) -> u32 {{ 4u32 }}
    fn get_pixel(p: Self, move x: u32, move y: u32) -> {ty} {{ p.data[(y * 5u32 + x).to_u64()] }}
    fn pixel_CHANNEL_COUNT() -> u8 {{ {count}u8 }}
}}
"""
    return source + "impl BaView_BaTrait_image_Pixel_from_slice_mut<u8>" + mutable_view(
        ty, count, "u8"
    ).split("impl BaView_BaTrait_image_Pixel_from_slice_mut<u8>")[1]


def draw_checks(i, x, y, args, gray, alpha):
    for ty, color, init, output in (
        ("Gray", "200u8", [17], gray),
        ("Alpha", "200u8, 145u8", [17, 91], alpha),
    ):
        tag = f"{ty}{i}"
        raw = json.loads(output)
        src = f"{ty} {{ field0: {init} }}"
        initial = ", ".join([src] * 20)
        info = f'move {ty} {{ field0: [{color}] }}, {x}i32, {y}i32, {args}'
        buffer = f"Ext_image__ImageBuffer<{ty}, Vec<u8>>"
        yield f"        let orig{tag} = {ty}View {{ data: [{initial}] }}"
        yield f"        let copy{tag} = draw_text<{ty}, {ty}View, f32, Demo, u8>(orig{tag}, {info})"
        yield f"        let buf{tag} = {image_value(ty, 5, 4, init * 20)}"
        yield f"        draw_text_mut<{ty}, {buffer}, f32, Demo, u8>(mut buf{tag}, {info})"
        yield f"        let expected{tag}: Vec<u8> = {raw}"
        yield f"        assert copy{tag}.data == expected{tag}"
        yield f"        assert buf{tag}.data == expected{tag}"


def source():
    root = IMAGEPROC / "src"
    text = (root / "drawing/text.rs").read_text()
    canvas = (root / "drawing/canvas.rs").read_text()
    weights = (root / "pixelops.rs").read_text()
    defs = (root / "definitions.rs").read_text()
    return (
        'use image::{GenericImage, Pixel, ImageBuffer};\n'
        + defs[defs.index("pub type Image<"):defs.index("/// Image containers")]
        + defs[defs.index("pub trait Clamp<"):defs.index("/// Creates an implementation of Clamp")]
        + "mod canvas {\n" + canvas[:canvas.index("/// A canvas that blends")]
        + "}\nuse canvas::Canvas;\n"
        + weights[weights.index("pub fn weighted_sum"):weights.index("#[cfg(test)]")]
        + text[text.index("use ab_glyph::"):text.index("#[cfg(not(miri))")].replace(
            '#[doc=generate_mut_doc_comment!("draw_text")]', ""
        ) + PROBE
    )


@unittest.skipUnless(installed(), "requires pinned Blood, rustc and imageproc")
class ImageprocDrawText(unittest.TestCase):
    def run_ok(self, root, command):
        run = subprocess.run(
            command, cwd=root, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            capture_output=True, text=True,
        )
        self.assertEqual(run.returncode, 0, (run.stdout + run.stderr)[-4500:])
        return run.stdout

    def test_draw_text(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text("""
[package]
name = "glyphdraw"
version = "0.1.0"
edition = "2024"
[dependencies]
ab_glyph = { version = "=0.2.33", default-features = false, features = ["std"] }
image = { version = "=0.25.9", default-features = false }
""")
            rust = source()
            (root / "src/lib.rs").write_text(rust)
            (root / "src/main.rs").write_text(rust + ORACLE.split("fn main()")[0] + ORACLE_DRAW)
            port = root / "port"
            self.run_ok(root, [*CLI, root / "Cargo.toml", port])
            report = json.loads((port / "translation.json").read_text())
            rows = {item["name"]: item for item in report["functions"]}
            for name in ("layout_glyphs", "paint", "draw_text_mut", "draw_text"):
                self.assertIsNone(rows[name]["todo"], rows[name])
            for name in ("reject_move", "reject_field"):
                self.assertIsNotNone(rows[name]["todo"], rows[name])
            self.assertIn("draw_text_mut", rows["draw_text"]["calls"])
            for name in ("layout_glyphs", "weighted_sum"):
                self.assertIn(name, rows["draw_text_mut"]["calls"])
            output = self.run_ok(root, ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"])
            checks = [
                "namespace baport", WITNESSES, RASTER, SCALAR,
                pixel("Gray", 1), pixel("Alpha", 2),
                'test "draw with a nested visitor" {', '    provide { Rectangular } {',
            ]
            self.assertEqual(len(output.splitlines()), 6)
            for i, row in enumerate(output.splitlines()):
                text, x, y, trace, gray, alpha = row.split("|")
                args = f'move 4.0f32, Demo {{}}, "{text}"'
                checks += [
                    f"        let r{i} = Recorder {{ samples: [] }}",
                    f"        paint<Recorder, f32, Demo>(mut r{i}, {args})",
                ]
                checks.extend(draw_checks(i, x, y, args, gray, alpha))
                samples = json.loads(trace.replace("(", "[").replace(")", "]"))
                checks.append(f"        assert r{i}.samples.len() == {len(samples)}u64")
                for j, (px, py, bits) in enumerate(samples):
                    checks.append(f"        assert r{i}.samples[{j}] == ({px}i32, {py}i32, {bits}u32)")
            checks.extend(["    }", "}"])
            (port / "glyph_draw_test.blood").write_text("\n".join(checks) + "\n")
            self.run_ok(port, ["blood", "check", "--all-errors"])
            result = self.run_ok(port, ["blood", "test", "--engine", "native", "glyph_draw_test.blood"])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result)
