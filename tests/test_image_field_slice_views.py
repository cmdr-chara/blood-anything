"""Set BA_IMAGE_CHECKOUT to the pinned image source tree to run this test."""
import json
import os
import re
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from witness_stubs import complete

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]
IMAGE = os.environ.get("BA_IMAGE_CHECKOUT")

ORDER_SOURCE = r"""
use std::cmp::Ordering;
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind { A, B, C }
impl PartialOrd for Kind {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        match (*self, *other) {
            (Kind::A, Kind::B) => Some(Ordering::Greater),
            (Kind::B, Kind::A) => Some(Ordering::Less),
            (Kind::A, Kind::A) | (Kind::B, Kind::B) | (Kind::C, Kind::C) => Some(Ordering::Equal),
            _ => None,
        }
    }
    fn lt(&self, other: &Self) -> bool { *self == Kind::C && *other == Kind::A }
}
pub fn comparisons(a: Kind, b: Kind) -> u32 {
    (a < b) as u32 + 2*(a <= b) as u32 + 4*(a >= b) as u32 + 8*(a > b) as u32
}
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Axis(i32, u32);
pub fn middle(x: i32, y: i32, z: i32) -> u32 {
    let mut axes = [Axis(x, 7), Axis(y, 9), Axis(z, 2)];
    axes.sort();
    axes[1].1
}
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd)]
pub struct Custom(i32);
impl Ord for Custom {
    fn cmp(&self, other: &Self) -> Ordering { other.0.cmp(&self.0) }
}
pub fn custom(values: &mut [Custom]) { values.sort(); }
"""


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup"), "requires Blood and rustup")
class LayoutOrdering(unittest.TestCase):
    def test_ordering_and_override(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "input.rs"
            source.write_text(ORDER_SOURCE)
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, source, port, "--verify", "--edges", "--count", "128"],
                           check=True, env=env, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            self.assertIn("middle", report["verified_symbols"])
            blocked = {f["name"]: f["todo"] for f in report["functions"] if f["todo"]}
            self.assertEqual(blocked["custom"], "sort of a non-scalar element")
            source.write_text(ORDER_SOURCE + r"""
fn main() {
    use Kind::*;
    for a in [A, B, C] {
        for b in [A, B, C] {
            println!("{}", comparisons(a, b));
        }
    }
}
""")
            subprocess.run(["rustc", source, "-o", root / "oracle"], check=True)
            results = subprocess.check_output([root / "oracle"], text=True).splitlines()
            pairs = [(a, b) for a in "ABC" for b in "ABC"]
            lines = ['namespace baport', 'test "override and default methods" {']
            for (a, b), result in zip(pairs, results, strict=True):
                lines.append(f"assert comparisons(.{a}, .{b}) == {result}u32")
            lines.append("assert middle(1, 1, 1) == 7u32")
            (port / "compare_test.blood").write_text("\n".join(lines + ["}"]))
            result = subprocess.run(["blood", "test", "--engine", "native", "compare_test.blood"],
                                    cwd=port, env=env, text=True, capture_output=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout + result.stderr)

ORACLE = r"""
use image::{ColorType, FlatSamples, GenericImage, GenericImageView, GrayImage, Luma};
use image::flat::{Error, SampleLayout, NormalForm::*};

fn main() {
    let mut buffer = GrayImage::from_raw(2, 1, vec![7, 9]).unwrap();
    let rect = image::math::Rect::from_xy_ranges(1..2, 0..1);
    let mut crop = image::SubImage::new(&mut buffer, rect);
    assert_eq!(crop.inner().width(), 2);
    crop.inner_mut().as_mut()[0] = 52;
    assert_eq!(crop.inner().as_raw(), &[52, 9]);
    assert_eq!(buffer.as_raw(), &[52, 9]);
    let mut src = GrayImage::from_raw(2, 1, vec![7, 9]).unwrap();
    let view = src.as_flat_samples_mut();
    assert_eq!(view.layout.width, 2);
    assert_eq!(view.layout.channels, 1);
    view.samples[0] = 43;
    assert_eq!(src.as_flat_samples().samples[0], 43);
    assert_eq!(src.as_flat_samples().layout.height, 1);
    assert_eq!(src.as_pixel_view().image_slice(), &[43, 9]);
    src.as_pixel_view_mut().image_mut_slice()[1] = 77;
    assert_eq!(src.as_raw(), &[43, 77]);
    assert_eq!(src.to_pixel_view().unwrap().image_slice(), &[43, 77]);
    src.to_pixel_view_mut().unwrap().image_mut_slice()[1] = 81;
    assert_eq!(src.as_raw(), &[43, 81]);
    assert_eq!(image::DynamicImage::ImageLuma8(src).as_flat_samples_u8().unwrap().samples[0], 43);
    let mut src = GrayImage::from_raw(2, 1, vec![7, 9, 11]).unwrap();
    let pixels = src.subpixels_mut();
    assert_eq!(pixels.len(), 2);
    pixels[1] = 43;
    assert_eq!(src.as_raw(), &[7, 43, 11]);
    assert_eq!(GrayImage::new(0, 1).subpixels_mut().len(), 0);

    let mut src = FlatSamples {
        samples: vec![23u8, 47],
        layout: SampleLayout::row_major_packed(1, 2, 1),
        color_hint: Some(ColorType::L8),
    };
    src.as_mut::<u8>().samples[0] = 35;
    src.as_mut_slice::<u8>()[1] = 93;
    assert_eq!(src.as_ref::<u8>().samples[1], 93);
    assert_eq!(src.as_slice::<u8>()[0], 35);
    *src.get_mut_sample::<u8>(0, 1, 0).unwrap() = 64;
    assert_eq!(src.samples[1], 64);
    assert_eq!(src.get_sample::<u8>(0, 1, 0), Some(&64));
    assert_eq!(src.get_sample::<u8>(1, 1, 0), None);
    assert!(src.get_mut_sample::<u8>(1, 1, 0).is_none());
    src.layout.width = 3;
    assert!(src.get_mut_sample::<u8>(0, 2, 0).is_none());
    assert_eq!(src.get_sample::<u8>(0, 2, 0), None);
    assert!(src.image_slice::<u8>().is_none());
    assert!(src.image_mut_slice::<u8>().is_none());
    assert!(matches!(src.as_view_with_mut_samples::<Luma<u8>>(), Err(Error::TooLarge)));
    src.layout.channels = 2;
    assert!(matches!(src.as_view_with_mut_samples::<Luma<u8>>(), Err(Error::ChannelCountMismatch(2, 1))));
    src.layout.channels = 1;
    src.layout.width = 0;
    assert_eq!(src.image_mut_slice::<u8>().unwrap().len(), 0);
    src.layout.width = 1;
    src.samples = vec![11, 13];
    src.image_mut_slice::<u8>().unwrap()[0] = 19;
    assert_eq!(src.image_slice::<u8>().unwrap(), &[19]);
    let mut outer = src.as_view_with_mut_samples::<Luma<u8>>().unwrap();
    assert_eq!(outer.samples().len(), 2);
    assert_eq!(outer.image_mut_slice().len(), 1);
    *outer.get_mut_sample(0, 0, 0).unwrap() = 15;
    assert_eq!(outer.samples()[0], 15);
    assert_eq!(outer.image_slice(), &[15]);
    assert_eq!(outer.get_sample(0, 0, 0), Some(&15));
    assert_eq!(outer.get_sample(0, 1, 0), None);
    assert!(outer.get_mut_sample(0, 1, 0).is_none());
    outer.image_mut_slice()[0] = 17;
    assert_eq!(src.samples, [17, 13]);
    src.samples = vec![21, 23];
    let mut modified = src.as_view_mut::<Luma<u8>>().unwrap();
    *modified.get_mut_sample(0, 0, 0).unwrap() = 27;
    assert_eq!(modified.image_slice(), &[27]);
    assert_eq!(modified.get_sample(0, 0, 0), Some(&27));
    assert_eq!(modified.get_sample(1, 0, 0), None);
    assert!(modified.get_mut_sample(1, 0, 0).is_none());
    modified.image_mut_slice()[0] = 29;
    assert_eq!(modified.image_slice(), &[29]);
    assert_eq!(src.samples[1], 23);

    src.layout = SampleLayout::row_major_packed(1, 2, 1);
    assert_eq!(src.as_view::<Luma<u8>>().unwrap().image_slice(), &[29, 23]);
    src.as_view_mut::<Luma<u8>>().unwrap().image_mut_slice()[1] = 33;
    assert_eq!(src.samples, [29, 33]);
    let upgraded = src.as_view_with_mut_samples::<Luma<u8>>().unwrap().try_upgrade().unwrap();
    assert_eq!(upgraded.image_slice(), &[29, 33]);
    assert_eq!(src.clone().try_into_buffer::<Luma<u8>>().unwrap().as_raw(), &[29, 33]);
    src.layout = SampleLayout::row_major_packed(1, 3, 1);
    assert!(matches!(src.as_view::<Luma<u8>>(), Err(Error::TooLarge)));
    assert!(matches!(src.as_view_mut::<Luma<u8>>(), Err(Error::TooLarge)));
    assert!(matches!(src.clone().try_into_buffer::<Luma<u8>>(), Err((Error::TooLarge, _))));
    src.layout = SampleLayout::row_major_packed(2, 3, 1);
    assert!(matches!(src.as_view::<Luma<u8>>(), Err(Error::ChannelCountMismatch(2, 1))));
    assert!(matches!(src.as_view_mut::<Luma<u8>>(), Err(Error::ChannelCountMismatch(2, 1))));
    src.layout.width_stride = 1;
    assert!(matches!(src.as_view_mut::<Luma<u8>>(), Err(Error::NormalFormRequired(PixelPacked))));
    for (channels, channel_stride, width, width_stride, height, height_stride) in [
        (3, 1, 2, 3, 4, 6), (3, 1, 2, 12, 4, 3), (2, 1, 4, 3, 3, 13),
        (2, 12, 4, 1, 3, 4), (2, 1, 3, 1, 2, 2), (1, 1, 2, 1, 1, 2),
        (1, 1, 0, 1, 3, 0), (1, 1, 2, usize::MAX, 1, 2),
        (3, usize::MAX, 2, usize::MAX, 2, usize::MAX),
        (2, 1, 2, usize::MAX-1, 2, usize::MAX),
    ] {
        src.layout = SampleLayout {channels, channel_stride, width, width_stride, height, height_stride};
        print!("{channels} {channel_stride} {width} {width_stride} {height} {height_stride}");
        print!(" {}", src.has_aliased_samples());
        for form in [Unaliased, PixelPacked, ImagePacked, RowMajorPacked, ColumnMajorPacked] {
            print!(" {}", src.is_normal(form));
        }
        println!();
    }
}
"""

