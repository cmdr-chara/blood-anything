"""Check an ab_glyph layout visitor against the pinned imageproc source."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, TOOLCHAIN, installed


# The trace distinguishes advances, kern ordering and missing outlines even
# when the final integer width coincides. Keep a visitor with mutable state.
PROBE = r"""
pub fn trace(scale: impl Into<PxScale> + Copy, font: &impl Font, text: &str) -> i32 {
    let mut trace: i32 = 0;
    layout_glyphs(scale, font, text, |_, bb| {
        trace = trace * 17 + bb.min.x as i32 * 3 + bb.max.x as i32 + bb.max.y as i32;
    });
    trace
}
pub fn reject_scale(scale: impl Into<PxScale>, font: &impl Font, c: char) -> GlyphId {
    let font = font.as_scaled(scale);
    font.glyph_id(c)
}
pub fn reject_position(scale: impl Into<PxScale> + Copy, id: GlyphId, p: impl Into<ab_glyph::Point>) -> ab_glyph::Glyph {
    id.with_scale_and_position(scale, p)
}
pub fn reject_borrow<S: Into<PxScale> + Copy, F: Font>(scale: S, f: &F) -> ab_glyph::PxScaleFont<&F> {
    f.as_scaled(scale)
}
"""

# A unit-square scale factor at 4px and a rectangular outline make the
# dependency contract small enough to implement independently in Blood.
ORACLE = r"""
use ab_glyph::{Outline, OutlineCurve::Line};
struct Demo;
impl Font for Demo {
    fn units_per_em(&self) -> Option<f32> { Some(4.0) }
    fn ascent_unscaled(&self) -> f32 { 3.0 }
    fn descent_unscaled(&self) -> f32 { -1.0 }
    fn line_gap_unscaled(&self) -> f32 { 0.0 }
    fn glyph_id(&self, c: char) -> GlyphId { GlyphId(c as u16) }
    fn h_advance_unscaled(&self, id: GlyphId) -> f32 {
        if id.0 == 32 { 1.0 } else { 2.5 }
    }
    fn h_side_bearing_unscaled(&self, _: GlyphId) -> f32 { 0.0 }
    fn v_advance_unscaled(&self, _: GlyphId) -> f32 { 0.0 }
    fn v_side_bearing_unscaled(&self, _: GlyphId) -> f32 { 0.0 }
    fn kern_unscaled(&self, first: GlyphId, second: GlyphId) -> f32 {
        if first.0 == 86 && second.0 == 65 { -1.0 } else { 0.0 }
    }
    fn outline(&self, id: GlyphId) -> Option<Outline> {
        if id.0 == 32 { return None }
        let (a, b, c, d) = (point(-1., 3.), point(2., 3.), point(2., 0.), point(-1., 0.));
        Some(Outline { bounds: Rect { min: a, max: c }, curves: vec![Line(a,b), Line(b,c), Line(c,d), Line(d,a)] })
    }
    fn glyph_count(&self) -> usize { 65536 }
    fn codepoint_ids(&self) -> ab_glyph::CodepointIdIter<'_> { unreachable!() }
    fn glyph_raster_image2(&self, _: GlyphId, _: u16) -> Option<ab_glyph::v2::GlyphImage<'_>> { None }
}
fn main() {
    for s in [0.0f32, 4.0, 5.5, 9.0] {
        for text in ["", " ", "A", "AV", "VA", "A V", "Vé角A", "AVAV"] {
            let (w,h) = text_size(s, &Demo, text);
            let mut trace: i32 = 0;
            let size = layout_glyphs(s, &Demo, text, |_, bb| {
                trace = trace * 17 + bb.min.x as i32 * 3 + bb.max.x as i32 + bb.max.y as i32;
            });
            assert_eq!(size, (w,h));
            println!("{s:?}|{text}|{w}|{h}|{trace}");
        }
    }
}
"""

WITNESSES = r"""
@derive(Copy)
pub struct Demo {}
impl BaTrait_ab_glyph_Font for Demo {}

impl BaIntoPxScale for f32 {
    fn convert(scale: Self) -> Ext_ab_glyph__PxScale {
        Ext_ab_glyph__PxScale { x: scale, y: scale }
    }
}

