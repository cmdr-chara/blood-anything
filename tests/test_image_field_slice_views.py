"""Set BA_IMAGE_CHECKOUT to the pinned image source tree to run this test."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]
IMAGE = os.environ.get("BA_IMAGE_CHECKOUT")

ORACLE = r"""
use image::{ColorType, FlatSamples, GrayImage, Luma};
use image::flat::{Error, SampleLayout};

fn main() {
    let mut src = GrayImage::from_raw(2, 1, vec![7, 9]).unwrap();
    let view = src.as_flat_samples_mut();
    assert_eq!(view.layout.width, 2);
    assert_eq!(view.layout.channels, 1);
    view.samples[0] = 43;
    assert_eq!(src.as_flat_samples().samples[0], 43);
    assert_eq!(src.as_flat_samples().layout.height, 1);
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
    assert!(src.get_mut_sample::<u8>(1, 1, 0).is_none());
    src.layout.width = 3;
    assert!(src.get_mut_sample::<u8>(0, 2, 0).is_none());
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
    outer.image_mut_slice()[0] = 17;
    assert_eq!(src.samples, [17, 13]);
    src.samples = vec![21, 23];
    let mut modified = src.as_view_mut::<Luma<u8>>().unwrap();
    modified.image_mut_slice()[0] = 29;
    assert_eq!(modified.image_slice(), &[29]);
    assert_eq!(src.samples[1], 23);
}
"""

# The port emits the Pixel interface without a Luma implementation. Supply
# the one-channel, no-alpha semantics in this test package only.
NATIVE = r"""namespace baport

impl BaTrait_traits_Pixel<u8> for Luma<u8> {
    fn CHANNEL_COUNT() -> u8 { 1u8 }
    fn HAS_ALPHA() -> bool { false }
    fn apply(mut arg0: Luma<u8>, arg1: (u8) -> u8) -> () { arg0.field0[0] = arg1(arg0.field0[0]) }
    fn apply2(mut arg0: Luma<u8>, arg1: Luma<u8>, arg2: (u8, u8) -> u8) -> () { arg0.field0[0] = arg2(arg0.field0[0], arg1.field0[0]) }
    fn apply_with_alpha(mut arg0: Luma<u8>, arg1: (u8) -> u8, arg2: (u8) -> u8) -> () { arg0.field0[0] = arg1(arg0.field0[0]) }
    fn apply_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(mut arg0: Luma<u8>, arg1: (u8) -> u8, arg2: (move u8) -> u8) -> () { arg0.field0[0] = arg1(arg0.field0[0]) }
    fn broadcast(move arg0: u8) -> Luma<u8> { Luma<u8> { field0: [arg0] } }
    fn from_slice(arg0: [u8]) -> Luma<u8> { assert arg0.len() == 1
        Luma<u8> { field0: [arg0[0]] } }
    fn map_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(arg0: Luma<u8>, arg1: (u8) -> u8, arg2: (move u8) -> u8) -> Luma<u8> { Luma<u8> { field0: [arg1(arg0.field0[0])] } }
    fn subpixel_DEFAULT_MAX_VALUE() -> u8 { 255u8 }
    fn subpixel_zero() -> u8 { 0u8 }
    fn to_luma_alpha(arg0: Luma<u8>) -> LumaA<u8> { LumaA<u8> { field0: [arg0.field0[0],255u8] } }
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
    if images__flat__FlatSamples_Buffer__get_mut_sample<u8>(mut src, 1u8, 1u32, 0u32) is .Some(bad) {
        bad[0] = 71u8
        assert false
    }
    src.layout.width = 3u32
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
    let sub = images__flat__View_Buffer__P__image_mut_slice<u8, Luma<u8>>(mut outer)
    assert sub.len() == 1
    sub[0] = 17
    assert outer.inner.samples[0] == 17
    assert outer.inner.samples[1] == 13
    let data = FlatSamples_2<Vec<u8>> { samples: [21u8, 23u8], layout: layout, color_hint: .None }
    let modified = ViewMut<Vec<u8>, Luma<u8>> { inner: data, phantom: () }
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
"""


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
            subprocess.run(["cargo", "run", "--quiet"], cwd=root, check=True)
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, image / "Cargo.toml", port], check=True, env=env,
                           stdout=subprocess.DEVNULL)
            check = subprocess.check_output(["blood", "check", "--json", "--all-errors"], cwd=port)
            self.assertTrue(json.loads(check)["ok"])
            (port / "views_test.blood").write_text(NATIVE)
            result = subprocess.run(["blood", "test", "--engine", "native", "views_test.blood"],
                                    cwd=port, env=env, text=True, capture_output=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=6 passed=6", result.stdout + result.stderr)