# The port emits the Pixel interface without a Luma implementation. Supply
# the one-channel, no-alpha semantics in this test package only.
NATIVE = r"""namespace baport

impl BaTrait_traits_Pixel<u8> for Luma<u8> {
    fn channels(p: Self) -> [u8] { p.field0[..] }
    fn CHANNEL_COUNT() -> u8 { 1u8 }
    fn HAS_ALPHA() -> bool { false }
    fn alpha(p: Self) -> u8 { 255u8 }
    fn pixels_from_channels(arg0: [u8]) -> [Luma<u8>] { assert false }
    fn apply(mut arg0: Luma<u8>, arg1: (u8) -> u8) -> () { arg0.field0[0] = arg1(arg0.field0[0]) }
    fn apply2(mut arg0: Luma<u8>, arg1: Luma<u8>, arg2: (u8, u8) -> u8) -> () { arg0.field0[0] = arg2(arg0.field0[0], arg1.field0[0]) }
    fn apply_with_alpha(mut arg0: Luma<u8>, arg1: (u8) -> u8, arg2: (u8) -> u8) -> () { arg0.field0[0] = arg1(arg0.field0[0]) }
    fn apply_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(mut arg0: Luma<u8>, arg1: (u8) -> u8, arg2: (move u8) -> u8) -> () { arg0.field0[0] = arg1(arg0.field0[0]) }
    fn broadcast(move arg0: u8) -> Luma<u8> { Luma<u8> { field0: [arg0] } }
    fn from_slice(arg0: [u8]) -> Luma<u8> { assert arg0.len() == 1
        Luma<u8> { field0: [arg0[0]] } }
    fn map_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(arg0: Luma<u8>, arg1: (u8) -> u8, arg2: (move u8) -> u8) -> Luma<u8> { Luma<u8> { field0: [arg1(arg0.field0[0])] } }
    fn subpixel_DEFAULT_MAX_VALUE() -> u8 { 255u8 }
    fn subpixel_bitxor(move a: u8, move b: u8) -> u8 { a ^ b }
    fn subpixel_into_u64(move a: u8) -> u64 { a.to_u64() }
    fn subpixel_zero() -> u8 { 0u8 }
    fn to_luma_alpha(arg0: Luma<u8>) -> LumaA<u8> { LumaA<u8> { field0: [arg0.field0[0],255u8] } }
}

priv fn lendImage<T>(mut source: Vec<T>) -> SubImage<[T]> from { source } {
    SubImage<[T]> { inner: SubImageInner<[T]> {
        image: source.slice_mut(0, 1), xoffset: 1, yoffset: 0, xstride: 1, ystride: 1
    } }
}

test "subimage reborrows the original image" {
    let rgb = CicpRgb { primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }
    let src: Vec<ImageBuffer<Luma<u8>, Vec<u8>>> = [
        ImageBuffer<Luma<u8>, Vec<u8>> { width: 2, height: 1, _phantom: (), color: rgb, data: [7u8, 9u8] }
    ]
    let crop = lendImage<ImageBuffer<Luma<u8>, Vec<u8>>>(mut src)
    let read = images__sub_image__SubImage_I__inner<ImageBuffer<Luma<u8>, Vec<u8>>>(crop)
    assert read.len() == 1
    assert read[0].width == 2
    let write = images__sub_image__SubImage_I__inner_mut<ImageBuffer<Luma<u8>, Vec<u8>>>(mut crop)
    write[0].data[0] = 52
    assert images__sub_image__SubImage_I__inner<ImageBuffer<Luma<u8>, Vec<u8>>>(crop)[0].data[0] == 52
    assert src[0].data[0] == 52
    assert src[0].data[1] == 9
}

test "pixels lend with layout and color" {
    let rgb = CicpRgb { primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }
    let src = ImageBuffer<Luma<u8>, Vec<u8>> { width: 2, height: 1, _phantom: (), color: rgb, data: [7u8, 9u8] }
    let borrowed = images__buffer__ImageBuffer_P__Container__as_flat_samples_mut<u8, Luma<u8>>(mut src)
    assert borrowed.layout.width == 2
    assert borrowed.layout.channels == 1
    borrowed.samples[0] = 43u8
    assert src.data[0] == 43u8
    let read = images__buffer__ImageBuffer_P__Container__as_flat_samples<u8, Luma<u8>>(src)
    assert read.samples[0] == 43u8
    assert read.layout.height == 1
    let view = images__buffer__ImageBuffer_P__Container__as_pixel_view<u8, Luma<u8>>(src)
    assert view.inner.samples[0] == 43
    let edit = images__buffer__ImageBuffer_P__Container__as_pixel_view_mut<u8, Luma<u8>>(mut src)
    edit.inner.samples[1] = 77
    assert src.data[1] == 77
    if images__buffer__ImageBuffer_P__Container__to_pixel_view<u8, Luma<u8>>(src) is .Some(read_view) {
        assert read_view.inner.samples[1] == 77
    } else { assert false }
    if images__buffer__ImageBuffer_P__Container__to_pixel_view_mut<u8, Luma<u8>>(mut src) is .Some(write_view) {
        write_view.inner.samples[1] = 81
    } else { assert false }
    assert src.data[1] == 81
    let specialized = images__buffer__ImageBuffer_P__Container__as_flat_samples__color__Luma_u8__std__vec__Vec_u8_(src)
    assert specialized.samples[0] == 43u8
    let wrapped = DynamicImage.ImageLuma8 { field0: src }
    if images__dynimage__DynamicImage_as_flat_samples_u8(wrapped) is .Some(value) {
        assert value.samples[0] == 43u8
    } else { assert false }
}

test "lend image samples" {
    let layout = SampleLayout { channels: 1, channel_stride: 1, width: 2, width_stride: 1, height: 1, height_stride: 2 }
    let src = FlatSamples_2<Vec<u8>> { samples: [23u8, 47u8], layout: layout, color_hint: .Some(.L8) }
    let dst = images__flat__FlatSamples_Buffer__as_mut<u8>(mut src)
    dst.samples[0] = 35u8
    assert src.samples[0] == 35u8
    let data = images__flat__FlatSamples_Buffer__as_mut_slice<u8>(mut src)
    data[1] = 93u8
    let copy = images__flat__FlatSamples_Buffer__as_ref<u8>(src)
    assert copy.samples[1] == 93u8
    assert copy.layout.width == 2u32
    assert images__flat__FlatSamples_Buffer__as_slice<u8>(src)[0] == 35u8
    if images__flat__FlatSamples_Buffer__get_mut_sample<u8>(mut src, 0u8, 1u32, 0u32) is .Some(slot) {
        slot[0] = 64u8
    }
    assert src.samples[1] == 64u8
    if images__flat__FlatSamples_Buffer__get_sample<u8>(src, 0, 1, 0) is .Some(value) {
        assert value == 64
    } else { assert false }
    if images__flat__FlatSamples_Buffer__get_sample<u8>(src, 1, 1, 0) is .Some(bad) { assert false }
    if images__flat__FlatSamples_Buffer__get_mut_sample<u8>(mut src, 1u8, 1u32, 0u32) is .Some(bad) {
        bad[0] = 71u8
        assert false
    }
    src.layout.width = 3u32
    if images__flat__FlatSamples_Buffer__get_sample<u8>(src, 0, 2, 0) is .Some(short) { assert false }
    if images__flat__FlatSamples_Buffer__get_mut_sample<u8>(mut src, 0u8, 2u32, 0u32) is .Some(short) {
        short[0] = 72u8
        assert false
    }
}

test "prefix aliases the samples" {
    let layout = SampleLayout { channels: 1, channel_stride: 1, width: 1, width_stride: 1, height: 1, height_stride: 2 }
    let src = FlatSamples_2<Vec<u8>> { samples: [11u8, 13u8], layout: layout, color_hint: .None }
    if images__flat__FlatSamples_Buffer__image_mut_slice<u8>(mut src) is .Some(prefix) {
        assert prefix.len() == 1
        prefix[0] = 19u8
    } else { assert false }
    if images__flat__FlatSamples_Buffer__image_slice<u8>(src) is .Some(view) {
        assert view[0] == 19u8
    } else { assert false }
    assert src.samples[1] == 13u8
    src.layout.width = 3u32
    assert images__flat__FlatSamples_Buffer__image_slice<u8>(src) is .None
    assert images__flat__FlatSamples_Buffer__image_mut_slice<u8>(mut src) is .None
    src.layout.width = 0u32
    if images__flat__FlatSamples_Buffer__image_mut_slice<u8>(mut src) is .Some(zero) {
        assert zero.len() == 0
    } else { assert false }
}

test "nested live view" {
    let layout = SampleLayout { channels: 1, channel_stride: 1, width: 1, width_stride: 1, height: 1, height_stride: 2 }
    let src = FlatSamples_2<Vec<u8>> { samples: [11u8, 13u8], layout: layout, color_hint: .Some(.L8) }
    if images__flat__FlatSamples_Buffer__as_view_with_mut_samples<u8, Luma<u8>>(mut src) is .Ok(result) {
        assert result.inner.samples.len() == 2
        assert result.inner.layout.width == 1
        result.inner.samples[1] = 19u8
    } else { assert false }
    assert src.samples[1] == 19u8
    src.layout.width = 3u32
    if images__flat__FlatSamples_Buffer__as_view_with_mut_samples<u8, Luma<u8>>(mut src) is .Err(short) {
        assert short is .TooLarge
    } else { assert false }
    src.layout.channels = 2u8
    if images__flat__FlatSamples_Buffer__as_view_with_mut_samples<u8, Luma<u8>>(mut src) is .Err(wrong) {
        if wrong is .ChannelCountMismatch { field0: a, field1: b } {
            assert a == 2u8
            assert b == 1u8
        } else { assert false }
    } else { assert false }
}

test "subranges" {
    let layout = SampleLayout { channels: 1, channel_stride: 1, width: 1, width_stride: 1, height: 1, height_stride: 2 }
    let src = FlatSamples_2<Vec<u8>> { samples: [11u8, 13u8], layout: layout, color_hint: .Some(.L8) }
    let outer = View<Vec<u8>, Luma<u8>> { inner: src, phantom: () }
    if images__flat__View_Buffer__P__get_mut_sample<u8, Luma<u8>>(mut outer, 0, 0, 0) is .Some(slot) {
        slot[0] = 15
    } else { assert false }
    assert outer.inner.samples[0] == 15
    let shared = images__flat__View_Buffer__P__image_slice<u8, Luma<u8>>(outer)
    assert shared.len() == 1
    assert shared[0] == 15
    if images__flat__View_Buffer__P__get_sample<u8, Luma<u8>>(outer, 0, 0, 0) is .Some(sample) {
        assert sample == 15
    } else { assert false }
    if images__flat__View_Buffer__P__get_sample<u8, Luma<u8>>(outer, 0, 1, 0) is .Some(bad) {
        assert false
    }
    if images__flat__View_Buffer__P__get_mut_sample<u8, Luma<u8>>(mut outer, 0, 1, 0) is .Some(bad) {
        assert false
    }
    let sub = images__flat__View_Buffer__P__image_mut_slice<u8, Luma<u8>>(mut outer)
    assert sub.len() == 1
    sub[0] = 17
    assert outer.inner.samples[0] == 17
    assert outer.inner.samples[1] == 13
    let data = FlatSamples_2<Vec<u8>> { samples: [21u8, 23u8], layout: layout, color_hint: .None }
    let modified = ViewMut<Vec<u8>, Luma<u8>> { inner: data, phantom: () }
    if images__flat__ViewMut_Buffer__P__get_mut_sample<u8, Luma<u8>>(mut modified, 0, 0, 0) is .Some(slot) {
        slot[0] = 27
    } else { assert false }
    assert modified.inner.samples[0] == 27
    if images__flat__ViewMut_Buffer__P__get_sample<u8, Luma<u8>>(modified, 0, 0, 0) is .Some(sample) {
        assert sample == 27
    } else { assert false }
    if images__flat__ViewMut_Buffer__P__get_sample<u8, Luma<u8>>(modified, 1, 0, 0) is .Some(bad) {
        assert false
    }
    if images__flat__ViewMut_Buffer__P__get_mut_sample<u8, Luma<u8>>(mut modified, 1, 0, 0) is .Some(bad) {
        assert false
    }
    let crop = images__flat__ViewMut_Buffer__P__image_mut_slice<u8, Luma<u8>>(mut modified)
    crop[0] = 29
    let read = images__flat__ViewMut_Buffer__P__image_slice<u8, Luma<u8>>(modified)
    assert read.len() == 1
    assert read[0] == 29
    assert modified.inner.samples[1] == 23
}

test "mutate pixels" {
    let rgb = CicpRgb { primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }
    let src = ImageBuffer<Luma<u8>, Vec<u8>> { width: 2, height: 1, _phantom: (), color: rgb, data: [7u8, 9u8, 11u8] }
    let cropped = images__buffer__ImageBuffer_P__Container__subpixels_mut<u8, Luma<u8>>(mut src)
    assert cropped.len() == 2
    cropped[1] = 43u8
    assert src.data[1] == 43u8
    assert src.data[2] == 11u8
    src.width = 0u32
    assert images__buffer__ImageBuffer_P__Container__subpixels_mut<u8, Luma<u8>>(mut src).len() == 0
}

test "normal form, channels, capacity and ownership" {
    let layout = SampleLayout { channels: 1, channel_stride: 1, width: 2, width_stride: 1, height: 1, height_stride: 2 }
    let src = FlatSamples_2<Vec<u8>> { samples: [29u8, 23u8], layout: layout, color_hint: .None }
    if images__flat__FlatSamples_Buffer__as_view<u8, Luma<u8>>(src) is .Ok(shared) {
        assert shared.inner.samples[0] == 29u8
        assert shared.inner.samples[1] == 23u8
    } else { assert false }
    if images__flat__FlatSamples_Buffer__as_view_mut<u8, Luma<u8>>(mut src) is .Ok(view) {
        view.inner.samples[1] = 33u8
    } else { assert false }
    assert src.samples[1] == 33u8
    let owned = View<Vec<u8>, Luma<u8>> { inner: src.clone(), phantom: () }
    if images__flat__View_Buffer__P__try_upgrade<Vec<u8>, Luma<u8>>(move owned) is .Ok(upgraded) {
        assert upgraded.inner.samples[0] == 29u8
        assert upgraded.inner.samples[1] == 33u8
    } else { assert false }
    let data = src.clone()
    if images__flat__FlatSamples_Buffer__try_into_buffer<Vec<u8>, u8, Luma<u8>>(move data) is .Ok(buffer) {
        assert buffer.data[0] == 29u8
        assert buffer.data[1] == 33u8
    } else { assert false }
    src.layout.width = 3u32
    src.layout.height_stride = 3u64
    if images__flat__FlatSamples_Buffer__as_view<u8, Luma<u8>>(src) is .Err(tiny) {
        assert tiny is .TooLarge
    } else { assert false }
    if images__flat__FlatSamples_Buffer__as_view_mut<u8, Luma<u8>>(mut src) is .Err(short) {
        assert short is .TooLarge
    } else { assert false }
    let small = src.clone()
    if images__flat__FlatSamples_Buffer__try_into_buffer<Vec<u8>, u8, Luma<u8>>(move small) is .Err(pair) {
        let (error, original) = pair
        assert error is .TooLarge
        assert original.samples[1] == 33u8
    } else { assert false }
    src.layout.channels = 2u8
    src.layout.width_stride = 2u64
    src.layout.height_stride = 6u64
    if images__flat__FlatSamples_Buffer__as_view<u8, Luma<u8>>(src) is .Err(channels) {
        if channels is .ChannelCountMismatch { field0: a, field1: b } {
            assert a == 2u8
            assert b == 1u8
        } else { assert false }
    } else { assert false }
    if images__flat__FlatSamples_Buffer__as_view_mut<u8, Luma<u8>>(mut src) is .Err(wrong) {
        if wrong is .ChannelCountMismatch { field0: a, field1: b } {
            assert a == 2u8
            assert b == 1u8
        } else { assert false }
    } else { assert false }
    src.layout.width_stride = 1u64
    if images__flat__FlatSamples_Buffer__as_view_mut<u8, Luma<u8>>(mut src) is .Err(invalid) {
        if invalid is .NormalFormRequired { field0: form } {
            assert form is .PixelPacked
        } else { assert false }
    } else { assert false }
}
"""
FROM_FN_ORACLE = r"""
use image::{GenericImage, ImageBuffer, Luma, Rgb, math::Rect};
fn main() {
    let filled = ImageBuffer::from_pixel(2, 2, Rgb([17u8, 9, 255]));
    let empty_fill = ImageBuffer::from_pixel(0, 3, Luma([1u8]));
    println!("fill {:?} {:?}", filled.as_raw(), empty_fill.as_raw());
    let mut count = 0u32;
    let img: ImageBuffer<Luma<u8>, Vec<u8>> = ImageBuffer::from_fn(2, 2, |x, y| {
        count += 1;
        Luma([(x + y * 10 + count) as u8])
    });
    println!("luma count={} data={:?}", count, img.as_raw());
    let mut empty_count = 0u32;
    let empty: ImageBuffer<Luma<u8>, Vec<u8>> = ImageBuffer::from_fn(0, 3, |_, _| {
        empty_count += 1;
        Luma([0])
    });
    println!("empty count={} data={:?}", empty_count, empty.as_raw());
    let mut rgb_count = 0u32;
    let mut rgb: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_fn(2, 2, |x, y| {
        rgb_count += 1;
        Rgb([(x + rgb_count) as u8, (y * 10 + rgb_count) as u8, (x + y + rgb_count) as u8])
    });
    println!("rgb count={} data={:?}", rgb_count, rgb.as_raw());
    let row = Rect::from_xy_ranges(0..2, 0..1);
    assert!(rgb.copy_within(row, 0, 1));
    assert!(!rgb.copy_within(row, 1, 0));
    println!("rgb shifted={:?}", rgb.as_raw());
    let mut panic_count = 0u32;
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _: ImageBuffer<Luma<u8>, Vec<u8>> = ImageBuffer::from_fn(2, 1, |x, _| {
            panic_count += 1;
            assert!(x != 1, "second pixel");
            Luma([7])
        });
    })).is_err();
    println!("panic count={} panicked={}", panic_count, panicked);
}
"""

