"""Fail-channel snapshots and the pinned image GenericImageView default method."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import IMAGE, installed as image_installed
from witness_stubs import complete
from test_typed import CLI, ROOT, TOOLCHAIN, installed


SOURCE = r"""
use std::cell::Cell;

#[derive(Clone, Copy)]
pub struct Packet<T> { pub item: T, pub pos: u32 }

pub struct Envelope<T> { pub packet: Packet<T> }
pub struct Handle<T>(Envelope<T>);
impl<T> std::ops::Deref for Handle<T> {
    type Target = Envelope<T>;
    fn deref(&self) -> &Envelope<T> { &self.0 }
}
impl<T> std::ops::DerefMut for Handle<T> {
    fn deref_mut(&mut self) -> &mut Envelope<T> {
        self.0.packet.pos += 1;
        &mut self.0
    }
}
pub fn projected<T: Copy>(h: &mut Handle<T>) -> &mut Packet<T> { &mut h.packet }
pub fn conditional<T: Copy>(h: &mut [Envelope<T>; 2], i: usize) -> &mut Packet<T> {
    &mut h[i].packet
}

fn check(pos: u32, trace: &mut u32) -> Result<(), u32> {
    *trace = *trace * 10 + 2;
    if pos > 5 { Err(pos) } else { Ok(()) }
}

pub fn record<'a, T>(input: &'a T, pos: u32, trace: &mut u32) -> Result<Packet<&'a T>, u32> {
    *trace = *trace * 10 + 1;
    if pos == 6 { return Err(19); }
    check(pos, trace)?;
    Ok(Packet { item: input, pos: { *trace = *trace * 10 + 3; pos } })
}

pub fn effects<'a>(input: &'a u8, pos: u32, trace: &mut u32) -> Result<Packet<&'a u8>, u32> {
    record({ *trace = *trace * 10 + 4; input }, { *trace = *trace * 10 + 5; pos }, trace)
}

pub fn cell(t: &Cell<u8>) -> Result<Packet<&Cell<u8>>, u32> { Ok(Packet { item: t, pos: 0 }) }
pub fn vector(t: &Vec<u8>) -> Result<Packet<&Vec<u8>>, u32> { Ok(Packet { item: t, pos: 0 }) }
pub fn mutable(t: &mut u8) -> Result<Packet<&mut u8>, u32> { Ok(Packet { item: t, pos: 0 }) }

fn pack<T>(pos: u32, item: T) -> Packet<T> { Packet { item, pos } }

pub fn borrow<'a, T>(pos: u32, t: &'a mut T, trace: &mut u32) -> Packet<&'a mut T> {
    *trace = *trace * 10 + 1;
    *trace = *trace * 10 + 2;
    pack(pos, t)
}

fn effectful<T>(pos: u32, item: T) -> Packet<T> {
    assert!(pos != 0);
    Packet { item, pos }
}
pub fn guarded(t: &mut u8, pos: u32) -> Packet<&mut u8> { effectful(pos, t) }
pub fn alternate<'a>(t: &'a mut u8, other: &'a mut u8, pos: u32) -> Packet<&'a mut u8> {
    if pos == 5 { return pack(pos, other); }
    pack(pos, t)
}
pub fn side_effect(t: &mut u8, pos: u32) -> Packet<&mut u8> {
    pack({ *t += 1; pos }, t)
}

