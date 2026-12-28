"""Shared and mutable method calls on an exclusive field in a borrowed view."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, TOOLCHAIN, installed
from test_imageproc_witness_oracle import run


GRID = """
pub struct Grid<T> { pub pitch: u32, pub pixels: Vec<T> }
impl<T> Grid<T> {
    pub fn measure(&self, x: u32) -> u32 {
        assert!(x <= self.pitch);
        self.pitch - x
    }
    pub fn change(&mut self) { self.pitch += 1; }
    pub fn direct(&mut self) -> &mut T { &mut self.pixels[0] }
    pub fn store<'a>(&'a mut self, out: &mut Option<&'a T>) { *out = self.pixels.first(); }
    pub fn pixels(&self) -> &[T] { &self.pixels }
    pub fn publish<'a>(&'a self, out: &mut Option<&'a [T]>) { *out = Some(&self.pixels); }
}
"""

SOURCE = """
use plane::Grid;
pub trait Element { type Channel; }
impl Element for () { type Channel = u16; }
pub struct Band<'a> { pub grid: &'a mut Grid<<() as Element>::Channel>, pub start: u32 }
pub fn inspect<T: Copy>(b: &Band, tag: T) -> (u32, T) {
    (b.grid.measure(b.start), tag)
}
pub fn caller(b: &Band) -> (u32, u8) { inspect(b, 19) }
pub fn observe(b: &Band, ticks: &mut u32) -> u32 {
    b.grid.measure({ *ticks += 1; b.start })
}
pub fn literal(b: &Band) -> u32 { b.grid.measure(2) }
pub fn shift(b: &mut Band, n: u32) -> u32 {
    b.start += n;
    b.grid.measure(b.start)
}
pub fn shifted(b: &mut Band) -> u32 { shift(b, 1) + literal(b) }
pub fn advance(b: &mut Band, stop: bool) -> Option<u32> {
    b.start += 1;
    if stop { return None; }
    Some(b.grid.measure(b.start))
}
pub fn attempt(b: &mut Band, stop: bool) -> Option<u32> {
    let remaining = advance(b, stop)?;
    return Some(remaining + shift(b, 1));
}

pub struct Plane { pub width: u32 }
pub trait Probe { fn measure(&self, v: u32) -> u32; }
impl Probe for Plane { fn measure(&self, v: u32) -> u32 { self.width + v } }
pub struct Local<'a> { pub plane: &'a mut Plane, pub n: u32 }
pub fn local(b: &Local) -> u32 { b.plane.measure(b.n) }