FROM_FN_LUMA_WITNESS = r"""
impl BaSliceView_BaTrait_traits_Pixel_pixels_from_channels_mut<u8> for Luma<u8> {
    fn prepare(mut data: [u8], start: u64, end: u64, tag: Option<Self>) -> u64 {
        assert end <= data.len()
        end - start
    }
    fn get(data: [u8], start: u64, end: u64, at: u64) -> Self {
        assert at < end - start
        Luma<u8> { field0: [data[start + at]] }
    }
    fn put(mut data: [u8], start: u64, end: u64, at: u64, move value: Self) -> () {
        assert at < end - start
        data[start + at] = value.field0[0]
    }
}
"""

FROM_FN_RGB_IMPLS = r"""
impl BaTrait_traits_Pixel<u8> for Rgb<u8> {
    fn channels(p: Self) -> [u8] { p.field0[..] }
    fn CHANNEL_COUNT() -> u8 { 3u8 }
    fn HAS_ALPHA() -> bool { false }
    fn alpha(p: Self) -> u8 { 255u8 }
    fn pixels_from_channels(arg0: [u8]) -> [Rgb<u8>] { assert false }
    fn apply(mut arg0: Rgb<u8>, arg1: (u8) -> u8) -> () {
        arg0.field0[0] = arg1(arg0.field0[0])
        arg0.field0[1] = arg1(arg0.field0[1])
        arg0.field0[2] = arg1(arg0.field0[2])
    }
    fn apply2(mut arg0: Rgb<u8>, arg1: Rgb<u8>, arg2: (u8, u8) -> u8) -> () {
        arg0.field0[0] = arg2(arg0.field0[0], arg1.field0[0])
        arg0.field0[1] = arg2(arg0.field0[1], arg1.field0[1])
        arg0.field0[2] = arg2(arg0.field0[2], arg1.field0[2])
    }
    fn apply_with_alpha(mut arg0: Rgb<u8>, arg1: (u8) -> u8, arg2: (u8) -> u8) -> () {
        arg0.field0[0] = arg1(arg0.field0[0])
        arg0.field0[1] = arg1(arg0.field0[1])
        arg0.field0[2] = arg1(arg0.field0[2])
    }
    fn apply_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(mut arg0: Rgb<u8>, arg1: (u8) -> u8, arg2: (move u8) -> u8) -> () {
        arg0.field0[0] = arg1(arg0.field0[0])
        arg0.field0[1] = arg1(arg0.field0[1])
        arg0.field0[2] = arg1(arg0.field0[2])
    }
    fn broadcast(move arg0: u8) -> Rgb<u8> { Rgb<u8> { field0: [arg0, arg0, arg0] } }
    fn from_slice(arg0: [u8]) -> Rgb<u8> { assert arg0.len() == 3
        Rgb<u8> { field0: [arg0[0], arg0[1], arg0[2]] } }
    fn map_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(arg0: Rgb<u8>, arg1: (u8) -> u8, arg2: (move u8) -> u8) -> Rgb<u8> {
        Rgb<u8> { field0: [arg1(arg0.field0[0]), arg1(arg0.field0[1]), arg1(arg0.field0[2])] }
    }
    fn subpixel_DEFAULT_MAX_VALUE() -> u8 { 255u8 }
    fn subpixel_bitxor(move a: u8, move b: u8) -> u8 { a ^ b }
    fn subpixel_into_u64(move a: u8) -> u64 { a.to_u64() }
    fn subpixel_zero() -> u8 { 0u8 }
    fn to_luma_alpha(arg0: Rgb<u8>) -> LumaA<u8> { assert false }
}
impl BaSliceView_BaTrait_traits_Pixel_pixels_from_channels_mut<u8> for Rgb<u8> {
    fn prepare(mut data: [u8], start: u64, end: u64, tag: Option<Self>) -> u64 {
        assert end <= data.len()
        (end - start) / 3u64
    }
    fn get(data: [u8], start: u64, end: u64, at: u64) -> Self {
        assert at < (end - start) / 3u64
        let base: u64 = start + at * 3u64
        Rgb<u8> { field0: [data[base], data[base + 1u64], data[base + 2u64]] }
    }
    fn put(mut data: [u8], start: u64, end: u64, at: u64, move value: Self) -> () {
        assert at < (end - start) / 3u64
        let base: u64 = start + at * 3u64
        data[base] = value.field0[0]
        data[base + 1u64] = value.field0[1]
        data[base + 2u64] = value.field0[2]
    }
}
"""