#[derive(Clone, Copy)]
pub struct Hidden<'a, T> { pub item: T, pub extra: &'a Vec<u8> }
pub fn hidden<'a>(t: &'a u8, extra: &'a Vec<u8>) -> Result<Hidden<'a, &'a u8>, u32> {
    Ok(Hidden { item: t, extra })
}
"""

ORACLE = r"""
fn main() {
    println!("namespace baport");
    for (byte, pos) in [(0, 0), (255, 5), (17, 6), (128, u32::MAX)] {
        let mut value = byte;
        let mut log = 3;
        let record_mut = borrow(pos, &mut value, &mut log);
        *record_mut.item = 77;
        println!("test \"live record {pos}\" {{");
        println!("    let data: Vec<u8> = [{byte}u8]");
        println!("    let trace = 3u32");
        println!("    let live = borrow<u8>({pos}u32, mut data[..], mut trace)");
        println!("    assert live.pos == {}u32", record_mut.pos);
        println!("    live.item[0] = 77u8");
        println!("    assert trace == {log}u32 && data[0] == {value}u8");
        println!("}}");
        for name in ["record<u8>", "record__u8", "effects"] {
            let mut trace = 0;
            let value = if name == "effects" {
                effects(&byte, pos, &mut trace)
            } else {
                record(&byte, pos, &mut trace)
            };
            println!("test \"{name} {pos}\" {{");
            println!("    let trace = 0u32");
            println!("    let result = try {name}({byte}, {pos}, mut trace)");
            println!("    assert trace == {trace}");
            match value {
                Ok(p) => println!(
                    "    match result {{ .Ok(p) => {{ assert p.item == {} && p.pos == {} }}, .Err(_) => {{ assert false }} }}",
                    p.item, p.pos),
                Err(e) => println!(
                    "    match result {{ .Ok(_) => {{ assert false }}, .Err(e) => {{ assert e.value == {e} }} }}"),
            }
            println!("}}");
        }
    }
}
"""

WRITE = r"""
use std::ops::{Deref, DerefMut};

pub trait Read { type Sample: Copy; }
pub trait Store: Read {
    fn record(&mut self, offset: u32, value: Self::Sample);
}

pub struct Frame<I> { data: I, shift: u32 }
impl<I: DerefMut> Frame<I> where I::Target: Store + Sized {
    pub fn update(&mut self, at: u32, value: <I::Target as Read>::Sample) {
        self.data.record(at + self.shift, value);
    }
}
pub struct Sink { buffer: [u8; 4] }
fn frame<I>(data: I, shift: u32) -> Frame<I> { Frame { data, shift } }
pub fn bind(data: &mut Sink, shift: u32) -> Frame<&mut Sink> { frame(data, shift) }
impl Read for Sink { type Sample = u8; }
impl Store for Sink {
    fn record(&mut self, offset: u32, value: u8) {
        self.buffer[offset as usize] = value;
    }
}
pub fn update_sink(input: &mut Frame<&mut Sink>, at: u32, value: u8) {
    input.update(at, value);
}
pub fn replace<'a>(input: &mut Frame<&'a mut Sink>, other: &'a mut Sink) {
    input.data = other;
    input.update(0, 1);
}
pub struct Custom(Sink);
impl Deref for Custom {
    type Target = Sink;
    fn deref(&self) -> &Sink { &self.0 }
}
impl DerefMut for Custom {
    fn deref_mut(&mut self) -> &mut Sink { self.0.buffer[0] += 1; &mut self.0 }
}
pub fn indirect(input: &mut Frame<Custom>, at: u32, value: u8) {
    input.update(at, value);
}
"""

WRITE_ORACLE = r"""
fn main() {
    println!("namespace baport");
    for (shift, at) in [(0, 3), (1, 2), (1, 0), (0, 0)] {
        let mut sink = Sink { buffer: [7, 11, 13, 17] };
        let mut frame = bind(&mut sink, shift);
        update_sink(&mut frame, at, 21);
        update_sink(&mut frame, 0, 42);
        for call in ["Frame_I__update<Sink, u8>", "Frame_I__update___mut_Sink", "update_sink"] {
            println!("test \"{call} shift {shift} at {at}\" {{");
            println!("    let data: Vec<Sink> = [Sink {{ buffer: [7, 11, 13, 17] }}]");
            println!("    let frame = bind(mut data[..], {shift}u32)");
            let mode = if call.contains('<') { "move " } else { "" };
            println!("    {call}(mut frame, {at}u32, {mode}21u8)");
            println!("    {call}(mut frame, 0u32, {mode}42u8)");
            for (i, value) in sink.buffer.iter().enumerate() {
                println!("    assert data[0].buffer[{i}] == {value}");
            }
            println!("}}");
        }
    }
}
"""

IMAGE_CALLER = r"""
/// Copyable image for the default method's specialized call.
#[derive(Clone, Copy)]
pub struct FixedImage {
    /// Three columns and two rows of luminance samples.
    pub pixels: [u8; 6],
}