pub fn change(b: &mut Band) { b.grid.change(); }
pub fn adjust<T: Copy>(b: &mut Band, tag: T) -> T { b.grid.change(); tag }
pub fn first(b: &mut Band) -> u8 { adjust(b, 23) }
pub fn second(b: &mut Band) -> u8 { first(b) }
pub fn direct<'a>(b: &'a mut Band) -> &'a mut u16 { b.grid.direct() }
pub fn store<'a>(b: &'a mut Band, out: &mut Option<&'a u16>) { b.grid.store(out); }
pub fn leak<'a>(b: &'a Band) -> &'a [u16] { b.grid.pixels() }
pub fn escape<'a>(b: &'a Band, out: &mut Option<&'a [u16]>) { b.grid.publish(out); }
pub fn redirect<'a>(b: &mut Band<'a>, grid: &'a mut Grid<u16>) { b.grid = grid; }
pub fn consume(b: Band) -> u32 { b.grid.measure(b.start) }
pub fn make(grid: &mut Grid<u16>) -> Band<'_> { Band { grid, start: 2 } }
pub fn construct(grid: &mut Grid<u16>) -> u32 {
    let b = Band { grid, start: 1 };
    literal(&b)
}
pub fn scoped(pitch: u32) -> u32 {
    let mut grid = Grid { pitch, pixels: vec![41u16] };
    let mut b = Band { grid: &mut grid, start: 0 };
    change(&mut b);
    grid.pitch
}
pub fn reused(pitch: u32) -> u32 {
    let mut grid = Grid { pitch, pixels: vec![41u16] };
    let mut b = Band { grid: &mut grid, start: 0 };
    change(&mut b);
    change(&mut b);
    grid.pitch
}
pub fn captured(pitch: u32) -> u32 {
    let mut grid = Grid { pitch, pixels: vec![41u16] };
    let mut b = Band { grid: &mut grid, start: 0 };
    change(&mut b);
    let read = || literal(&b);
    read()
}
pub struct Other<'a> { grid: &'a mut Grid<std::cell::Cell<u16>>, start: u32 }
pub fn hidden(b: &Other) -> u32 { b.grid.measure(b.start) }
pub struct Pair<'a> { grid: &'a mut Grid<u16>, pub second: &'a mut Grid<u16>, start: u32 }
pub fn ambiguous(b: &Pair) -> u32 { b.grid.measure(b.start) }
pub struct Guard<'a> { grid: &'a mut Grid<u16>, start: u32 }
impl Drop for Guard<'_> { fn drop(&mut self) { self.grid.change() } }
pub fn guarded(b: &Guard) -> u32 { b.grid.measure(b.start) }
pub struct Token;
impl Drop for Token { fn drop(&mut self) { panic!(); } }
pub struct Owned<'a> { grid: &'a mut Grid<Token>, start: u32 }
pub fn nested_drop(b: &Owned) -> u32 { b.grid.measure(b.start) }
pub struct Wrapper(pub Grid<u16>);
impl std::ops::Deref for Wrapper {
    type Target = Grid<u16>;
    fn deref(&self) -> &Grid<u16> { panic!() }
}
pub struct Indirect<'a> { wrapped: &'a mut Wrapper, start: u32 }
pub fn indirect(b: &Indirect) -> u32 { b.wrapped.measure(b.start) }
"""

ORACLE = r"""
use plane::Grid;
use probe::*;
fn main() {
    for (pitch, start) in [(2, 0), (6, 4), (17, 3)] {
        let mut grid = Grid { pitch, pixels: vec![41] };
        let mut b = Band { grid: &mut grid, start };
        let mut ticks = 0;
        let (x, tag) = inspect(&b, 19u8);
        assert_eq!((x, tag), caller(&b));
        let value = observe(&b, &mut ticks);
        let result = shifted(&mut b);
        let end = b.start;
        b.start = start;
        assert_eq!(attempt(&mut b, true), None);
        let after_stop = b.start;
        b.start = start;
        let continued = attempt(&mut b, false).unwrap();
        let mut plane = Plane { width: pitch };
        let alternate = local(&Local { plane: &mut plane, n: start });
        assert_eq!((b.grid.pitch, b.grid.pixels[0]), (pitch, 41));
        change(&mut b);
        let changed = b.grid.pitch;
        assert_eq!(scoped(pitch), changed);
        let mut tags = [0u8; 4];
        tags[0] = adjust(&mut b, 23u8);
        tags[1] = adjust(&mut b, 23u8);
        tags[2] = first(&mut b);
        tags[3] = second(&mut b);
        assert_eq!(tags, [23; 4]);
        println!("{pitch} {start} {x} {tag} {value} {ticks} {result} {end} {alternate} \
                  {after_stop} {continued} {} {changed} {} {}", b.start, b.grid.pitch, b.grid.pixels[0]);
    }
    assert!(std::panic::catch_unwind(|| {
        let mut grid = Grid { pitch: 1, pixels: vec![] };
        literal(&Band { grid: &mut grid, start: 0 })
    }).is_err());
}
"""


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("rustup")
    and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires Blood and pinned rustc-dev",
)
class ExclusiveViewReads(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"
        (self.root / "src").mkdir()

    def translate(self, manifest):
        run([*CLI, manifest, self.port], ROOT)
        report = json.loads((self.port / "translation.json").read_text())
        return {item["name"]: item["todo"] for item in report["functions"] + report["instances"]}

    def compare(self, cases):
        (self.port / "reads_test.blood").write_text("namespace baport\n" + "\n".join(cases))
        check = run(["blood", "--db", self.root / "check", "check", "--json", "--all-errors"], self.port)
        report = json.loads(check)
        self.assertTrue(report["ok"], report)
        self.assertEqual(report["diagnostics"], [])
        result = run(["blood", "--db", self.root / "test", "test", "--engine", "native"], self.port)
        count = len(cases)
        self.assertIn(f"listed=0 picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0", result)

    def test_read_through_loan(self):
        plane = self.root / "plane"
        (plane / "src").mkdir(parents=True)
        (plane / "Cargo.toml").write_text('[package]\nname="plane"\nversion="0.1.0"\nedition="2024"\n')
        (plane / "src/lib.rs").write_text(GRID)
        manifest = self.root / "Cargo.toml"
        manifest.write_text('[package]\nname="probe"\nversion="0.1.0"\nedition="2024"\n'
                            '[dependencies]\nplane={path="plane"}\n')
        (self.root / "src/lib.rs").write_text(SOURCE)
        (self.root / "src/main.rs").write_text(ORACLE)
        todos = self.translate(manifest)
        for name in ("inspect", "inspect__u8", "caller", "observe", "literal", "shift", "shifted",
                     "advance", "attempt", "Plane_measure", "local", "change", "adjust",
                     "adjust__u8", "first", "second", "scoped"):
            self.assertIsNone(todos[name], name)
        for name in ("direct", "store", "leak", "escape", "redirect", "consume", "make", "construct",
             "hidden", "ambiguous", "guarded", "nested_drop", "indirect", "reused", "captured"):
            self.assertTrue(todos[name], name)
        rows = subprocess.check_output(["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=self.root,
                                       text=True, stderr=subprocess.PIPE).splitlines()
        self.assertEqual(len(rows), 3)
        cases = []
        for row in rows:
            (pitch, start, x, tag, value, ticks, result, end, alternate,
             after_stop, continued, after_return, changed, final_pitch, pixel) = row.split()
            cases.append(f"""