FROM_FN_POSITIVE = r"""
impl BaCloneFrom_BaSliceView_BaTrait_traits_Pixel_pixels_from_channels_mut<u8> for Luma<u8> {
    fn clone_from(mut data: [u8], start: u64, end: u64, at: u64, value: Self) -> () {
        BaSliceView_BaTrait_traits_Pixel_pixels_from_channels_mut.put(mut data, start, end, at, move value)
    }
}
impl BaCloneFrom_BaSliceView_BaTrait_traits_Pixel_pixels_from_channels_mut<u8> for Rgb<u8> {
    fn clone_from(mut data: [u8], start: u64, end: u64, at: u64, value: Self) -> () {
        BaSliceView_BaTrait_traits_Pixel_pixels_from_channels_mut.put(mut data, start, end, at, move value)
    }
}

test "from pixel preserves RGB channels and zero width" {
    let rgb = images__buffer__ImageBuffer_P__std__vec__Vec__P_as_traits__Pixel___Subpixel___from_pixel<u8, Rgb<u8>>(2u32, 2u32, move Rgb<u8> { field0: [17u8, 9u8, 255u8] })
    assert rgb.data.len() == 12u64
    for i in 0u64..4u64 {
        assert rgb.data[i * 3u64] == 17u8
        assert rgb.data[i * 3u64 + 1u64] == 9u8
        assert rgb.data[i * 3u64 + 2u64] == 255u8
    }
    let empty = images__buffer__ImageBuffer_P__std__vec__Vec__P_as_traits__Pixel___Subpixel___from_pixel<u8, Luma<u8>>(0u32, 3u32, move Luma<u8> { field0: [1u8] })
    assert empty.width == 0u32
    assert empty.height == 3u32
    assert empty.data.len() == 0u64
}

test "from fn luma coordinates and empty" {
    let count: u32 = 0u32
    let img = images__buffer__ImageBuffer_P__std__vec__Vec__P_as_traits__Pixel___Subpixel___from_fn<u8, Luma<u8>>(2u32, 2u32, {{ (x: u32, y: u32) -> Luma<u8> => {{
        count = count + 1u32
        Luma<u8> { field0: [(x + y * 10u32 + count).to_u8()] }
    }}}})
    assert count == 4u32
    assert img.data.len() == 4u64
    assert img.data[0] == 1u8
    assert img.data[1] == 3u8
    assert img.data[2] == 13u8
    assert img.data[3] == 15u8
    let empty_count: u32 = 0u32
    let empty = images__buffer__ImageBuffer_P__std__vec__Vec__P_as_traits__Pixel___Subpixel___from_fn<u8, Luma<u8>>(0u32, 3u32, {{ (x: u32, y: u32) -> Luma<u8> => {{
        empty_count = empty_count + 1u32
        Luma<u8> { field0: [0u8] }
    }}}})
    assert empty_count == 0u32
    assert empty.data.len() == 0u64
}

test "from fn rgb channels" {
    let rgb_count: u32 = 0u32
    let rgb = images__buffer__ImageBuffer_P__std__vec__Vec__P_as_traits__Pixel___Subpixel___from_fn<u8, Rgb<u8>>(2u32, 2u32, {{ (x: u32, y: u32) -> Rgb<u8> => {{
        rgb_count = rgb_count + 1u32
        Rgb<u8> { field0: [(x + rgb_count).to_u8(), (y * 10u32 + rgb_count).to_u8(), (x + y + rgb_count).to_u8()] }
    }}}})
    assert rgb_count == 4u32
    assert rgb.data.len() == 12u64
    assert rgb.data[0] == 1u8
    assert rgb.data[1] == 1u8
    assert rgb.data[2] == 1u8
    assert rgb.data[3] == 3u8
    assert rgb.data[4] == 2u8
    assert rgb.data[5] == 3u8
    assert rgb.data[6] == 3u8
    assert rgb.data[7] == 13u8
    assert rgb.data[8] == 4u8
    assert rgb.data[9] == 5u8
    assert rgb.data[10] == 14u8
    assert rgb.data[11] == 6u8
    let row = Rect { x: 0, y: 0, width: 2, height: 1 }
    assert images__buffer__ImageBuffer_P__Container__copy_within<u8, Rgb<u8>>(mut rgb, row, 0, 1)
    assert !images__buffer__ImageBuffer_P__Container__copy_within<u8, Rgb<u8>>(mut rgb, row, 1, 0)
    assert rgb.data == [1u8, 1u8, 1u8, 3u8, 2u8, 3u8, 1u8, 1u8, 1u8, 3u8, 2u8, 3u8]
}
"""