impl BaFontScale<f32> for Demo {
    fn as_scaled(font: Self, scale: f32) -> Ext_ab_glyph__PxScaleFont<Self> {
        Ext_ab_glyph__PxScaleFont<Self> { font: font, scale: BaIntoPxScale.convert(scale) }
    }
}
impl BaScaled_ascent for Demo {
    fn ascent(font: Self, scale: Ext_ab_glyph__PxScale) -> f32 { scale.y / 4.0f32 * 3.0f32 }
}
impl BaScaled_glyph_id for Demo {
    fn glyph_id(font: Self, scale: Ext_ab_glyph__PxScale, c: u32) -> Ext_ab_glyph__GlyphId {
        Ext_ab_glyph__GlyphId { field0: c.to_u16() }
    }
}
impl BaScaled_h_advance for Demo {
    fn h_advance(font: Self, scale: Ext_ab_glyph__PxScale, id: Ext_ab_glyph__GlyphId) -> f32 {
        scale.x / 4.0f32 * (if id.field0 == 32u16 { 1.0f32 } else { 2.5f32 })
    }
}
impl BaScaled_kern for Demo {
    fn kern(font: Self, scale: Ext_ab_glyph__PxScale, a: Ext_ab_glyph__GlyphId, b: Ext_ab_glyph__GlyphId) -> f32 {
        if a.field0 == 86u16 && b.field0 == 65u16 { -scale.x / 4.0f32 } else { 0.0f32 }
    }
}
impl BaScaled_outline_glyph for Demo {
    fn outline_glyph(font: Self, scale: Ext_ab_glyph__PxScale, move g: Ext_ab_glyph__Glyph) -> Option<Ext_ab_glyph__OutlinedGlyph> {
        if g.id.field0 == 32u16 { return .None }
        let sx = g.scale.x / 4.0f32
        let sy = g.scale.y / 4.0f32
        let left = (g.position.x - sx).floor()
        let right = (g.position.x + 2.0f32 * sx).ceil()
        let top = (g.position.y - 3.0f32 * sy).floor()
        let bottom = g.position.y.ceil()
        let a = xy(-1.0f32, 3.0f32)
        let b = xy(2.0f32, 3.0f32)
        let c = xy(2.0f32, 0.0f32)
        let d = xy(-1.0f32, 0.0f32)
        .Some(Ext_ab_glyph__OutlinedGlyph {
            glyph: move g,
            px_bounds: Ext_ab_glyph__Rect { min: xy(left, top), max: xy(right, bottom) },
            scale_factor: Ext_ab_glyph__PxScaleFactor { horizontal: sx, vertical: sy },
            outline: Ext_ab_glyph__Outline {
                bounds: Ext_ab_glyph__Rect { min: a, max: c },
                curves: [.Line { field0: a, field1: b }, .Line { field0: b, field1: c },
                         .Line { field0: c, field1: d }, .Line { field0: d, field1: a }]
            }
        })
    }
}
fn xy(x: f32, y: f32) -> Ext_ab_glyph__Point {
    Ext_ab_glyph__Point { x: x, y: y }
}
"""


@unittest.skipUnless(installed(), "requires pinned Blood, rustc and imageproc")
class ImageprocText(unittest.TestCase):
    def run_ok(self, root, command):
        run = subprocess.run(
            command, cwd=root, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            capture_output=True, text=True,
        )
        self.assertEqual(run.returncode, 0, (run.stdout + run.stderr)[-4500:])
        return run.stdout

    def test_scaled_font_layout_and_bounds(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            src = root / "src"
            src.mkdir()
            (root / "Cargo.toml").write_text("""
[package]
name = "glyphprobe"
version = "0.1.0"
edition = "2024"
[dependencies]
ab_glyph = { version = "=0.2.33", default-features = false, features = ["std"] }
""")
            source = (IMAGEPROC / "src/drawing/text.rs").read_text()
            visitor = source[source.index("use ab_glyph::"):source.index("/// Draws colored text")]
            (src / "lib.rs").write_text(visitor + PROBE)
            (src / "main.rs").write_text(visitor + ORACLE)
            port = root / "port"
            self.run_ok(root, [*CLI, root / "Cargo.toml", port])
            report = json.loads((port / "translation.json").read_text())
            rows = {item["name"]: item for item in report["functions"]}
            for name in ("layout_glyphs", "text_size", "trace"):
                self.assertIsNone(rows[name]["todo"], rows[name])
            for name in ("reject_scale", "reject_position", "reject_borrow"):
                self.assertIsNotNone(rows[name]["todo"], rows[name])
            for name in ("text_size", "trace"):
                self.assertIn("layout_glyphs", rows[name]["calls"])
            output = self.run_ok(root, ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"])
            checks = ["namespace baport", WITNESSES, 'test "scaled font layout" {']
            self.assertEqual(len(output.splitlines()), 32)
            for row in output.splitlines():
                scale, text, w, h, trace = row.split("|")
                args = f'<f32, Demo>(move {scale}f32, Demo {{}}, "{text}")'
                checks.append(f"    assert text_size{args} == ({w}u32, {h}u32)")
                checks.append(f"    assert trace{args} == {trace}i32")
            checks.append("}")
            (port / "glyph_test.blood").write_text("\n".join(checks) + "\n")
            self.run_ok(port, ["blood", "check", "--all-errors"])
            result = self.run_ok(port, ["blood", "test", "--engine", "native", "glyph_test.blood"])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result)

    def test_path_dependency_is_not_an_intrinsic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text("""
[package]
name = "glyphprobe"
version = "0.1.0"
edition = "2024"
[dependencies]
ab_glyph = { path = "other" }
""")
            other = root / "other"
            (other / "src").mkdir(parents=True)
            (other / "Cargo.toml").write_text("""
[package]
name = "ab_glyph"
version = "0.2.33"
edition = "2024"
""")
            (other / "src/lib.rs").write_text("""
pub struct PxScale;
pub struct PxScaleFont<F> { pub font: F, pub scale: PxScale }
pub trait Font {
    fn as_scaled<S: Into<PxScale>>(&self, scale: S) -> PxScaleFont<&Self>;
}
""")
            (root / "src/lib.rs").write_text("""
use ab_glyph::{Font, PxScale};
pub fn probe(font: &impl Font, scale: impl Into<PxScale> + Copy) {
    let _scaled = font.as_scaled(scale);
}
""")
            port = root / "port"
            self.run_ok(root, [*CLI, root / "Cargo.toml", port])
            self.assertNotIn("BaFontScale", (port / "port.blood").read_text())
            report = json.loads((port / "translation.json").read_text())
            self.assertIsNotNone(report["functions"][0]["todo"])