test "loan {pitch}" {{
    let grid = Ext_plane__Grid<u16> {{ pitch: {pitch}, pixels: [41] }}
    let b = BandView {{ grid: move grid, start: {start} }}
    assert inspect<u8>(b, move 19u8) == ({x}u32, {tag}u8)
    assert inspect__u8(b, 19) == ({x}u32, {tag}u8)
    assert caller(b) == ({x}u32, {tag}u8)
    let ticks: u32 = 0
    assert observe(b, mut ticks) == {value} && ticks == {ticks}
    assert shifted(mut b) == {result} && b.start == {end}
    b.start = {start}
    assert attempt(mut b, true) == Option<u32>.None && b.start == {after_stop}
    b.start = {start}
    assert attempt(mut b, false) == Option<u32>.Some({continued}) && b.start == {after_return}
    assert b.grid.pitch == {pitch} && b.grid.pixels[0] == 41
    change(mut b)
    assert b.grid.pitch == {changed}
    assert scoped({pitch}) == {changed}
    assert adjust<u8>(mut b, move 23u8) == 23
    assert adjust__u8(mut b, 23) == 23
    assert first(mut b) == 23
    assert second(mut b) == 23
    assert b.grid.pitch == {final_pitch} && b.grid.pixels[0] == {pixel}
    let p = LocalView {{ plane: Plane {{ width: {pitch} }}, n: {start} }}
    assert local(p) == {alternate} && Plane_measure(p.plane, {start}) == {alternate}
}}
""")
        self.compare(cases)
        (self.port / "panic_test.blood").write_text("""
namespace baport
test "short grid" {
    let grid = Ext_plane__Grid<u16> { pitch: 1, pixels: [] }
    let b = BandView { grid: move grid, start: 0 }
    let result = literal(b)
}
""")
        panic = subprocess.run(["blood", "--db", self.root / "trap", "test", "--engine", "native",
                                "panic_test.blood"], cwd=self.port, capture_output=True, text=True,
                               env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"))
        output = panic.stdout + panic.stderr
        self.assertNotEqual(panic.returncode, 0, output)
        self.assertIn("listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", output)
        self.assertIn("blood trap:", output)

    @unittest.skipUnless(installed(), "requires BA_IMAGEPROC_CHECKOUT")
    def test_imageproc_sink_lengths(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        self.assertEqual(run(["git", "rev-parse", "HEAD"], checkout).strip(), pinned["image-rs/imageproc"])
        todos = self.translate(checkout / "Cargo.toml")
        for sink in ("Row", "ColumnMut"):
            self.assertIsNone(todos[f"distance_transform__{sink}_____len"])
            self.assertIsNone(todos[f"distance_transform__{sink}_____put"])
        for name in ("euclidean_squared_distance_transform", "distance_transform_1d_mut",
                     "distance_transform_impl", "distance_transform", "distance_transform_mut",
                     "open", "close", "dilate", "erode", "open_mut", "close_mut", "dilate_mut", "erode_mut"):
            self.assertIsNone(todos[name], name)

        # Run the private Rust impls from the same pinned source as the translation.
        source = (checkout / "src/distance_transform.rs").read_text()
        sinks = source[source.index("pub fn euclidean_squared_distance_transform("):source.index("#[cfg(test)]")]
        definitions = (checkout / "src/definitions.rs").read_text()
        alias = next(line for line in definitions.splitlines() if line.startswith("pub type Image<"))
        (self.root / "Cargo.toml").write_text("""