FROM_FN_PANIC_TEST = r"""
test "from fn callback panic propagates" {
    let count: u32 = 0u32
    let img = images__buffer__ImageBuffer_P__std__vec__Vec__P_as_traits__Pixel___Subpixel___from_fn<u8, Luma<u8>>(2u32, 1u32, {{ (x: u32, y: u32) -> Luma<u8> => {{
        count = count + 1u32
        assert x != 1u32
        Luma<u8> { field0: [7u8] }
    }}}})
}
"""


PIXELS_POSITIVE = r"""
test "specialized pixels preserve snapshot and owner storage" {
    let rgbspace = CicpRgb { primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }
    let luma = ImageBuffer<Luma<u8>, Vec<u8>> { width: 2, height: 2, _phantom: (), color: rgbspace, data: [7u8, 9u8, 11u8, 13u8] }
    let pixels = images__buffer__ImageBuffer_P__Container__pixels__color__Luma_u8__std__vec__Vec_u8_(luma)
    assert pixels.len() == 4u64
    assert pixels[0].field0[0] == 7u8
    assert pixels[1].field0[0] == 9u8
    assert pixels[2].field0[0] == 11u8
    assert pixels[3].field0[0] == 13u8
    assert luma.data == [7u8, 9u8, 11u8, 13u8]
    let empty = ImageBuffer<Luma<u8>, Vec<u8>> { width: 0, height: 2, _phantom: (), color: rgbspace, data: [] }
    assert images__buffer__ImageBuffer_P__Container__pixels__color__Luma_u8__std__vec__Vec_u8_(empty).len() == 0u64

    let rgb = ImageBuffer<Rgb<u8>, Vec<u8>> { width: 2, height: 1, _phantom: (), color: rgbspace, data: [1u8, 2u8, 3u8, 4u8, 5u8, 6u8] }
    let rgb_pixels = images__buffer__ImageBuffer_P__Container__pixels__color__Rgb_u8__std__vec__Vec_u8_(rgb)
    assert rgb_pixels.len() == 2u64
    assert rgb_pixels[0].field0 == [1u8, 2u8, 3u8]
    assert rgb_pixels[1].field0 == [4u8, 5u8, 6u8]
    assert rgb.data == [1u8, 2u8, 3u8, 4u8, 5u8, 6u8]

}
"""


def layout_checks(oracle):
    fields = "channels channel_stride width width_stride height height_stride".split()
    forms = "Unaliased PixelPacked ImagePacked RowMajorPacked ColumnMajorPacked".split()
    lines = ['test "layout matrix from Rust" {']
    for i, row in enumerate(oracle.splitlines()):
        *values, alias, unaliased, pixel, image, major, column = row.split()
        layout = ", ".join(f"{k}: {v}" for k, v in zip(fields, values, strict=True))
        lines.append(f"let layout{i} = SampleLayout {{ {layout} }}")
        lines.append(f"let src{i} = FlatSamples_2<Vec<u8>> {{ samples: [], layout: layout{i}, color_hint: .None }}")
        lines.append(f"assert images__flat__FlatSamples_Buffer__has_aliased_samples<Vec<u8>>(src{i}) == {alias}")
        for form, expected in zip(forms, [unaliased, pixel, image, major, column], strict=True):
            lines.append(f"assert images__flat__SampleLayout_is_normal(layout{i}, .{form}) == {expected}")
            lines.append(f"assert images__flat__FlatSamples_Buffer__is_normal<Vec<u8>>(src{i}, .{form}) == {expected}")
    return "\n".join(lines + ["}"])


@unittest.skipUnless(IMAGE and shutil.which("blood") and shutil.which("cargo"),
                     "requires BA_IMAGE_CHECKOUT, cargo and Blood")
class ImageFieldSliceViews(unittest.TestCase):
    def test_pinned_views(self):
        image = Path(IMAGE).resolve()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(ORACLE)
            (root / "Cargo.toml").write_text(
                '[package]\nname = "view-oracle"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\nimage = { path = ' + json.dumps(str(image)) +
                ', default-features = false }\n'
            )
            oracle = subprocess.check_output(["cargo", "run", "--quiet"], cwd=root, text=True)
            self.assertEqual(len(oracle.splitlines()), 10)
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, image / "Cargo.toml", port], check=True, env=env,
                           stdout=subprocess.DEVNULL)
            check = subprocess.check_output(["blood", "check", "--json", "--all-errors"], cwd=port)
            self.assertTrue(json.loads(check)["ok"])
            direct = port / "views_test.blood"
            direct.write_text(complete((port / "port.blood").read_text(), NATIVE + layout_checks(oracle)))
            result = subprocess.run(["blood", "test", "--engine", "native", "views_test.blood"],
                                    cwd=port, env=env, text=True, capture_output=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=9 passed=9", result.stdout + result.stderr)
            direct.write_text(complete((port / "port.blood").read_text(), NATIVE.replace("view.inner.samples[1] = 33u8", """
                let second = images__flat__FlatSamples_Buffer__as_mut_slice<u8>(mut src)
                view.inner.samples[1] = second[0]
            """)))
            conflict = subprocess.run(["blood", "test", "--engine", "native", direct.name],
                                      cwd=port, env=env, text=True, capture_output=True)
            self.assertNotEqual(conflict.returncode, 0)
            self.assertIn("live_view", conflict.stdout + conflict.stderr)


@unittest.skipUnless(IMAGE and shutil.which("blood") and shutil.which("cargo"),
                     "requires BA_IMAGE_CHECKOUT, cargo and Blood")
class ImageBufferFromFn(unittest.TestCase):
    def test_pinned_from_fn(self):
        image = Path(IMAGE).resolve()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(FROM_FN_ORACLE)
            (root / "Cargo.toml").write_text(
                '[package]\nname = "fromfn-oracle"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\nimage = { path = ' + json.dumps(str(image)) +
                ', default-features = false }\n'
            )
            oracle = subprocess.check_output(["cargo", "run", "--quiet"], cwd=root, text=True)
            lines = [line for line in oracle.splitlines() if line.startswith(("fill ", "luma ", "empty ", "rgb ", "panic "))]
            self.assertEqual(lines, [
                "fill [17, 9, 255, 17, 9, 255, 17, 9, 255, 17, 9, 255] []",
                "luma count=4 data=[1, 3, 13, 15]",
                "empty count=0 data=[]",
                "rgb count=4 data=[1, 1, 1, 3, 2, 3, 3, 13, 4, 5, 14, 6]",
                "rgb shifted=[1, 1, 1, 3, 2, 3, 1, 1, 1, 3, 2, 3]",
                "panic count=2 panicked=true",
            ])
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, image / "Cargo.toml", port], check=True, env=env,
                           stdout=subprocess.DEVNULL)
            check = subprocess.check_output(["blood", "check", "--json", "--all-errors"], cwd=port)
            self.assertTrue(json.loads(check)["ok"])
            positive = port / "fromfn_test.blood"
            positive.write_text(complete((port / "port.blood").read_text(), NATIVE + FROM_FN_LUMA_WITNESS + FROM_FN_RGB_IMPLS + FROM_FN_POSITIVE))
            result = subprocess.run(["blood", "test", "--engine", "native", positive.name],
                                    cwd=port, env=env, text=True, capture_output=True)
            output = result.stdout + result.stderr
            self.assertEqual(result.returncode, 0, output)
            self.assertIn("listed=0 picked=11 executed=11 passed=11 failed=0 skipped=0 refused=0", output)
            base = NATIVE[:NATIVE.index('\ntest "')]
            positive.write_text(complete((port / "port.blood").read_text(), base + FROM_FN_LUMA_WITNESS + FROM_FN_PANIC_TEST))
            panic = subprocess.run(["blood", "test", "--engine", "native", positive.name],
                                   cwd=port, env=env, text=True, capture_output=True)
            panic_output = panic.stdout + panic.stderr
            self.assertIn("listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", panic_output)