/// Copyable owner with the DerefMut bound required by SubImage.
#[derive(Clone, Copy)]
pub struct Storage {
    /// Image stored by value.
    pub frame: FixedImage,
}
impl std::ops::Deref for Storage {
    type Target = FixedImage;
    fn deref(&self) -> &FixedImage { &self.frame }
}
impl std::ops::DerefMut for Storage {
    fn deref_mut(&mut self) -> &mut FixedImage { &mut self.frame }
}

impl GenericImageView for FixedImage {
    type Pixel = Luma<u8>;
    fn dimensions(&self) -> (u32, u32) { (3, 2) }
    fn get_pixel(&self, x: u32, y: u32) -> Self::Pixel {
        Luma([self.pixels[(3 * y + x) as usize]])
    }
}

impl GenericImage for FixedImage {
    fn put_pixel(&mut self, x: u32, y: u32, pixel: Self::Pixel) {
        self.pixels[(3 * y + x) as usize] = pixel.0[0];
    }
}

/// Request a concrete instance of the default mutable view.
pub fn check_area(image: &mut FixedImage, rect: math::Rect) {
    let _ = image.sub_image(rect);
}

/// Instantiate both nested views on an ordinary reference.
pub fn check_nested(area: &mut SubImage<&mut FixedImage>, rect: math::Rect) {
    area.view(rect);
    area.sub_image(rect);
}

/// A custom Deref implementation cannot use the stored-reference ABI.
pub fn check_storage(area: &SubImage<Storage>, rect: math::Rect) {
    let _ = area.view(rect);
}

/// Track evaluation order on both exits.
pub fn ordered_view<'a>(
    image: &'a FixedImage, rect: math::Rect, trace: &mut u32,
) -> ImageResult<SubImage<&'a FixedImage>> {
    { *trace = *trace * 10 + 1; image }
        .try_view({ *trace = *trace * 10 + 2; rect })
}
"""

SUB_IMAGE_CALLER = r"""
impl<I: DerefMut + Copy> SubImage<I> {
    /// Evaluate the right operand before taking the mutable loan.
    pub fn shift(&mut self, step: u32) {
        self.deref_mut().xoffset += { self.inner.xoffset += 1; step };
    }
    /// A projection with additional effects cannot use this protocol.
    pub fn effectful(&mut self) -> &mut SubImageInner<I> {
        self.inner.xoffset += 1;
        &mut self.inner
    }
}
impl SubImage<crate::Storage> {
    /// Specialize the writeback.
    pub fn shift_storage(&mut self, step: u32) { self.shift(step); }
}
impl<I: DerefMut> SubImage<I> {
    /// An effect in the constructor must not be dropped.
    pub fn guarded_new(image: I, rect: Rect) -> Self {
        assert!(rect.width > 0);
        Self::new(image, rect)
    }
    /// Requires the assertion, even if the returned view is discarded.
    pub fn guarded_nested(&mut self, rect: Rect) -> SubImage<&mut I::Target> {
        SubImage::guarded_new(&mut *self.inner.image, rect)
    }
    /// Reject any replacement of the stored reference.
    pub fn swapped_nested(&mut self, rect: Rect) -> SubImage<&mut I::Target> where I: Default {
        self.inner.image = I::default();
        SubImage::new(&mut *self.inner.image, rect)
    }
    /// Selection through a variable index cannot use a direct field path.
    pub fn indexed_nested(&mut self, rect: Rect) -> SubImage<&mut I::Target> {
        let items = [&mut *self.inner.image];
        let value = items.into_iter().nth(rect.x as usize).unwrap();
        SubImage::new(value, rect)
    }
}
"""

IMAGE_ORACLE = r"""
use image::{FixedImage, GenericImage, GenericImageView, GrayImage, ImageError, ordered_view};
use image::error::ParameterErrorKind;
use image::math::Rect;