[package]
name = "sink-oracle"
version = "0.1.0"
edition = "2024"
[dependencies]
image = { version = "=0.25.9", default-features = false }
""")
        (self.root / "src/main.rs").write_text("""
use image::{GenericImage, GenericImageView, ImageBuffer, Pixel, Luma};
""" + alias + "\n" + sinks + """
fn main() {
    for (w, h) in [(0, 5), (3, 0), (1, 1), (7, 2), (2, 7)] {
        let mut image = Image::new(w, h);
        let row = Row { image: &mut image, row: 0 }.len();
        let col = ColumnMut { image: &mut image, column: 0 }.len();
        if w > 0 && h > 0 {
            Row { image: &mut image, row: h - 1 }.put(0, 3.25);
            ColumnMut { image: &mut image, column: w - 1 }.put(0, -2.5);
        }
        print!("{w} {h} {row} {col}");
        for pixel in image.as_raw() { print!(" {pixel:?}"); }
        let input = Image::from_fn(w, h, |x, y| Luma([u8::from((x + 2*y) % 5 == 2)]));
        let result = euclidean_squared_distance_transform(&input);
        print!("|{:?}|", input.as_raw());
        for pixel in result.as_raw() { print!(" {}", pixel.to_bits()); }
        println!();
    }
}
""")
        rows = subprocess.check_output(["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=self.root,
                                       text=True, stderr=subprocess.PIPE).splitlines()
        self.assertEqual(len(rows), 5)
        cases = []
        for row in rows:
            dimensions, raw, expected = row.split("|")
            width, height, horizontal, vertical, *pixels = dimensions.split()
            self.assertEqual(len(pixels), int(width) * int(height))
            self.assertEqual(len(expected.split()), len(pixels))
            data = ", ".join(["0.0"] * (int(width) * int(height)))
            writes = ""
            if pixels:
                writes = f"""
    r.row = {int(height) - 1}
    distance_transform__Row_____put(mut r, 0, 3.25)
    c.image = move r.image
    c.column = {int(width) - 1}
    distance_transform__ColumnMut_____put(mut c, 0, -2.5)
"""
                writes += "\n".join(f"    assert c.image.data[{i}] == {pixel}f64"
                                    for i, pixel in enumerate(pixels))
            cases.append(f"""
test "dimensions {width}x{height}" {{
    let source = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{
        width: {width}, height: {height}, _phantom: (), data: {raw},
        color: Ext_image__metadata__cicp__CicpRgb {{
            primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant
        }}
    }}
    let squared = euclidean_squared_distance_transform(source)
    let expected: Vec<u64> = [{", ".join(expected.split())}]
    assert squared.width == {width} && squared.height == {height}
    assert squared.data.len() == expected.len()
    for i in 0u64..expected.len() {{ assert squared.data[i].to_bits() == expected[i] }}
    let image = Ext_image__ImageBuffer<Ext_image__Luma<f64>, Vec<f64>> {{
        width: {width}, height: {height}, _phantom: (), data: [{data}],
        color: Ext_image__metadata__cicp__CicpRgb {{
            primaries: Ext_image__metadata__CicpColorPrimaries.SRgb,
            transfer: Ext_image__metadata__CicpTransferCharacteristics.Bt709,
            luminance: Ext_image__metadata__cicp__DerivedLuminance.Constant
        }}
    }}
    let r = RowView {{ image: image.clone(), row: 0 }}
    let c = ColumnMutView {{ image: move image, column: 0 }}
    assert distance_transform__Row_____len(r) == {horizontal}
    assert distance_transform__ColumnMut_____len(c) == {vertical}
{writes}
}}
""")
        self.compare(cases)