@unittest.skipUnless(IMAGE and shutil.which("blood") and shutil.which("cargo"),
                     "requires BA_IMAGE_CHECKOUT, cargo and Blood")
class ImageBufferPixels(unittest.TestCase):
    def test_pinned_specialized_pixels(self):
        image = Path(IMAGE).resolve()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(r'''use image::{GrayImage, RgbImage};
fn main() {
    let luma = GrayImage::from_raw(2, 2, vec![7, 9, 11, 13]).unwrap();
    let pixels = luma.pixels();
    println!("luma len={} first={} last={} raw={:?}", pixels.len(), pixels[0].0[0], pixels[3].0[0], luma.as_raw());
    let empty = GrayImage::new(0, 2);
    println!("empty len={}", empty.pixels().len());
    let rgb = RgbImage::from_raw(2, 1, vec![1, 2, 3, 4, 5, 6]).unwrap();
    let pixels = rgb.pixels();
    println!("rgb len={} first={:?} second={:?} raw={:?}", pixels.len(), pixels[0].0, pixels[1].0, rgb.as_raw());
    let mut narrow = empty.enumerate_pixels();
    println!("narrow {} {}", narrow.next().is_none(), narrow.next().is_none());
    let wide = GrayImage::new(2, 0);
    let mut wide_cursor = wide.enumerate_pixels();
    println!("wide {} {} {}", wide_cursor.next().is_none(), wide_cursor.next().is_none(), wide_cursor.next().is_none());
}
''')
            (root / "Cargo.toml").write_text(
                '[package]\nname = "pixels-oracle"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\nimage = { path = ' + json.dumps(str(image)) +
                ', default-features = false }\n'
            )
            oracle = subprocess.check_output(["cargo", "run", "--quiet"], cwd=root, text=True)
            self.assertEqual(oracle.splitlines(), [
                "luma len=4 first=7 last=13 raw=[7, 9, 11, 13]",
                "empty len=0",
                "rgb len=2 first=[1, 2, 3] second=[4, 5, 6] raw=[1, 2, 3, 4, 5, 6]",
                "narrow true true",
                "wide true true true",
            ])
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, image / "Cargo.toml", port], check=True, env=env,
                           stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item["todo"] for item in report["functions"]}
            self.assertIsNone(functions["images::buffer::ImageBuffer::<P, Container>::pixels"])
            self.assertIsNone(functions["images::buffer::ImageBuffer::<P, Container>::enumerate_pixels"])
            self.assertIsNone(functions["imageops::resize::has_constant_alpha_f32"])
            parallel = "images::buffer_par::<impl images::buffer::ImageBuffer<P, Container>>::"
            self.assertIsNone(functions[parallel + "par_enumerate_pixels"])
            self.assertIsNone(functions[parallel + "par_enumerate_pixels_mut"])
            check = subprocess.check_output(["blood", "check", "--json", "--all-errors"], cwd=port)
            self.assertTrue(json.loads(check)["ok"])
            positive = port / "pixels_test.blood"
            positive.write_text(complete((port / "port.blood").read_text(), NATIVE + PIXELS_POSITIVE))
            result = subprocess.run(["blood", "test", "--engine", "native", positive.name],
                                    cwd=port, env=env, text=True, capture_output=True)
            output = result.stdout + result.stderr
            self.assertEqual(result.returncode, 0, output)
            self.assertIn("executed=9 passed=9", output)


EXPAND_SKILL = ROOT / "skills/blood-anything"
EXPAND_CLI = [sys.executable, EXPAND_SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(r'channel = "([^"]+)"', (EXPAND_SKILL / "rustc/rust-toolchain.toml").read_text())[1]
EXPAND_IMAGE_ENV = os.environ.get("BA_IMAGE_CHECKOUT")
EXPAND_IMAGE = Path(EXPAND_IMAGE_ENV) if EXPAND_IMAGE_ENV else None


def expand_installed():
    return EXPAND_IMAGE is not None and EXPAND_IMAGE.exists() and shutil.which("blood") and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(expand_installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageExpandPalette(unittest.TestCase):
    def test_expand_palette_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(f'''[package]
name = "expand-palette-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
image = {{ path = {json.dumps(str(EXPAND_IMAGE))}, default-features = false }}
''')
            (oracle / "src/main.rs").write_text(r'''use image::{GrayImage, Luma};
fn main() {
    let input = GrayImage::from_raw(3, 2, vec![0, 1, 2, 250, 1, 0]).unwrap();
    let out = input.expand_palette(&[(10, 20, 30), (40, 50, 60)], Some(1));
    assert_eq!(out.width(), 3);
    assert_eq!(out.height(), 2);
    assert_eq!(out.as_raw().capacity(), 24);
    assert_eq!(out.as_raw(), &[
        10,20,30,255, 40,50,60,0, 0,0,0,0,
        0,0,0,0, 40,50,60,0, 10,20,30,255,
    ]);

    let input = GrayImage::from_raw(1, 1, vec![0]).unwrap();
    let out = input.expand_palette(&[], None);
    assert_eq!(out.as_raw(), &[0, 0, 0, 0]);
    assert_eq!(out.as_raw().capacity(), 4);

    let input = GrayImage::from_raw(0, 0, vec![]).unwrap();
    let out = input.expand_palette(&[(1, 2, 3)], Some(0));
    assert!(out.as_raw().is_empty());
    assert_eq!(out.as_raw().capacity(), 0);

    let input = GrayImage::from_raw(2, 1, vec![7, 8]).unwrap();
    let long: Vec<(u8, u8, u8)> = (0..=255u8).map(|i| (i, 255 - i, 9)).collect();
    let out = input.expand_palette(&long, None);
    assert_eq!(out.as_raw(), &[7, 248, 9, 255, 8, 247, 9, 255]);
    assert_eq!(out.as_raw().capacity(), 8);
}
''')
            run = subprocess.run(["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], cwd=oracle, capture_output=True, text=True, timeout=600)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)

            port = root / "port"
            translated = subprocess.run([*EXPAND_CLI, EXPAND_IMAGE / "Cargo.toml", port], capture_output=True, text=True, timeout=600)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["images::buffer::ImageBuffer::<color::Luma<u8>, std::vec::Vec<u8>>::expand_palette"]["todo"])

            (port / "expand_palette_test.blood").write_text(r'''namespace baport
fn rgb() -> CicpRgb {
    CicpRgb { primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }
}
fn gray(width: u32, height: u32, move data: Vec<u8>) -> ImageBuffer<Luma<u8>, Vec<u8>> {
    ImageBuffer<Luma<u8>, Vec<u8>> { width: width, height: height, _phantom: (), color: rgb(), data: move data }
}
test "image expand palette" {
    let input = gray(3u32, 2u32, [0u8, 1u8, 2u8, 250u8, 1u8, 0u8])
    let out = images__buffer__ImageBuffer_color__Luma_u8___std__vec__Vec_u8___expand_palette(input, [(10u8, 20u8, 30u8), (40u8, 50u8, 60u8)], .Some(1u8))
    assert out.width == 3u32
    assert out.height == 2u32
    assert out.data.cap() == 24u64
    assert out.data == [
        10u8,20u8,30u8,255u8, 40u8,50u8,60u8,0u8, 0u8,0u8,0u8,0u8,
        0u8,0u8,0u8,0u8, 40u8,50u8,60u8,0u8, 10u8,20u8,30u8,255u8,
    ]

    let empty_palette = images__buffer__ImageBuffer_color__Luma_u8___std__vec__Vec_u8___expand_palette(gray(1u32, 1u32, [0u8]), [], .None)
    assert empty_palette.data == [0u8, 0u8, 0u8, 0u8]
    assert empty_palette.data.cap() == 4u64

    let empty_image = images__buffer__ImageBuffer_color__Luma_u8___std__vec__Vec_u8___expand_palette(gray(0u32, 0u32, []), [(1u8, 2u8, 3u8)], .Some(0u8))
    assert empty_image.data.cap() == 0u64
    assert empty_image.data.len() == 0u64
}
''')
            test_path = port / "expand_palette_test.blood"
            long_palette = ", ".join(f"({i}u8, {255 - i}u8, 9u8)" for i in range(256))
            blood_text = test_path.read_text()
            long_case = (
                "    assert empty_image.data.len() == 0u64\n\n"
                "    let long_input = gray(2u32, 1u32, [7u8, 8u8])\n"
                "    let long_out = images__buffer__ImageBuffer_color__Luma_u8___std__vec__Vec_u8___expand_palette(long_input, ["
                + long_palette
                + "], .None)\n"
                "    assert long_out.data == [7u8, 248u8, 9u8, 255u8, 8u8, 247u8, 9u8, 255u8]\n"
                "    assert long_out.data.cap() == 8u64\n"
                "}\n"
            )
            blood_text = blood_text.replace("    assert empty_image.data.len() == 0u64\n}\n", long_case)
            test_path.write_text(blood_text)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."], cwd=port, env=env, capture_output=True, text=True, timeout=600)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(["blood", "test", "expand_palette_test.blood", "--engine", "native", "--db", root / "native.db"], cwd=port, env=env, capture_output=True, text=True, timeout=600)
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-3000:])
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)


FLAT_IMAGE_REVISION = json.loads((ROOT / "benchmarks/sources.json").read_text())["image-rs/image"]