fn nested(mut image: FixedImage) {
    for (left, top, x, y, width, height) in [
        (1, 0, 0, 0, 2, 2), (1, 0, 1, 1, 1, 1), (1, 0, 2, 2, 0, 0),
        (u32::MAX, u32::MAX, 1, 1, 1, 1), (1, 0, 2, 0, 1, 1),
    ] {
        image.pixels[0] = 0;
        let outer = Rect { x: left, y: top, width: 2, height: 2 };
        let rect = Rect { x, y, width, height };
        let mut area = image::SubImage::new(&mut image, outer);
        print!("{left} {top} {x} {y} {width} {height}");
        if x == 2 && width == 1 {
            use std::panic::{catch_unwind, AssertUnwindSafe};
            assert!(catch_unwind(AssertUnwindSafe(|| { area.view(rect); })).is_err());
            assert!(catch_unwind(AssertUnwindSafe(|| { area.sub_image(rect); })).is_err());
        } else {
            image::check_nested(&mut area, rect);
            let shared = area.view(rect);
            let offsets = shared.offsets();
            assert_eq!(shared.dimensions(), (width, height));
            let before = shared.inner().pixels[0];
            let mut view = area.sub_image(rect);
            assert_eq!(view.offsets(), offsets);
            assert_eq!(view.dimensions(), (width, height));
            view.inner_mut().pixels[0] += 17;
            print!(" {} {} {before} {}", offsets.0, offsets.1, image.pixels[0]);
        }
        println!();
    }
}

fn main() {
    let image = FixedImage { pixels: [0, 5, 17, 99, 128, 255] };
    nested(image);
    let gray = GrayImage::from_raw(3, 2, image.pixels.to_vec()).unwrap();
    for (x, y, width, height) in [
        (0, 0, 3, 2), (1, 1, 2, 1), (2, 0, 1, 2), (3, 2, 0, 0),
        (3, 0, 1, 1), (1, 1, 1, 2), (u32::MAX, 0, 1, 0), (0, 1, 1, u32::MAX),
    ] {
        let rect = Rect { x, y, width, height };
        let mut trace = 0;
        let actual = ordered_view(&image, rect, &mut trace);
        let expected = gray.try_view(rect);
        print!("{x} {y} {width} {height} {trace}");
        match (actual, expected) {
            (Ok(a), Ok(b)) => {
                assert_eq!(a.offsets(), b.offsets());
                assert_eq!(a.dimensions(), b.dimensions());
                assert_eq!(a.inner().pixels.as_slice(), b.inner().as_raw());
                let (left, top) = a.offsets();
                let (w, h) = a.dimensions();
                print!(" {left} {top} {w} {h}");
                for pixel in a.inner().pixels { print!(" {pixel}"); }
                let mut target = image;
                let mut reference = gray.clone();
                let mut area = target.sub_image(rect);
                let mut native = reference.sub_image(rect);
                assert_eq!(area.dimensions(), (w, h));
                assert_eq!(area.offsets(), (left, top));
                area.inner_mut().pixels[4] += 7;
                native.inner_mut().as_mut()[4] += 7;
                if w > 0 && h > 0 {
                    area.put_pixel(w - 1, h - 1, image::Luma([83]));
                    native.put_pixel(w - 1, h - 1, image::Luma([83]));
                }
                assert_eq!(target.pixels.as_slice(), reference.as_raw());
                for pixel in target.pixels { print!(" {pixel}"); }
                let mut owned = image::SubImage::new(image::Storage { frame: image }, rect);
                owned.shift_storage(w);
                owned.shift_storage(h);
                assert_eq!(owned.inner().pixels, image.pixels);
                assert_eq!(owned.dimensions(), (w, h));
                assert_eq!(owned.offsets().1, top);
                print!(" {}", owned.offsets().0);
            }
            (Err(ImageError::Parameter(a)), Err(ImageError::Parameter(b))) => {
                assert!(matches!(a.kind(), ParameterErrorKind::DimensionMismatch));
                assert!(matches!(b.kind(), ParameterErrorKind::DimensionMismatch));
                assert!(std::panic::catch_unwind(|| {
                    let mut target = image;
                    let _ = target.sub_image(rect);
                }).is_err());
            }
            _ => panic!("unexpected view result"),
        }
        println!();
    }
}
"""

WITNESS = """
namespace baport
impl BaTrait_images_generic_image_GenericImageView<Luma<u8>> for FixedImage {
    fn dimensions(arg0: Self) -> (u32, u32) { FixedImage_dimensions(arg0) }
    fn get_pixel(arg0: Self, move x: u32, move y: u32) -> Luma<u8> { FixedImage_get_pixel(arg0, x, y) }
    fn width(arg0: Self) -> u32 { 3 }
    fn height(arg0: Self) -> u32 { 2 }
    fn pixel_CHANNEL_COUNT() -> u8 { 1 }
    fn pixel_blend(mut arg0: Luma<u8>, arg1: Luma<u8>) { arg0 = arg1 }
    fn pixel_invert(mut arg0: Luma<u8>) { arg0.field0[0] = 255u8 - arg0.field0[0] }
}
"""

MISS = """
    match result {
        .Ok(_) => { assert false },
        .Err(err) => {
            match err.value {
                .Parameter { field0 } => {
                    match field0.kind { .DimensionMismatch => (), _ => { assert false } }
                },
                _ => { assert false },
            }
        },
    }