def flat_samples_installed():
    return IMAGE is not None and Path(IMAGE).exists() and shutil.which("blood") and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


MONO_SOURCE = r'''
mod seal {
    pub trait Seal {}
    impl Seal for u8 {}
    impl Seal for u16 {}
}
pub trait Closed: seal::Seal + Copy {}
impl Closed for u8 {}
impl Closed for u16 {}
pub trait Pix: Copy {
    type Sub;
    fn channels(&self) -> &[Self::Sub];
}
#[derive(Copy, Clone)]
pub struct Guarded(pub [u8; 1]);
impl Pix for Guarded {
    type Sub = u8;
    fn channels(&self) -> &[u8] {
        assert!(self.0[0] != 99, "guard");
        &self.0
    }
}
#[derive(Copy, Clone)]
pub struct Flex(pub [u8; 2]);
impl Pix for Flex {
    type Sub = u8;
    fn channels(&self) -> &[u8] {
        let len = if self.0[0] == 0 { 0 } else { 1 };
        &self.0[..len]
    }
}
#[derive(Copy, Clone)]
pub struct Wide(pub [u16; 2]);
impl Pix for Wide {
    type Sub = u16;
    fn channels(&self) -> &[u16] {
        &self.0[..1]
    }
}
pub struct Flat<B> { pub samples: B, pub width: u32 }
pub fn mono<'a, S: Closed, P: Pix<Sub = S>>(pixel: &'a P, width: u32) -> Flat<&'a [S]> {
    Flat { samples: pixel.channels(), width }
}
pub fn caller(pixel: &Guarded) -> u8 {
    mono::<u8, Guarded>(pixel, 7).samples[0]
}
pub fn caller_two(pixel: &Guarded) -> u8 {
    caller(pixel)
}
pub fn flexer(pixel: &Flex) -> usize {
    mono::<u8, Flex>(pixel, 3).samples.len()
}
pub fn wide_caller(pixel: &Wide) -> u16 {
    mono::<u16, Wide>(pixel, 4).samples[0]
}
pub fn negative_open<'a, S: Copy, P: Pix<Sub = S>>(pixel: &'a P, width: u32) -> Flat<&'a [S]> {
    Flat { samples: pixel.channels(), width }
}
#[derive(Copy, Clone)]
pub struct NonScalar(pub u8);
mod mixed_seal {
    pub trait MixedSeal {}
    impl MixedSeal for u8 {}
    impl MixedSeal for super::NonScalar {}
}
pub trait MixedClosed: mixed_seal::MixedSeal + Copy {}
impl MixedClosed for u8 {}
impl MixedClosed for NonScalar {}
pub fn negative_mixed<'a, S: MixedClosed, P: Pix<Sub = S>>(pixel: &'a P, width: u32) -> Flat<&'a [S]> {
    Flat { samples: pixel.channels(), width }
}
mod char_seal {
    pub trait CharSeal {}
    impl CharSeal for u8 {}
    impl CharSeal for char {}
}
pub trait CharClosed: char_seal::CharSeal + Copy {}
impl CharClosed for u8 {}
impl CharClosed for char {}
pub fn negative_char<'a, S: CharClosed, P: Pix<Sub = S>>(pixel: &'a P, width: u32) -> Flat<&'a [S]> {
    Flat { samples: pixel.channels(), width }
}
'''

MONO_ORACLE = r'''
fn main() {
    let guarded = app::Guarded([5]);
    assert_eq!(app::mono::<u8, app::Guarded>(&guarded, 9).samples, &[5]);
    assert_eq!(app::mono::<u8, app::Guarded>(&guarded, 9).width, 9);
    assert_eq!(app::caller(&guarded), 5);
    assert_eq!(app::caller_two(&guarded), 5);
    assert_eq!(app::flexer(&app::Flex([0, 8])), 0);
    assert_eq!(app::flexer(&app::Flex([6, 8])), 1);
    assert_eq!(app::mono::<u16, app::Wide>(&app::Wide([300, 400]), 4).samples, &[300]);
    assert_eq!(app::wide_caller(&app::Wide([301, 400])), 301);
    assert!(std::panic::catch_unwind(|| {
        app::mono::<u8, app::Guarded>(&app::Guarded([99]), 1);
    }).is_err());
}
'''


@unittest.skipUnless(shutil.which("blood") and shutil.which("cargo"), "requires cargo and Blood")
class MonocolorSnapshot(unittest.TestCase):
    def test_sealed_scalar_channel_snapshot_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            package = root / "app"
            (package / "src").mkdir(parents=True)
            (package / "Cargo.toml").write_text('[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n')
            (package / "src/lib.rs").write_text(MONO_SOURCE)
            (package / "src/main.rs").write_text(MONO_ORACLE)
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=package, capture_output=True, text=True, timeout=600)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            translated = subprocess.run([*CLI, package / "Cargo.toml", port], capture_output=True, text=True, timeout=600)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in ["mono", "caller", "caller_two", "flexer", "wide_caller"]:
                self.assertIsNone(functions[name]["todo"], (name, functions[name]["todo"]))
            self.assertEqual(functions["negative_open"]["todo"], "generic slice snapshot field")
            self.assertEqual(functions["negative_mixed"]["todo"], "generic slice snapshot field")
            self.assertEqual(functions["negative_char"]["todo"], "generic slice snapshot field")
            blood = (port / "port.blood").read_text()
            self.assertIn("pub fn mono<S: Copy + BaTrait_std_marker_Copy + std.Storable, P: Copy + BaTrait_Pix<S> + std.Storable>(pixel: P, width: u32) -> Flat<Vec<S>>", blood)
            self.assertIn("impl BaTrait_Pix<u8> for Flex", blood)

            (port / "monocolor_test.blood").write_text('''namespace baport
test "monocolor channel snapshots" {
    let direct = mono<u8, Guarded>(Guarded { field0: [5u8] }, 9u32)
    assert direct.samples == [5u8]
    assert direct.width == 9u32
    let instance = mono__u8_Guarded(Guarded { field0: [6u8] }, 7u32)
    assert instance.samples == [6u8]
    assert caller(Guarded { field0: [7u8] }) == 7u8
    assert caller_two(Guarded { field0: [8u8] }) == 8u8
    assert flexer(Flex { field0: [0u8, 8u8] }) == 0u64
    assert flexer(Flex { field0: [6u8, 8u8] }) == 1u64
    let wide_direct = mono<u16, Wide>(Wide { field0: [300u16, 400u16] }, 4u32)
    assert wide_direct.samples == [300u16]
    assert wide_caller(Wide { field0: [301u16, 400u16] }) == 301u16
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."], cwd=port, env=env, capture_output=True, text=True, timeout=600)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(["blood", "test", "monocolor_test.blood", "--engine", "native", "--db", root / "native.db"], cwd=port, env=env, capture_output=True, text=True, timeout=600)
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)

            (port / "monocolor_panic_test.blood").write_text('''namespace baport
test "monocolor channels panic propagates" {
    let _ = mono<u8, Guarded>(Guarded { field0: [99u8] }, 1u32)
}
''')
            panic = subprocess.run(["blood", "test", "monocolor_panic_test.blood", "--engine", "native", "--db", root / "panic.db"], cwd=port, env=env, capture_output=True, text=True, timeout=600)
            panic_output = panic.stdout + panic.stderr
            self.assertNotEqual(panic.returncode, 0, panic_output)
            self.assertIn("blood trap: assertion_failed", panic_output)
            self.assertIn("listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", panic_output)



@unittest.skipUnless(flat_samples_installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageFlatSamplesMonocolor(unittest.TestCase):
    def test_flat_samples_with_monocolor_matches_rust(self):
        revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=Path(IMAGE), text=True).strip()
        self.assertEqual(revision, FLAT_IMAGE_REVISION)
        source = (Path(IMAGE) / "src/images/flat.rs").read_text()
        self.assertIn("samples: pixel.channels()", source)
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(f'''[package]
name = "monocolor-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
image = {{ path = {json.dumps(str(Path(IMAGE).resolve()))}, default-features = false }}
''')
            (oracle / "src/main.rs").write_text(r'''use image::{FlatSamples, Luma};
fn main() {
    let pixel = Luma([7u8]);
    let out: FlatSamples<&[u8]> = FlatSamples::with_monocolor(&pixel, 3, 2);
    assert_eq!(out.samples, &[7]);
    assert_eq!(out.layout.channels, 1);
    assert_eq!(out.layout.channel_stride, 1);
    assert_eq!(out.layout.width, 3);
    assert_eq!(out.layout.width_stride, 0);
    assert_eq!(out.layout.height, 2);
    assert_eq!(out.layout.height_stride, 0);
    assert_eq!(out.color_hint, None);

    let empty: FlatSamples<&[u8]> = FlatSamples::with_monocolor(&pixel, 0, u32::MAX);
    assert_eq!(empty.samples, &[7]);
    assert_eq!(empty.layout.width, 0);
    assert_eq!(empty.layout.height, u32::MAX);
}
''')
            run = subprocess.run(["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], cwd=oracle, capture_output=True, text=True, timeout=600)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)

            port = root / "port"
            translated = subprocess.run([*CLI, Path(IMAGE) / "Cargo.toml", port], capture_output=True, text=True, timeout=600)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["images::flat::FlatSamples::<&'buf [Subpixel]>::with_monocolor"]["todo"])
            base = NATIVE[:NATIVE.index('\ntest "')]
            (port / "monocolor_image_test.blood").write_text(complete((port / "port.blood").read_text(), base + r'''
test "flat samples with monocolor" {
    let direct_generic = images__flat__FlatSamples___buf__Subpixel___with_monocolor<u8, Luma<u8>>(Luma<u8> { field0: [7u8] }, 3u32, 2u32)
    assert direct_generic.samples == [7u8]
    assert direct_generic.layout.channels == 1u8
    assert direct_generic.layout.channel_stride == 1u64
    assert direct_generic.layout.width == 3u32
    assert direct_generic.layout.width_stride == 0u64
    assert direct_generic.layout.height == 2u32
    assert direct_generic.layout.height_stride == 0u64
    assert match direct_generic.color_hint { .Some(color) => false, .None => true }

    let empty = images__flat__FlatSamples___buf__Subpixel___with_monocolor<u8, Luma<u8>>(Luma<u8> { field0: [7u8] }, 0u32, 4294967295u32)
    assert empty.samples == [7u8]
    assert empty.layout.width == 0u32
    assert empty.layout.height == 4294967295u32
}
'''))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."], cwd=port, env=env, capture_output=True, text=True, timeout=600)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(["blood", "test", "monocolor_image_test.blood", "--engine", "native", "--db", root / "native.db"], cwd=port, env=env, capture_output=True, text=True, timeout=600)
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)


def array_witness(n, clone_from):
    clone = f"    fn clone_from(mut arg0: [u8; {n}], arg1: [u8; {n}]) -> () {{ arg0 = arg1 }}\n" if clone_from else ""
    return f'''impl BaTrait_std_marker_Copy for [u8; {n}] {{
    fn copy_value(value: [u8; {n}]) -> [u8; {n}] {{ value }}
}}
impl BaTrait_std_clone_Clone for [u8; {n}] {{
{clone}    fn clone_op(value: [u8; {n}]) -> [u8; {n}] {{ value }}
}}
impl BaTrait_std_convert_AsRefSlice<[u8]> for [u8; {n}] {{
    fn as_ref_T(value: [u8; {n}]) -> [u8] {{ value }}
}}
'''

STR_ASREF_WITNESS = '''
impl BaTrait_std_convert_AsRef for str {
    fn as_ref_std__ffi__OsStr(arg0: Self) -> Ext_std__ffi__OsStr {
        Ext_std__ffi__OsStr { encoded: { let bytes: [u8] = arg0; bytes.to_vec() } }
    }
    fn as_ref_std__path__Path(arg0: Self) -> Ext_std__path__Path {
        Ext_std__path__Path { encoded: { let bytes: [u8] = arg0; bytes.to_vec() } }
    }
    fn as_ref_str(arg0: Self) -> str { (arg0).clone() }
}
'''


@unittest.skipUnless(flat_samples_installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageFlatSamplesToVec(unittest.TestCase):
    def test_flat_samples_to_vec_matches_rust(self):
        revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=Path(IMAGE), text=True).strip()
        self.assertEqual(revision, FLAT_IMAGE_REVISION)
        source = (Path(IMAGE) / "src/images/flat.rs").read_text()
        self.assertIn("samples: self.samples.as_ref().to_vec()", source)
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(f'''[package]
name = "flat-samples-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
image = {{ path = {json.dumps(str(Path(IMAGE).resolve()))}, default-features = false }}
''')
            (oracle / "src/main.rs").write_text(r'''use image::{ColorType, FlatSamples};
use image::flat::SampleLayout;
fn main() {
    let input = FlatSamples {
        samples: [1u8, 2, 3],
        layout: SampleLayout {
            channels: 1,
            channel_stride: 1,
            width: 3,
            width_stride: 1,
            height: 1,
            height_stride: 3,
        },
        color_hint: Some(ColorType::Rgb8),
    };
    let out = input.to_vec::<u8>();
    assert_eq!(out.samples, vec![1, 2, 3]);
    assert_eq!(out.layout.width, 3);
    assert_eq!(out.layout.height_stride, 3);
    assert_eq!(out.color_hint, Some(ColorType::Rgb8));

    let empty = FlatSamples {
        samples: [0u8; 0],
        layout: SampleLayout {
            channels: 1,
            channel_stride: 1,
            width: 0,
            width_stride: 1,
            height: 0,
            height_stride: 0,
        },
        color_hint: None,
    };
    let out = empty.to_vec::<u8>();
    assert!(out.samples.is_empty());
    assert_eq!(out.layout.width, 0);
    assert_eq!(out.color_hint, None);
}
''')
            run = subprocess.run(["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], cwd=oracle, capture_output=True, text=True, timeout=600)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)

            port = root / "port"
            translated = subprocess.run([*CLI, Path(IMAGE) / "Cargo.toml", port], capture_output=True, text=True, timeout=600)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["images::flat::FlatSamples::<Buffer>::to_vec"]["todo"])
            for name in ("from_extension", "from_path", "from_mime_type"):
                matches = [item for item in report["functions"]
                           if item["name"] == f"io__format__ImageFormat_{name}"]
                self.assertEqual(len(matches), 1, name)
                self.assertIsNone(matches[0]["todo"], matches[0])
            blood = (port / "port.blood").read_text()
            self.assertIn("fn as_ref_T(arg0: Self) -> T from { arg0 }", blood)
            self.assertIn(
                "pub fn io__format__ImageFormat_from_extension<S: BaTrait_std_convert_AsRef>(move ext: S) -> Option<ImageFormat> {",
                blood,
            )
            self.assertIn(
                "pub fn io__format__ImageFormat_from_path<P: BaTrait_std_convert_AsRef>(move path: P) -> ImageFormat fails { BaError0 } {",
                blood,
            )
            self.assertIn(
                "pub fn io__format__ImageFormat_from_mime_type<M: BaTrait_std_convert_AsRef>(move mime_type: M) -> Option<ImageFormat> {",
                blood,
            )
            self.assertIn(
                "pub trait BaTrait_std_convert_AsRef {\n"
                "    fn as_ref_std__ffi__OsStr(arg0: Self) -> Ext_std__ffi__OsStr\n"
                "    fn as_ref_std__path__Path(arg0: Self) -> Ext_std__path__Path\n"
                "    fn as_ref_str(arg0: Self) -> str\n"
                "}",
                blood,
            )
            self.assertNotIn("pub trait BaTrait_std_convert_AsRef<T>", blood)
            clone_from = "    fn clone_from(mut arg0: Self, arg1: Self) -> ()\n" in blood
            witnesses = array_witness(3, clone_from) + array_witness(0, clone_from) + STR_ASREF_WITNESS
            (port / "flat_samples_test.blood").write_text(f'''namespace baport
{witnesses}
fn input(samples: [u8; 3]) -> FlatSamples_2<[u8; 3]> {{
    FlatSamples_2<[u8; 3]> {{
        samples: samples,
        layout: SampleLayout {{ channels: 1u8, channel_stride: 1u64, width: 3u32, width_stride: 1u64, height: 1u32, height_stride: 3u64 }},
        color_hint: .Some(ColorType.Rgb8),
    }}
}}
fn empty_input(samples: [u8; 0]) -> FlatSamples_2<[u8; 0]> {{
    FlatSamples_2<[u8; 0]> {{
        samples: samples,
        layout: SampleLayout {{ channels: 1u8, channel_stride: 1u64, width: 0u32, width_stride: 1u64, height: 0u32, height_stride: 0u64 }},
        color_hint: .None,
    }}
}}
test "flat samples to vec" {{
    let direct_generic = images__flat__FlatSamples_Buffer__to_vec<[u8; 3], u8>(input([1u8, 2u8, 3u8]))
    assert direct_generic.samples == [1u8, 2u8, 3u8]
    assert direct_generic.layout.width == 3u32
    assert direct_generic.layout.height_stride == 3u64
    assert match direct_generic.color_hint {{ .Some(color) => match color {{ .Rgb8 => true, _ => false }}, .None => false }}
    let empty = images__flat__FlatSamples_Buffer__to_vec<[u8; 0], u8>(empty_input([]))
    assert empty.samples.len() == 0u64
    assert empty.layout.width == 0u32
    assert match empty.color_hint {{ .Some(color) => false, .None => true }}
    let format = io__format__ImageFormat_from_mime_type<str>("image/png")
    assert match format {{ .Some(value) => match value {{ .Png => true, _ => false }}, .None => false }}
    let extension = io__format__ImageFormat_from_extension<str>("PnG")
    assert match extension {{ .Some(value) => match value {{ .Png => true, _ => false }}, .None => false }}
    let path_format = io__format__ImageFormat_from_path<str>("/images/PHOTO.JpG")?
    assert match path_format {{ .Jpeg => true, _ => false }}
    assert !(try io__format__ImageFormat_from_path<str>("/images/.png")).is_ok()
}}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."], cwd=port, env=env, capture_output=True, text=True, timeout=600)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(["blood", "test", "flat_samples_test.blood", "--engine", "native", "--db", root / "native.db"], cwd=port, env=env, capture_output=True, text=True, timeout=600)
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)