"""


@unittest.skipUnless(installed(), "requires Blood and pinned rustc-dev")
class SharedResult(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"
        self.env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")

    def translate(self, source):
        subprocess.run([*CLI, source, self.port], env=self.env, check=True, stdout=subprocess.DEVNULL)
        report = json.loads((self.port / "translation.json").read_text())
        return {f["name"]: f["todo"] for f in report["functions"] + report["instances"]}

    def native(self, tests, count):
        path = self.port / "snapshots_test.blood"
        path.write_text(complete((self.port / "port.blood").read_text(), tests))
        subprocess.run(["blood", "check", "--all-errors", "--db", self.root / "check.db"],
                       cwd=self.port, env=self.env, check=True)
        result = subprocess.run(
            ["blood", "test", "--engine", "native", path.name, "--db", self.root / "test.db"],
            cwd=self.port, env=self.env,
            capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn(f"executed={count} passed={count} failed=0 skipped=0 refused=0", result.stdout)

    def test_copy_fields_and_effects(self):
        source = self.root / "fixture.rs"
        source.write_text(SOURCE)
        items = self.translate(source)
        for name in ("record", "record__u8", "effects", "borrow"):
            self.assertIsNone(items[name], name)
        for name in ("cell", "vector", "mutable", "hidden"):
            self.assertEqual(items[name], "escaping borrow", name)
        for name in ("guarded", "alternate", "side_effect", "projected", "conditional"):
            self.assertTrue(items[name], name)
        source.write_text(SOURCE + ORACLE)
        exe = self.root / "oracle"
        subprocess.run(["rustc", "+" + TOOLCHAIN, "--edition=2024", source, "-o", exe], check=True)
        self.native(subprocess.check_output([exe], text=True), 16)

    def test_field_write(self):
        source = self.root / "write.rs"
        source.write_text(WRITE)
        items = self.translate(source)
        for name in ("Frame_I__update", "Frame_I__update___mut_Sink", "update_sink"):
            self.assertIsNone(items[name], name)
        for name in ("indirect", "replace"):
            self.assertTrue(items[name], name)
        source.write_text(WRITE + WRITE_ORACLE)
        exe = self.root / "oracle"
        subprocess.run(["rustc", "+" + TOOLCHAIN, "--edition=2024", source, "-o", exe], check=True)
        self.native(subprocess.check_output([exe], text=True), 12)

    @unittest.skipUnless(image_installed(), "set BA_IMAGE_CHECKOUT to the pinned image checkout")
    def test_try_view(self):
        pins = json.loads((ROOT / "benchmarks/sources.json").read_text())
        revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=IMAGE, text=True)
        self.assertEqual(revision.strip(), pins["image-rs/image"])
        # Add a concrete caller to request specialization of the original default body.
        crate = self.root / "image"
        shutil.copytree(IMAGE / "src", crate / "src")
        for name in ("Cargo.toml", "Cargo.lock", "README.md"):
            if (IMAGE / name).exists():
                shutil.copy(IMAGE / name, crate)
        for name in ("examples", "benches", "tests"):
            (crate / name).symlink_to((IMAGE / name).resolve(), target_is_directory=True)
        with (crate / "src/lib.rs").open("a") as output:
            output.write(IMAGE_CALLER)
        with (crate / "src/images/sub_image.rs").open("a") as output:
            output.write(SUB_IMAGE_CALLER)
        items = self.translate(crate / "Cargo.toml")
        prefix = "images__sub_image__SubImage_I__"
        self.assertIsNone(items["check_nested"])
        for method in ("sub_image", "view"):
            for suffix in ("", "___mut_FixedImage"):
                self.assertIsNone(items[prefix + method + suffix])
        for rejected in ("view__Storage", "guarded_nested", "swapped_nested", "indexed_nested"):
            self.assertTrue(items[prefix + rejected])
        for method in ("deref_mut", "shift"):
            for suffix in ("", "__Storage"):
                self.assertIsNone(items[prefix + method + suffix])
        self.assertEqual(items[prefix + "effectful"], "mutable loan projection")
        writer = "images__sub_image__SubImageInner_I__put_pixel"
        for name in ("sub_image", "sub_image__FixedImage", writer):
            self.assertIsNone(items[name], name)
        self.assertEqual(items["check_area"], "unrepresented borrowed call argument")
        calls = ("try_view<Luma<u8>, FixedImage>", "try_view__FixedImage", "ordered_view")
        for call in calls:
            self.assertIsNone(items[call.split("<")[0]], call)
        (crate / "src/bin").mkdir(exist_ok=True)
        (crate / "src/bin/oracle.rs").write_text(IMAGE_ORACLE)
        rows = subprocess.check_output(
            ["cargo", "+" + TOOLCHAIN, "run", "--quiet", "--bin", "oracle"],
            cwd=crate, env=self.env, text=True,
        ).splitlines()
        self.assertEqual(len(rows), 13)
        tests = [WITNESS]
        traps = []
        for index, row in enumerate(rows[:5]):
            left, top, x, y, w, h, *expected = row.split()
            for suffix in ("<FixedImage>", "___mut_FixedImage"):
                setup = [
                    "    let raw: Vec<FixedImage> = [FixedImage { pixels: [0, 5, 17, 99, 128, 255] }]",
                    "    let area = sub_image__FixedImage(mut raw[..], Rect { x: 1, y: 0, width: 2, height: 2 })",
                    f"    area.inner.xoffset = {left}u32",
                    f"    area.inner.yoffset = {top}u32",
                    f"    let rect = Rect {{ x: {x}, y: {y}, width: {w}, height: {h} }}",
                ]
                shared = f"{prefix}view{suffix}(area, rect)"
                unique = f"{prefix}sub_image{suffix}(mut area, rect)"
                if not expected:
                    for call in (shared, unique):
                        traps.append("\n".join([
                            f'test "invalid nested {index}" {{', *setup, f"    let ignored = {call}", "}",
                        ]))
                    continue
                a, b, before, after = expected
                tests.extend([f'test "nested {index} {suffix}" {{', *setup, "    check_nested(mut area, rect)"])
                for name, call in (("shared", shared), ("unique", unique)):
                    tests.extend([
                        f"    let {name} = {call}",
                        f"    assert {name}.inner.xoffset == {a} && {name}.inner.yoffset == {b}",
                        f"    assert {name}.inner.xstride == {w} && {name}.inner.ystride == {h}",
                        f"    assert {name}.inner.image[0].pixels[0] == {before}",
                    ])
                tests.extend([
                    "    unique.inner.image[0].pixels[0] += 17u8",
                    f"    assert raw[0].pixels[0] == {after}",
                    "}",
                ])
        rows = rows[5:]
        for index, row in enumerate(rows):
            x, y, w, h, trace, *expected = row.split()
            for name in calls:
                tests.extend([
                    f'test "{name} rect {index}" {{',
                    "    let img = FixedImage { pixels: [0, 5, 17, 99, 128, 255] }",
                    f"    let rect = Rect {{ x: {x}, y: {y}, width: {w}, height: {h} }}",
                ])
                if name == "ordered_view":
                    tests.extend([
                        "    let trace = 0u32",
                        "    let result = try ordered_view(img, rect, mut trace)",
                        f"    assert trace == {trace}",
                    ])
                else:
                    tests.append(f"    let result = try {name}(img, rect)")
                if expected:
                    left, top, width, height, *pixels = expected[:10]
                    tests.extend([
                        "    match result { .Ok(v) => {",
                        f"        assert v.inner.xoffset == {left} && v.inner.yoffset == {top}",
                        f"        assert v.inner.xstride == {width} && v.inner.ystride == {height}",
                    ])
                    for i, pixel in enumerate(pixels):
                        tests.append(f"        assert v.inner.image.pixels[{i}] == {pixel}")
                    tests.append("    }, .Err(_) => { assert false } }")
                else:
                    tests.append(MISS)
                tests.append("}")
            if expected:
                for name in ("sub_image<Luma<u8>, FixedImage>", "sub_image__FixedImage"):
                    tests.extend([
                        f'test "{name} rect {index}" {{',
                        "    let raw: Vec<FixedImage> = [FixedImage { pixels: [0, 5, 17, 99, 128, 255] }]",
                        f"    let rect = Rect {{ x: {x}, y: {y}, width: {w}, height: {h} }}",
                        f"    let area = {name}(mut raw[..], rect)",
                        f"    assert area.inner.xoffset == {left} && area.inner.yoffset == {top}",
                        f"    assert area.inner.xstride == {width} && area.inner.ystride == {height}",
                        "    let source = images__sub_image__SubImage_I__inner_mut<FixedImage>(mut area)",
                        "    source[0].pixels[4] += 7u8",
                    ])
                    if int(w) and int(h):
                        tests.append(
                            f"    {writer}<FixedImage, Luma<u8>>(mut area.inner, "
                            f"{int(w)-1}u32, {int(h)-1}u32, move Luma<u8> {{ field0: [83u8] }})"
                        )
                    for i, pixel in enumerate(expected[10:-1]):
                        tests.append(f"    assert raw[0].pixels[{i}] == {pixel}")
                    tests.append("}")
                for suffix in ("<Storage>", "__Storage"):
                    tests.extend([
                        f'test "writeback {suffix} rect {index}" {{',
                        "    let img = FixedImage { pixels: [0, 5, 17, 99, 128, 255] }",
                        f"    let rect = Rect {{ x: {x}, y: {y}, width: {w}, height: {h} }}",
                        f"    let area = {prefix}new<Storage>(move Storage {{ frame: img }}, rect)",
                        f"    {prefix}shift{suffix}(mut area, {w}u32)",
                        f"    {prefix}shift{suffix}(mut area, {h}u32)",
                        f"    let result = {prefix}deref_mut{suffix}(mut area)",
                        "    assert result.len() == 1",
                        f"    assert result[0].xoffset == {expected[-1]} && result[0].yoffset == {top}",
                        f"    assert result[0].xstride == {width} && result[0].ystride == {height}",
                    ])
                    for i, pixel in enumerate(pixels):
                        tests.append(f"    assert result[0].image.frame.pixels[{i}] == {pixel}")
                    tests.append("}")
            else:
                for name in ("sub_image<Luma<u8>, FixedImage>", "sub_image__FixedImage"):
                    traps.append(f"""
test "invalid {name} {index}" {{
    let raw: Vec<FixedImage> = [FixedImage {{ pixels: [0, 5, 17, 99, 128, 255] }}]
    let rect = Rect {{ x: {x}, y: {y}, width: {w}, height: {h} }}
    let ignored = {name}(mut raw[..], rect)
}}
""")
        self.native("\n".join(tests), 48)
        self.assertEqual(len(traps), 12)
        for index, trap in enumerate(traps):
            path = self.port / "invalid.blood"
            path.write_text("namespace baport\n" + trap)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", self.root / f"trap-{index}.db", path.name],
                cwd=self.port, env=self.env, capture_output=True, text=True,
            )
            output = result.stdout + result.stderr
            self.assertNotEqual(result.returncode, 0, output)
            self.assertIn("blood trap: assertion_failed in baport:baport.panic_out_of_bounds", output)
