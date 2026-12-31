"""Exercise projected mutable slices with the pinned pixel implementations."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from witness_stubs import complete

from test_image_field_slice_views import FROM_FN_LUMA_WITNESS, FROM_FN_RGB_IMPLS, NATIVE
from test_image_resize_dimensions import CLI, IMAGE, ROOT, TOOLCHAIN, installed
from test_image_row_counts import GRAY_PIXEL
from test_pixel_alpha_callbacks import ALPHA_TEST


CALLERS = r"""
trait SkipFirst {
    fn pixels_from_channels(channels: &[u8]) -> &[Self] where Self: Sized;
}
impl SkipFirst for Rgb<u8> {
    fn pixels_from_channels(channels: &[u8]) -> &[Self] {
        <Self as Pixel>::pixels_from_channels(&channels[3..])
    }
}
impl ImageBuffer<Rgb<u8>, Vec<u8>> {
    fn shortened(&self) -> &[Rgb<u8>] {
        let channels = self.subpixels();
        <Rgb<u8> as SkipFirst>::pixels_from_channels(channels)
    }
}
/// A custom conversion can change the base index.
pub fn shortened_mask(src: &RgbImage, mask: &GrayImage) -> Option<Vec<u8>> {
    let data = src.shortened().iter().zip(mask.subpixels())
        .map(|(&Rgb([r, g, b]), &a)| [r, g, b, a]).collect::<Vec<_>>();
    Some(data.into_flattened())
}
/// Switching the lender requires evaluating the branch.
pub fn indirect_mask(src: &RgbImage, first: &GrayImage, second: &GrayImage) -> Option<Vec<u8>> {
    let data = src.pixels().iter().zip((if src.width() == 1 { first } else { second }).subpixels())
        .map(|(&Rgb([r, g, b]), &a)| [r, g, b, a]).collect::<Vec<_>>();
    Some(data.into_flattened())
}
/// A callback with a visible effect is not a lane projection.
pub fn observed_mask(src: &RgbImage, mask: &GrayImage, counter: &mut u32) -> Option<Vec<u8>> {
    let data = src.pixels().iter().zip(mask.subpixels()).map(|(&Rgb([r, g, b]), &a)| {
        *counter += 1;
        [r, g, b, a]
    }).collect::<Vec<_>>();
    Some(data.into_flattened())
}
/// A capture cannot be replaced with the corresponding mask element.
pub fn fixed_mask(src: &RgbImage, mask: &GrayImage, fixed: u8) -> Option<Vec<u8>> {
    let data = src.pixels().iter().zip(mask.subpixels())
        .map(|(&Rgb([r, g, b]), _)| [r, g, b, fixed]).collect::<Vec<_>>();
    Some(data.into_flattened())
}
/// Permute and repeat lanes up to the shorter input.
pub fn swapped_mask(src: &RgbImage, mask: &GrayImage) -> Option<Vec<u8>> {
    let data = src.pixels().iter().zip(mask.subpixels())
        .map(|(&Rgb([r, g, b]), &a)| [b, a, g, r, a]).collect::<Vec<_>>();
    Some(data.into_flattened())
}

impl<S: Primitive, C: std::ops::DerefMut<Target = [S]>> ImageBuffer<Rgb<S>, C>
where Rgb<S>: PixelWithColorType<Subpixel = S> {
    fn altered_prefix(&mut self) -> &mut [S] {
        let data = self.subpixels_mut();
        data.reverse();
        data
    }
    /// A second operation inside the projection cannot be skipped.
    pub fn altered_bgr(mut self) -> C {
        S::swizzle_rgb_bgr(self.altered_prefix());
        self.into_raw()
    }
    /// A conditional choice of slice is not a direct Vec prefix.
    pub fn conditional_bgr(mut self) -> C {
        S::swizzle_rgb_bgr(if self.height() == 1 { &mut [] } else { self.subpixels_mut() });
        self.into_raw()
    }
    /// A successful constructor does not justify eliding a second mutation.
    pub fn altered_constructor(w: u32, h: u32, data: C) -> Option<Self> {
        let mut image = Self::from_raw(w, h, data)?;
        S::swizzle_rgb_bgr(image.altered_prefix());
        Some(image)
    }
    /// Keep the argument evaluation before the call to the constructor.
    pub fn indirect_constructor(w: u32, h: u32, mut data: C) -> Option<Self> {
        let mut image = Self::from_raw(w, h, { data.reverse(); data })?;
        S::swizzle_rgb_bgr(image.subpixels_mut());
        Some(image)
    }
}

/// A nested write cannot be replaced with a copied channel.
pub fn side_effect(dst: &mut GrayAlphaImage, src: &GrayImage) -> u32 {
    let mut count = 0;
    let pixels = dst.pixels_mut().iter_mut();
    let values = src.subpixels();
    for (p, value) in pixels.zip(values.iter()) {
        p.apply_with_alpha(|x| x, |_| { count += 1; *value });
    }
    count
}
/// A different capture cannot be replaced with the zipped input.
pub fn other_channel(dst: &mut GrayAlphaImage, src: &GrayImage) {
    let fixed = &src.subpixels()[0];
    let pixels = dst.pixels_mut().iter_mut();
    let values = src.subpixels();
    for (p, _value) in pixels.zip(values.iter()) {
        p.apply_with_alpha(|x| x, |_| *fixed);
    }
}
/// Evaluate each argument exactly once, including a move out of a block.
pub fn ordered_mask<P: Pixel>(
    src: &ImageBuffer<P, Vec<P::Subpixel>>, data: Vec<P::Subpixel>, trace: &mut u32
) -> Option<ImageBuffer<Luma<P::Subpixel>, Vec<P::Subpixel>>> {
    ImageBuffer::from_vec(
        { *trace = *trace * 10 + 1; src.width() },
        { *trace = *trace * 10 + 2; src.height() },
        { *trace = *trace * 10 + 3; data },
    )
}
fn conditional<P: Pixel>(data: Vec<P::Subpixel>) -> Option<ImageBuffer<P, Vec<P::Subpixel>>> {
    if data.len() < 3 { return None; }
    ImageBuffer::from_vec(1, 1, data)
}
/// An early return in an inlined constructor would bypass the caller's write.
pub fn escaping_mask<P: Pixel>(
    data: Vec<P::Subpixel>, trace: &mut u32
) -> Option<ImageBuffer<Luma<P::Subpixel>, Vec<P::Subpixel>>> {
    let out = conditional::<Luma<P::Subpixel>>(data);
    *trace += 1;
    out
}
/// Request the concrete grayscale projection.
pub fn gray_count(img: &mut GrayImage) -> usize { img.pixels_mut().len() }
/// Request the concrete three-channel projection.
pub fn rgb_count(img: &mut RgbImage) -> usize { img.pixels_mut().len() }
/// Project one grayscale pixel.
pub fn gray_at(img: &mut GrayImage, x: u32, y: u32) { img.get_pixel_mut(x, y); }
/// Project one RGB pixel.
pub fn rgb_at(img: &mut RgbImage, x: u32, y: u32) { img.get_pixel_mut(x, y); }
/// A shared capture of the loan cannot be duplicated in the callback.
pub fn captured_pixel(img: &mut GrayImage, value: Luma<u8>) {
    let dst = img.get_pixel_mut(0, 0);
    let next = value.map2(dst, |a, b| if a < b { dst.0[0] } else { a });
    *dst = next;
}
/// Two writes need separate stores at the original assignment sites.
pub fn twice_pixel(img: &mut GrayImage, value: Luma<u8>) {
    let dst = img.get_pixel_mut(0, 0);
    let next = value.map2(dst, |a, b| if a < b { b } else { a });
    *dst = next;
    *dst = value;
}
/// Project through indexing.
pub fn indexed(img: &mut GrayImage, rgb: &mut RgbImage) {
    img.enumerate_rows_mut();
    rgb.enumerate_rows_mut();
    img.rows_mut();
    rgb.rows_mut();
    img.enumerate_pixels_mut();
    rgb.enumerate_pixels_mut();
    img.par_enumerate_pixels_mut();
    rgb.par_enumerate_pixels_mut();
    img.get_pixel_mut_checked(0, 0);
    rgb.get_pixel_mut_checked(0, 0);
    std::ops::IndexMut::index_mut(img, (0, 0));
    std::ops::IndexMut::index_mut(rgb, (0, 0));
}
/// Instantiate both trait implementations.
pub fn both(img: &mut GrayImage, rgb: &mut RgbImage) {
    GenericImage::put_pixel(img, 0, 0, Luma([17]));
    GenericImage::put_pixel(rgb, 0, 0, Rgb([17, 18, 19]));
    // Both coordinates were checked by the safe writes above.
    unsafe {
        GenericImage::unsafe_put_pixel(img, 0, 0, Luma([31]));
        GenericImage::unsafe_put_pixel(rgb, 0, 0, Rgb([31, 32, 33]));
    }
}
/// Instantiate the snapshot holders independently of mutable views.
pub fn shared(img: &GrayImage, rgb: &RgbImage) {
    img.enumerate_rows();
    rgb.enumerate_rows();
    img.par_enumerate_pixels();
    rgb.par_enumerate_pixels();
}
/// Request a concrete shared reborrow.
pub fn shared_flat(read: &flat::View<Vec<u8>, Luma<u8>>) {
    read.to_pixel_view();
}
/// Request the same operation on a writable view.
pub fn shared_edit(edit: &flat::ViewMut<Vec<u8>, Luma<u8>>) {
    edit.to_pixel_view();
}
/// Request concrete sample lookups.
pub fn flat_index(src: &mut FlatSamples<Vec<u8>>) {
    std::ops::Index::index(src, (0, 0, 0));
    std::ops::IndexMut::index_mut(src, (0, 0, 0));
}
/// Request a concrete write to a view with nested sample storage.
pub fn flat_write(src: &mut flat::ViewMut<Vec<u8>, Rgb<u8>>) {
    src.put_pixel(0, 0, Rgb([7, 8, 9]));
}
/// Request the concrete snapshot and its validator.
pub fn mono(pixel: &Rgb<u8>) {
    let _ = flat::View::with_monocolor(pixel, 2, 3);
}
/// Request a concrete validator with a metadata change.
pub fn adjusted_mono(pixel: &Rgb<u8>) {
    let _ = flat::View::adjusted(pixel, 2, 3);
}
/// Request a concrete read from a shared view.
pub fn read_pixel(src: &flat::View<Vec<u8>, Rgb<u8>>) -> Rgb<u8> { src.get_pixel(0, 0) }
/// Request a concrete strided iterator.
pub fn windows(src: &flat::View<Vec<u8>, Rgb<u8>>) { src.iter_rows(); }
/// Request a concrete read from a writable view.
pub fn read_edit(src: &flat::ViewMut<Vec<u8>, Rgb<u8>>) -> Rgb<u8> { src.get_pixel(0, 0) }
/// Request the concrete projected zip.
pub fn expand(src: &GrayImage) -> RgbImage { src.convert() }
/// Force a concrete mapper and a concrete projected destination.
pub fn threshold(src: &GrayImage) -> GrayImage {
    imageops::index_colors(src, &imageops::BiLevel)
}
/// A captured color has no relation to the current input.
pub fn fixed_index<P: Pixel<Subpixel = u8>, M: imageops::ColorMap<Color = P>>(
    src: &ImageBuffer<P, Vec<u8>>, dst: &mut GrayImage, map: &M, fixed: &P,
) {
    for (_input, out) in src.pixels().iter().zip(dst.pixels_mut().iter_mut()) {
        *out = Luma([map.index_of(fixed) as u8]);
    }
}
/// An extra write before mapping cannot be skipped.
pub fn double_index<P: Pixel<Subpixel = u8>, M: imageops::ColorMap<Color = P>>(
    src: &ImageBuffer<P, Vec<u8>>, dst: &mut GrayImage, map: &M,
) {
    for (input, out) in src.pixels().iter().zip(dst.pixels_mut().iter_mut()) {
        *out = Luma([77]);
        *out = Luma([map.index_of(input) as u8]);
    }
}
/// Exercise both orders of unequal lengths.
pub fn paint<P: Pixel, T: Pixel + color::FromColor<P>>(
    src: &ImageBuffer<P, Vec<P::Subpixel>>,
    mut dst: ImageBuffer<T, Vec<T::Subpixel>>,
) -> ImageBuffer<T, Vec<T::Subpixel>> {
    for (out, input) in dst.pixels_mut().iter_mut().zip(src.pixels().iter()) {
        out.from_color(input);
    }
    dst
}
/// An early exit must not become an unconditional write.
pub fn partial<P: Pixel, T: Pixel + color::FromColor<P>>(
    src: &ImageBuffer<P, Vec<P::Subpixel>>,
    mut dst: ImageBuffer<T, Vec<T::Subpixel>>,
) -> ImageBuffer<T, Vec<T::Subpixel>> {
    for (out, input) in dst.pixels_mut().iter_mut().zip(src.pixels().iter()) {
        if input.channels()[0] == P::Subpixel::DEFAULT_MAX_VALUE { break; }
        out.from_color(input);
    }
    dst
}
/// A custom conversion must not be erased as an ordinary Vec loan.
pub struct External(pub Vec<u8>);
impl AsRef<[u8]> for External {
    fn as_ref(&self) -> &[u8] {
        eprintln!("external access");
        &self.0[1..]
    }
}
/// Reads start at a nonzero offset and have an observable effect.
pub fn read_external(src: &flat::View<External, Rgb<u8>>) -> Rgb<u8> { src.get_pixel(0, 0) }
/// Evaluate the limit before the first iteration, including when it is zero.
pub fn limited(count: usize) -> ([u8; 3], usize) {
    let mut trace = 0;
    let mut data = [7u8; 3];
    data.iter_mut().enumerate().take({ trace += 1; count }).for_each(|(i, value)| {
        trace = trace * 10 + i;
        *value += trace as u8;
    });
    (data, trace)
}
"""

VALIDATORS = r"""
impl<B, P: Pixel> View<B, P> where B: AsRef<[P::Subpixel]> {
    /// The callback has an observable effect whenever it advances.
    pub fn observed_rows(&self) -> Option<impl Iterator<Item = &[P::Subpixel]> + '_> {
        let data = self.samples().as_ref();
        let stride = 1usize;
        let width = 2usize;
        Some((0..2usize).map(move |row| {
            eprintln!("advancing {row}");
            let start = row * stride;
            &data[start..start + width]
        }))
    }
    /// Width depends on the current item.
    pub fn growing_rows(&self) -> Option<impl Iterator<Item = &[P::Subpixel]> + '_> {
        let data = self.samples().as_ref();
        let stride = 1usize;
        Some((0..2usize).map(move |row| {
            let start = row * stride;
            &data[start..start + row]
        }))
    }
}
impl<B> FlatSamples<B> {
    fn adjust<P: Pixel>(mut self) -> Result<View<B, P>, Error>
    where B: AsRef<[P::Subpixel]> {
        if self.samples.as_ref().len() < 2 || self.layout.width == 13 {
            return Err(Error::TooLarge);
        }
        self.layout.height += 1;
        Ok(View { inner: self, phantom: PhantomData })
    }
}

impl<'buf, P: Pixel> View<&'buf [P::Subpixel], P> {
    /// A validator can update the owned metadata before returning.
    pub fn adjusted(pixel: &'buf P, width: u32, height: u32) -> Self
    where P::Subpixel: crate::Primitive {
        FlatSamples::with_monocolor(pixel, width, height).adjust().unwrap()
    }

    /// A caller-provided slice has no owned snapshot.
    pub fn indirect(src: FlatSamples<&'buf [P::Subpixel]>) -> Self {
        src.adjust().unwrap()
    }
}
"""

NUMERIC_WITNESSES = r"""
impl BaTrait_num_traits_One for u8 {}
impl BaTrait_num_traits_Bounded for u8 {
    fn max_value() -> Self { 255u8 }
    fn min_value() -> Self { 0u8 }
}
impl BaTrait_num_traits_Zero for u8 {
    fn zero() -> Self { 0u8 }
    fn is_zero(value: Self) -> bool { value == 0u8 }
}
impl BaTrait_num_traits_ToPrimitive for u8 {
    fn to_f32(value: Self) -> Option<f32> { .Some(value.to_f32()) }
}
impl BaTrait_num_traits_NumCast for u8 {
    fn baNumCastFromI32(value: i32) -> Option<Self> {
        if value >= 0 && value < 256 { .Some(value.to_u8()) } else { .None }
    }
    fn baNumCastFromF64(value: f64) -> Option<Self> {
        if value > -1.0 && value < 256.0 { .Some(value.to_u8()) } else { .None }
    }
}
"""

FLAT_ORACLE = r"""
/// Call both crate-private constructors with the original sample buffers.
pub fn add_mask<S: Primitive>(w: u32, h: u32, mw: u32, mh: u32, data: Vec<S>, mask: Vec<S>,
                              bits: impl Fn(S) -> u32) {
    let mask = ImageBuffer::<Luma<S>, _>::from_raw(mw, mh, mask).unwrap();
    macro_rules! add {
        ($pixel:ident) => {{
            let img = ImageBuffer::<$pixel<S>, _>::from_raw(w, h, data.clone()).unwrap();
            let before = |v: &[S]| v.iter().copied().map(&bits).collect::<Vec<_>>();
            let outcome = match img.add_alpha_channel(&mask) {
                Ok(buf) => {
                    assert_eq!(buf.dimensions(), (w, h));
                    assert_eq!(buf.color_space(), GrayImage::new(1, 1).color_space());
                    assert_eq!(buf.as_raw().capacity(), buf.as_raw().len());
                    format!("{:?}", before(buf.as_raw()))
                }
                Err(ImageError::Parameter(err)) => format!("{:?}", err.kind()),
                Err(err) => panic!("{err}"),
            };
            println!("ADD {} {} {w} {h} {mw} {mh}|{:?}|{:?}|{outcome}", stringify!($pixel),
                     std::any::type_name::<S>(), before(img.as_raw()), before(mask.as_raw()));
        }};
    }
    add!(Luma);
    add!(Rgb);
}

/// Collect all rows including overlaps and rejected layouts.
pub fn read_windows() {
    for (w, h, cs, xs, ys) in [(2, 2, 1, 3, 6), (2, 2, 1, 3, 8), (2, 3, 1, 3, 1),
                              (2, 4, 1, 3, 0), (0, 3, 1, 3, 0), (2, 0, 1, 3, 6),
                              (2, 2, 2, 3, 5), (2, 2, 1, 7, 3)] {
        let layout = flat::SampleLayout {
            channels: 3, width: w, height: h, channel_stride: cs, width_stride: xs, height_stride: ys,
        };
        let samples = (1u8..=16).collect::<Vec<_>>();
        let input = FlatSamples { layout, color_hint: None, samples: samples.clone() };
        let view = input.into_view::<Rgb<u8>>().unwrap();
        let rows = view.iter_rows().map(|mut iter| {
            let values = iter.by_ref().collect::<Vec<_>>();
            assert_eq!(iter.next(), None);
            values
        });
        print!("{w} {h} {cs} {xs} {ys}|{samples:?}|");
        match rows {
            Some(values) => println!("{values:?}"),
            None => println!("null"),
        }
    }
}

/// Index padded, planar, transposed and overlapping samples.
pub fn read_flat() {
    for (cs, xs, ys, x, y) in [(1, 3, 6, 0, 0), (1, 3, 8, 1, 1), (1, 7, 3, 1, 0),
                              (1, 7, 3, 0, 1), (1, 3, 6, 2, 0), (1, 3, 6, 0, 2),
                              (4, 1, 2, 1, 1), (0, 1, 2, 1, 0), (2, 0, 0, 1, 1)] {
        let layout = flat::SampleLayout {
            channels: 3, width: 2, height: 2, channel_stride: cs, width_stride: xs, height_stride: ys,
        };
        let samples = (1u8..=16).collect::<Vec<_>>();
        let input = FlatSamples { layout, color_hint: None, samples: samples.clone() };
        let view = input.clone().into_view::<Rgb<u8>>().unwrap();
        let read = std::panic::catch_unwind(|| view.get_pixel(x, y).0).ok();
        if cs == 1 {
            let writable = input.into_view_mut::<Rgb<u8>>().unwrap();
            assert_eq!(read, std::panic::catch_unwind(|| writable.get_pixel(x, y).0).ok());
        }
        println!("{cs} {xs} {ys} {x} {y}|{samples:?}|{:?}", read.unwrap_or([0; 3]));
    }
}

/// Exercise padded rows, transposed pixels and bounds checks.
pub fn write_flat() {
    for (xs, ys, x, y) in [(3, 6, 0, 0), (3, 8, 1, 1), (7, 3, 1, 0),
                          (7, 3, 0, 1), (3, 6, 2, 0), (3, 6, 0, 2)] {
        let layout = flat::SampleLayout {
            channels: 3, width: 2, height: 2, channel_stride: 1, width_stride: xs, height_stride: ys,
        };
        let samples = (1u8..=16).collect::<Vec<_>>();
        let input = FlatSamples { layout, color_hint: None, samples: samples.clone() };
        let mut view = input.into_view_mut::<Rgb<u8>>().unwrap();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            view.put_pixel(x, y, Rgb([17, 37, 71]));
        }));
        println!("{xs} {ys} {x} {y} {}|{samples:?}|{:?}", result.is_ok(), view.into_inner().samples);
    }
}

/// Use the crate-private constructors to retain the entire backing vector.
pub fn check_flat(width: u32, height: u32, samples: Vec<u8>) {
    let layout = flat::SampleLayout::row_major_packed(1, width, height);
    let input = FlatSamples { layout, color_hint: Some(ColorType::L8), samples: samples.clone() };
    let read = input.clone().into_view::<Luma<u8>>().unwrap();
    let edit = input.into_view_mut::<Luma<u8>>().unwrap();
    for view in [read.to_pixel_view(), edit.to_pixel_view()] {
        let result = view.unwrap().into_inner();
        assert_eq!(result.samples, samples);
        assert_eq!(result.layout, layout);
        assert_eq!(result.color_hint, None);
    }
}
"""

PARALLEL_OVERRIDE = r"""
mod custom {
    use super::{Deref, DerefMut, EnumeratePixelsMutPar, ImageBuffer, IterMut, Pixel};
    use super::EnumeratePixelsPar;
    use rayon::slice::Iter;
    trait PartialShared<P> {
        fn par_iter(&self) -> Iter<'_, P>;
    }
    impl<P: Sync> PartialShared<P> for [P] {
        fn par_iter(&self) -> Iter<'_, P> {
            rayon::iter::IntoParallelRefIterator::par_iter(&self[1..])
        }
    }
    trait PartialCursor<P> {
        fn par_iter_mut(&mut self) -> IterMut<'_, P>;
    }
    impl<P: Send> PartialCursor<P> for [P] {
        fn par_iter_mut(&mut self) -> IterMut<'_, P> {
            self.reverse();
            rayon::iter::IntoParallelRefMutIterator::par_iter_mut(self)
        }
    }
    impl<P, C> ImageBuffer<P, C>
    where P: Pixel + Send + Sync, P::Subpixel: Send + Sync,
          C: Deref<Target=[P::Subpixel]> + DerefMut,
    {
        /// A local method with the same name and result can have effects.
        pub fn custom_cursor(&mut self) -> EnumeratePixelsMutPar<'_, P> {
            let width = self.width();
            EnumeratePixelsMutPar { pixels: self.pixels_mut().par_iter_mut(), width }
        }
        /// This identically typed parallel cursor skips a pixel.
        pub fn shorter(&self) -> EnumeratePixelsPar<'_, P> {
            EnumeratePixelsPar { pixels: self.pixels().par_iter(), width: self.width() }
        }
    }
}
"""


ORACLE = r"""
use image::{ImageBuffer, Luma, Rgb};
use rayon::iter::{IndexedParallelIterator, ParallelIterator};

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    for (w, h, mw, mh) in [(0, 2, 0, 2), (2, 0, 2, 0), (1, 1, 1, 1),
                            (3, 2, 3, 2), (3, 2, 2, 2), (3, 2, 3, 1)] {
        macro_rules! input {
            (u8, $samples:expr) => { (1..=26).collect() };
            ($ty:ty, $samples:expr) => { $samples.iter().copied().cycle().skip(2).take(26).collect() };
        }
        macro_rules! check {
            ($pixel:ident, $ty:ident, $samples:expr, $bits:expr) => {{
                let samples: Vec<$ty> = $samples;
                let data: Vec<$ty> = input!($ty, samples);
                if stringify!($pixel) == "LumaA" {
                    image::add_mask(w, h, mw, mh, data.clone(), samples.clone(), |x| ($bits)(x) as u32);
                }
                let mask = ImageBuffer::<Luma<$ty>, _>::from_raw(mw, mh, samples.clone()).unwrap();
                let mut dst = ImageBuffer::<image::$pixel<$ty>, _>::from_raw(w, h, data.clone()).unwrap();
                let result = match dst.set_alpha_channel(&mask) {
                    Ok(()) => "Ok".to_owned(),
                    Err(image::ImageError::Parameter(err)) => format!("{:?}", err.kind()),
                    Err(err) => panic!("{err}"),
                };
                let bits = |v: &[$ty]| v.iter().copied().map($bits).collect::<Vec<_>>();
                assert_eq!(bits(mask.as_raw()), bits(&samples));
                println!("{} {} {w} {h} {mw} {mh} {result}|{:?}|{:?}|{:?}",
                         stringify!($pixel), stringify!($ty), bits(&data), bits(&samples), bits(dst.as_raw()));
            }};
        }
        let bytes = vec![255, 9, 71, 0, 4, 1, 32];
        let src: Vec<u8> = input!(u8, bytes);
        let rgb = image::RgbImage::from_raw(w, h, src.clone()).unwrap();
        let mask = image::GrayImage::from_raw(mw, mh, bytes.clone()).unwrap();
        println!("SWAP {w} {h} {mw} {mh}|{src:?}|{bytes:?}|{:?}", image::swapped_mask(&rgb, &mask).unwrap());
        if (w, h) == (3, 2) && (mw, mh) == (3, 1) {
            let small = image::RgbImage::from_raw(mw, mh, src.clone()).unwrap();
            let big = image::GrayImage::from_raw(w, h, bytes.clone()).unwrap();
            println!("SWAP {mw} {mh} {w} {h}|{src:?}|{bytes:?}|{:?}", image::swapped_mask(&small, &big).unwrap());
        }
        let words = vec![0xffff, 0x8000, 0x7fff, 0, 1, 0x12fe, 0xff00];
        // Both signs of zero, NaNs with payloads, a subnormal, infinity and a trailing sentinel.
        let floats = vec![0x80000000, 0, 0x7fc12345, 0xffc54321, 1, 0x7f800000, 0x3f000000]
            .into_iter().map(f32::from_bits).collect::<Vec<_>>();
        macro_rules! bgr {
            ($ty:ident, $samples:ident, $bits:expr) => {{
                let data: Vec<$ty> = input!($ty, $samples);
                let bits = |v: &[$ty]| v.iter().copied().map($bits).collect::<Vec<_>>();
                let rgb = ImageBuffer::<image::Rgb<$ty>, _>::from_raw(w, h, data.clone()).unwrap();
                let rgba = ImageBuffer::<image::Rgba<$ty>, _>::from_raw(w, h, data.clone()).unwrap();
                println!("BGR {} {w} {h}|{:?}|{:?}|{:?}", stringify!($ty),
                         bits(&data), bits(&rgb.into_raw_bgr()), bits(&rgba.into_raw_bgra()));
                let mut shapes = vec![(w, h, data.len())];
                if (w, h) == (3, 2) {
                    shapes.extend([(w, h, 17), (w, h, 18), (w, h, 23), (w, h, 24),
                                   (u32::MAX, u32::MAX, data.len())]);
                }
                for (width, height, len) in shapes {
                    let src = data[..len].to_vec();
                    let rgb = ImageBuffer::<image::Rgb<$ty>, _>::from_raw_bgr(width, height, src.clone());
                    let rgba = ImageBuffer::<image::Rgba<$ty>, _>::from_raw_bgra(width, height, src.clone());
                    let result = |dims, color, values: Vec<_>| {
                        assert_eq!(dims, (width, height));
                        assert_eq!(color, image::GrayImage::new(1, 1).color_space());
                        format!("{values:?}")
                    };
                    println!("NEW {} {width} {height}|{:?}|{}|{}", stringify!($ty), bits(&src),
                        rgb.map(|v| result(v.dimensions(), v.color_space(), bits(v.as_raw()))).unwrap_or_default(),
                        rgba.map(|v| result(v.dimensions(), v.color_space(), bits(v.as_raw()))).unwrap_or_default());
                }
            }};
        }
        if (w, h) == (mw, mh) {
            bgr!(u8, bytes, |x| x);
            bgr!(u16, words, |x| x);
            bgr!(f32, floats, f32::to_bits);
        }
        check!(Luma, u8, bytes.clone(), |x| x);
        check!(LumaA, u8, bytes.clone(), |x| x);
        check!(Rgba, u8, bytes, |x| x);
        check!(LumaA, u16, words.clone(), |x| x);
        check!(Rgba, u16, words, |x| x);
        check!(LumaA, f32, floats.clone(), f32::to_bits);
        check!(Rgba, f32, floats, f32::to_bits);
    }
    for (w, h) in [(0, 3), (2, 0), (1, 1), (3, 2), (2, 3)] {
        let data = vec![0, 4, 72, 255, 201, 18, 90, 7, 9, 13, 58, 0, 83, 111];
        let mut gray = image::GrayImage::from_raw(w, h, data.clone()).unwrap();
        gray.set_transfer_function(image::metadata::CicpTransferCharacteristics::Linear);
        let alpha = image::GrayAlphaImage::from_raw(w, h, data.clone()).unwrap();
        for (name, result) in [("Luma", gray.to_alpha_mask()), ("LumaA", alpha.to_alpha_mask())] {
            assert_eq!(result.dimensions(), (w, h));
            assert_eq!(result.color_space(), image::GrayImage::new(w, h).color_space());
            println!("{name} {w} {h}|{data:?}|{:?}", result.into_raw());
        }
        let mut trace = 0;
        let ordered = image::ordered_mask(&gray, vec![33, 22], &mut trace);
        println!("{w} {h} {trace}|{data:?}|{}", ordered.is_some());
    }
    image::read_windows();
    for (w, h, other) in [(0, 2, 2), (2, 0, 0), (1, 1, 3), (3, 2, 2), (2, 3, 6)] {
        let data = vec![0, 255, 127, 128, 170, 3, 99, 71];
        let mut src = image::GrayImage::from_raw(w, h, data).unwrap();
        src.set_transfer_function(image::metadata::CicpTransferCharacteristics::Linear);
        let expanded = image::expand(&src);
        assert_eq!(src.color_space(), expanded.color_space());
        assert_eq!(src.dimensions(), expanded.dimensions());
        let dst = image::RgbImage::from_raw(other, 1, vec![42; 19]).unwrap();
        let painted = image::paint(&src, dst);
        let indexed = image::threshold(&src);
        assert_eq!(indexed.dimensions(), src.dimensions());
        assert_eq!(indexed.color_space().primaries, image::metadata::CicpColorPrimaries::Unspecified);
        assert_eq!(indexed.color_space().transfer, image::metadata::CicpTransferCharacteristics::Unspecified);
        println!("{w} {h} {other}|{:?}|{:?}|{:?}|{:?}",
                 src.as_raw(), expanded.as_raw(), painted.as_raw(), indexed.as_raw());
    }
    for count in [0, 1, 3, usize::MAX] {
        let (data, trace) = image::limited(count);
        println!("{count}|{data:?}|{trace}");
    }
    image::read_flat();
    for (w, h) in [(0, 3), (4, 0), (1, 1), (13, 2), (9, 23), (u32::MAX, 1)] {
        let pixel = Rgb([w as u8, 37, h as u8]);
        for change in [false, true] {
            let view = std::panic::catch_unwind(|| if change {
                image::flat::View::adjusted(&pixel, w, h)
            } else {
                image::flat::View::with_monocolor(&pixel, w, h)
            });
            print!("{w} {h} {change}|{:?}|", pixel.0);
            if let Ok(view) = view {
                let flat = view.into_inner();
                let l = flat.layout;
                assert!(flat.color_hint.is_none());
                println!("{} {} {} {} {} {}|{:?}", l.channels, l.width, l.height,
                         l.channel_stride, l.width_stride, l.height_stride, flat.samples);
            } else {
                println!("trap|");
            }
        }
    }
    image::write_flat();
    for (cs, xs, ys, c, x, y) in [
        (1, 2, 8, 1, 2, 1), (6, 1, 3, 1, 1, 0), (0, 0, 0, 1, 2, 1),
        (1, 2, 8, 2, 0, 0), (1, 2, 8, 0, 3, 0), (1, 2, 8, 0, 0, 2),
        (1, 2, 16, 0, 0, 1), (1, usize::MAX, 1, 0, 2, 0), (1, usize::MAX, 1, 1, 1, 0),
    ] {
        let layout = image::flat::SampleLayout {
            channels: 2, width: 3, height: 2, channel_stride: cs, width_stride: xs, height_stride: ys,
        };
        let mut flat = image::FlatSamples { samples: (1u8..=16).collect::<Vec<_>>(), layout, color_hint: None };
        let before = flat.samples.clone();
        let read = std::panic::catch_unwind(|| flat[(c, x, y)]);
        let write = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| flat[(c, x, y)] = 42));
        assert_eq!(read.is_ok(), write.is_ok());
        println!("{cs} {xs} {ys} {c} {x} {y}|{before:?}|{}|{:?}", read.unwrap_or_default(), flat.samples);
    }
    for (width, height) in [(0, 0), (0, 3), (4, 0), (1, 1), (3, 2), (4, 3)] {
        macro_rules! check {
            ($pixel:ident, $channels:expr, $count:ident, $at:ident) => {{
                let data: Vec<u8> = (1..=width * height * $channels + 4).map(|i| i as u8).collect();
                let mut image = ImageBuffer::<$pixel<u8>, _>::from_raw(width, height, data.clone()).unwrap();
                let count = image::$count(&mut image);
                let original: Vec<_> = image.enumerate_rows().flat_map(|(y, row)| {
                    row.flat_map(move |(x, py, pixel)| {
                        assert_eq!(py, y);
                        assert!(x < width);
                        pixel.0
                    })
                }).collect();
                let parallel = image.par_enumerate_pixels();
                assert_eq!(parallel.len(), count);
                assert_eq!(parallel.opt_len(), Some(count));
                let indexed: Vec<_> = parallel.map(|(x, y, p)| (x, y, p.0)).collect();
                for (i, (x, y, p)) in indexed.into_iter().enumerate() {
                    assert_eq!((x, y), (i as u32 % width, i as u32 / width));
                    assert_eq!(p, original[i * $channels..(i + 1) * $channels]);
                }
                let pixels = image.pixels_mut();
                assert_eq!(pixels.len(), count);
                for (index, item) in pixels.iter_mut().enumerate() {
                    item.0[index % $channels] += index as u8 + 1;
                }
                let cursor = image.enumerate_pixels_mut();
                assert_eq!(cursor.len(), count);
                for (x, y, pixel) in cursor {
                    pixel.0[$channels - 1] += (x + 3 * y + 5) as u8;
                }
                let parallel = image.par_enumerate_pixels_mut();
                assert_eq!(parallel.len(), count);
                parallel.for_each(|(x, y, pixel)| {
                    pixel.0[0] += (2 * x + y + 1) as u8;
                });
                let mut rows = image.rows_mut();
                let nrows = rows.len();
                for i in 0..nrows {
                    let row = if i % 2 == 0 { rows.next() } else { rows.next_back() }.unwrap();
                    row[width as usize - 1].0[0] += i as u8 + 1;
                }
                assert!(rows.next().is_none());
                for (y, mut row) in image.enumerate_rows_mut() {
                    let (x, py, pixel) = row.next().unwrap();
                    assert_eq!((x, py), (0, y));
                    pixel.0[$channels - 1] += y as u8 + 7;
                }
                if count != 0 {
                    image::$at(&mut image, 0, 0);
                    image.get_pixel_mut(width - 1, height - 1).0[$channels - 1] += 17;
                    image.get_pixel_mut(0, 0).0[0] += 2;
                    image[(width - 1, 0)].0[0] += 11;
                    image.get_pixel_mut_checked(0, height - 1).unwrap().0[0] += 9;
                }
                for (x, y) in [(width, 0), (0, height)] {
                    assert!(image.get_pixel_mut_checked(x, y).is_none());
                    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        image::$at(&mut image, x, y);
                    })).is_err());
                    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        image[(x, y)] = $pixel([0; $channels]);
                    })).is_err());
                }
                let before = image.as_raw().clone();
                if count != 0 {
                    image.put_pixel(0, 0, $pixel([73; $channels]));
                }
                let inherent = image.as_raw().clone();
                if count != 0 {
                    image::GenericImage::put_pixel(
                        &mut image, width - 1, height - 1, $pixel([82; $channels])
                    );
                }
                let via_trait = image.as_raw().clone();
                if count != 0 {
                    unsafe {
                        image::GenericImage::unsafe_put_pixel(
                            &mut image, width / 2, height - 1, $pixel([91; $channels])
                        );
                    }
                }
                println!("{} {width} {height} {count} {} {nrows}|{data:?}|{before:?}|{inherent:?}|{via_trait:?}|{:?}|{original:?}",
                         stringify!($pixel), stringify!($count), image.into_raw());
            }};
        }
        check!(Luma, 1, gray_count, gray_at);
        check!(Rgb, 3, rgb_count, rgb_at);
        image::check_flat(width, height, (1..=width * height + 4).map(|i| i as u8).collect());
    }
}
"""

NEGATIVE = r"""
use std::ops::DerefMut;
pub struct Grid<B> { storage: B }
impl<B: std::ops::Index<usize>> Grid<B> {
    pub fn alternate(&self, other: bool) -> &B::Output {
        if other { return &self.storage[1]; }
        &self.storage[0]
    }
    pub fn external<'a>(&'a self, other: &'a B) -> &'a B::Output {
        &other[0]
    }
}
pub trait Channel: Copy {}
impl Channel for u8 {}
pub trait Project: Copy {
    type Sample: Channel;
    fn project(samples: &mut [Self::Sample]) -> &mut [Self];
    fn item(samples: &mut [Self::Sample]) -> &mut Self;
}
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct Pair([u8; 2]);
impl Project for Pair {
    type Sample = u8;
    fn item(samples: &mut [u8]) -> &mut Self {
        assert_eq!(samples.len(), 2);
        unsafe { &mut *(samples.as_mut_ptr() as *mut Pair) }
    }
    fn project(samples: &mut [u8]) -> &mut [Self] {
        samples[0] += 1;
        let n = samples.len() / 2;
        unsafe { std::slice::from_raw_parts_mut(samples.as_mut_ptr() as *mut Pair, n) }
    }
}
pub struct Store<P, C> { pub width: usize, pub data: C, pub marker: std::marker::PhantomData<P> }
pub struct Scan<'a, P> { pub values: std::slice::IterMut<'a, P>, pub column: usize }
pub struct Groups<'a, P> { pub values: std::slice::ChunksExactMut<'a, P> }
pub struct Table<'a, P> { pub groups: Groups<'a, P>, pub at: usize }
pub struct Twins<B> { pub first: B, pub second: B }
fn reject(width: &mut usize) -> ! { *width += 1; panic!() }
impl<P: Project, C: AsMut<[P::Sample]>> Store<P, C> {
    pub fn guarded(&mut self, value: P) {
        if self.width == 0 { reject(&mut self.width); }
        *P::item(&mut self.data.as_mut()[0..2]) = value;
    }
}
impl<P: Project, C: AsRef<[P::Sample]>> Store<P, C> {
    pub fn duplicate(&self) -> Option<Twins<&[P::Sample]>> {
        Some(Twins { first: self.data.as_ref(), second: self.data.as_ref() })
    }
    pub fn shifted(&self) -> Option<Store<P, &[P::Sample]>> {
        Some(Store { width: self.width, marker: self.marker, data: &self.data.as_ref()[1..] })
    }
}
fn regroup<P: Copy>(values: &mut [P], size: usize) -> Groups<'_, P> {
    values.reverse();
    Groups { values: values.chunks_exact_mut(size) }
}
impl<P: Project, C: DerefMut<Target=[P::Sample]>> Store<P, C> {
    pub fn samples(&mut self) -> &mut [P::Sample] { &mut self.data[..self.width] }
    pub fn first(&mut self) -> &mut P { P::item(&mut self.data[0..2]) }
    pub fn forward(&mut self) -> &mut P { self.first() }
    pub fn maybe(&mut self, n: usize) -> Option<&mut P> {
        self.data.get_mut(0..n).map(P::item)
    }
    pub fn replace(&mut self, value: P) { *self.first() = value; }
    pub unsafe fn overwrite(&mut self, value: P) {
        self.width = self.width * 10 + 3;
        let slice = unsafe { self.data.get_unchecked_mut(1..3) };
        *P::item(slice) = value;
        self.width = self.width * 10 + 4;
    }
    pub unsafe fn indirect(&mut self, value: P, foreign: *mut P) {
        let slice = unsafe { self.data.get_unchecked_mut(1..3) };
        *P::item(slice) = value;
        unsafe { *foreign = value };
    }
    pub fn projected(&mut self) -> &mut [P] {
        let items = self.samples();
        P::project(items)
    }
    pub fn scan(&mut self) -> Scan<'_, P> {
        let column = self.width;
        Scan { values: self.projected().iter_mut(), column }
    }
    pub fn reversed(&mut self) -> Groups<'_, P> {
        regroup(self.projected(), 2)
    }
    pub fn table(&mut self) -> Table<'_, P> {
        Table { groups: self.reversed(), at: 0 }
    }
    pub fn changed(&mut self) -> &mut [P] {
        self.width += 1;
        let items = self.samples();
        P::project(items)
    }
}
pub fn effectful(src: &mut Store<Pair, Vec<u8>>) -> usize { src.projected().len() }
pub fn scan_pair(src: &mut Store<Pair, Vec<u8>>) { src.scan(); }
pub fn select(src: &mut Store<Pair, Vec<u8>>) { src.first(); }
pub fn forward_pair(src: &mut Store<Pair, Vec<u8>>) { src.forward(); }
pub fn maybe_pair(src: &mut Store<Pair, Vec<u8>>) { src.maybe(2); }
pub fn replace_pair(src: &mut Store<Pair, Vec<u8>>, value: Pair) { src.replace(value); }
pub fn overwrite_pair(src: &mut Store<Pair, Vec<u8>>, value: Pair) {
    assert!(src.data.len() >= 3);
    unsafe { src.overwrite(value); }
}
"""

ORDERED = NEGATIVE + r"""
impl<P: Project, C: DerefMut<Target=[P::Sample]>> Store<P, C> {
    pub fn at(&mut self, k: usize) -> &mut P {
        self.width = self.width * 10 + 2;
        P::item(&mut self.data[k..k+2])
    }
    pub fn ordered(&mut self, value: P) {
        *self.at(1) = { self.width = self.width * 10 + 1; value };
    }
    pub fn range(&mut self, n: usize) -> Option<&mut P> {
        self.data.get_mut(0..{ self.width += 1; n }).map(P::item)
    }
}
pub fn call_ordered(src: &mut Store<Pair, Vec<u8>>, pair: Pair) { src.ordered(pair); }
pub fn call_range(src: &mut Store<Pair, Vec<u8>>, n: usize) { src.range(n); }
"""

ITEM = "BaView_BaTrait_traits_Pixel_from_slice_mut"


def item_witness(pixel, width):
    channels = ", ".join(f"data[start + {i}u64]" for i in range(width))
    return f"""
impl {ITEM}<u8> for {pixel}<u8> {{
    fn prepare(mut data: [u8], start: u64, end: u64, tag: Option<Self>) -> () {{
        assert end <= data.len()
        assert end - start == {width}u64
    }}
    fn get(data: [u8], start: u64, end: u64) -> Self {{
        assert end - start == {width}u64
        {pixel}<u8> {{ field0: [{channels}] }}
    }}
    fn put(mut data: [u8], start: u64, end: u64, move value: Self) -> () {{
        assert end - start == {width}u64
        for i in 0u64..{width}u64 {{
            data[start + i] = value.field0[i]
        }}
    }}
}}
"""


def wide_alpha_pixel(name, width, ty):
    # Only the alpha update is needed. Trap if the generic body takes another path.
    return f"""
impl BaTrait_traits_Pixel<{ty}> for {name}<{ty}> {{
    fn CHANNEL_COUNT() -> u8 {{ {width}u8 }}
    fn HAS_ALPHA() -> bool {{ true }}
    fn alpha(p: Self) -> {ty} {{ p.field0[{width - 1}] }}
    fn apply_with_alpha(mut p: Self, f: ({ty}) -> {ty}, g: ({ty}) -> {ty}) {{
        color__{name}_T__apply_with_alpha<{ty}>(mut p, f, g)
    }}
    fn channels(p: Self) -> [{ty}] {{ p.field0[..] }}
    fn apply(mut p: Self, f: ({ty}) -> {ty}) {{ assert false }}
    fn apply2(mut p: Self, other: Self, f: ({ty}, {ty}) -> {ty}) {{ assert false }}
    fn apply_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(mut p: Self, f: ({ty}) -> {ty}, g: (move {ty}) -> {ty}) {{ assert false }}
    fn map_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(p: Self, f: ({ty}) -> {ty}, g: (move {ty}) -> {ty}) -> Self {{ assert false }}
    fn broadcast(move x: {ty}) -> Self {{ assert false }}
    fn from_slice(data: [{ty}]) -> Self {{ assert false }}
    fn pixels_from_channels(data: [{ty}]) -> [Self] {{ assert false }}
    fn subpixel_DEFAULT_MAX_VALUE() -> {ty} {{ assert false }}
    fn subpixel_bitxor(move a: {ty}, move b: {ty}) -> {ty} {{ assert false }}
    fn subpixel_into_u64(move a: {ty}) -> u64 {{ assert false }}
    fn subpixel_zero() -> {ty} {{ assert false }}
    fn to_luma_alpha(p: Self) -> LumaA<{ty}> {{ assert false }}
}}"""


def float_samples(raw):
    return "[" + ", ".join(f"f32.from_bits({v}u32)" for v in json.loads(raw)) + "]"


def bgr_constructors(expected, lines):
    for row in expected:
        dims, raw, rgb, rgba = row.split("|")
        ty, w, h = dims.split()
        data = float_samples(raw) if ty == "f32" else raw
        bits = "u32" if ty == "f32" else ty
        convert = ".to_bits()" if ty == "f32" else ""
        for name, method, result in (("Rgb", "from_raw_bgr", rgb), ("Rgba", "from_raw_bgra", rgba)):
            call = f"images__buffer__ImageBuffer_color__{name}_S___Container__{method}"
            check = "assert false"
            if result:
                check = f"""
            assert img.width == {w}u32 && img.height == {h}u32
            assert match img.color.primaries {{ .SRgb => true, _ => false }}
            assert match img.color.transfer {{ .SRgb => true, _ => false }}
            assert match img.color.luminance {{ .NonConstant => true, _ => false }}
            let expected: Vec<{bits}> = {result}
            assert img.data.len() == expected.len()
            for k in 0u64..expected.len() {{ assert img.data[k]{convert} == expected[k] }}"""
            lines.append(f"""
test "{method} {ty} {w} x {h} len {len(json.loads(raw))}" {{
    let src: Vec<{ty}> = {data}
    let actual = {call}<{ty}>({w}u32, {h}u32, move src)
    match actual {{
        .None => {{ assert {str(not result).lower()} }}
        .Some(img) => {{ {check} }}
    }}
}}""")


def bgr_outputs(expected, lines):
    for row in expected:
        dims, data, bgr, bgra = row.split("|")
        ty, w, h = dims.split()
        bits = "u32" if ty == "f32" else ty
        convert = ".to_bits()" if ty == "f32" else ""
        if ty == "f32":
            data = float_samples(data)
        for name, method, result in (("Rgb", "into_raw_bgr", bgr), ("Rgba", "into_raw_bgra", bgra)):
            call = f"images__buffer__ImageBuffer_color__{name}_S___Container__{method}"
            lines.append(f"""
test "{method} {ty} {w} x {h}" {{
    let src = ImageBuffer<{name}<{ty}>, Vec<{ty}>> {{
        width: {w}, height: {h}, _phantom: (),
        color: CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }},
        data: {data}
    }}
    let actual = {call}<{ty}>(move src)
    let expected: Vec<{bits}> = {result}
    assert actual.len() == expected.len()
    for k in 0u64..expected.len() {{ assert actual[k]{convert} == expected[k] }}
}}""")


def alpha_additions(expected, lines):
    for row in expected:
        dims, data, mask, result = row.split("|")
        name, ty, w, h, mw, mh = dims.split()
        call = f"images__buffer__ImageBuffer_color__{name}_S___std__vec__Vec_S___add_alpha_channel"
        source = float_samples(data) if ty == "f32" else data
        samples = float_samples(mask) if ty == "f32" else mask
        bits, convert = ("u32", ".to_bits()") if ty == "f32" else (ty, "")
        if result == "DimensionMismatch":
            check = """
    match outcome {
        .Ok(_) => { assert false },
        .Err(err) => {
            match err.value {
                .Parameter { field0 } => {
                    match field0.kind { .DimensionMismatch => (), _ => { assert false } }
                },
                _ => { assert false },
            }
        },
    }"""
        else:
            check = f"""
    match move outcome {{
        .Ok(img) => {{
            assert img.width == {w} && img.height == {h}
            assert match img.color.primaries {{ .SRgb => true, _ => false }}
            assert match img.color.transfer {{ .SRgb => true, _ => false }}
            assert match img.color.luminance {{ .NonConstant => true, _ => false }}
            let expected: Vec<{bits}> = {result}
            assert img.data.len() == expected.len()
            assert img.data.cap() == expected.len()
            for k in 0u64..expected.len() {{ assert img.data[k]{convert} == expected[k] }}
        }},
        .Err(_) => {{ assert false }},
    }}"""
        for i, target in enumerate((f"{call}<{ty}>", f"add_{name.lower()}_{ty}")):
            lines.append(f"""
test "add alpha {name} {ty} {w} x {h} mask {mw} x {mh} {i}" {{
    let rgb = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}
    let src = ImageBuffer<{name}<{ty}>, Vec<{ty}>> {{
        width: {w}, height: {h}, _phantom: (), color: rgb, data: {source}
    }}
    let mask = ImageBuffer<Luma<{ty}>, Vec<{ty}>> {{
        width: {mw}, height: {mh}, _phantom: (), color: rgb, data: {samples}
    }}
    let outcome = try {target}(src, mask)
    {check}
    let before: Vec<{bits}> = {data}
    let original: Vec<{bits}> = {mask}
    assert src.data.len() == before.len() && mask.data.len() == original.len()
    for k in 0u64..before.len() {{ assert src.data[k]{convert} == before[k] }}
    for k in 0u64..original.len() {{ assert mask.data[k]{convert} == original[k] }}
}}""")


def permuted_masks(expected, lines):
    for row in expected:
        dims, data, mask, result = row.split("|")
        w, h, mw, mh = dims.split()
        lines.append(f"""
test "repeated mask {w} x {h} with {mw} x {mh}" {{
    let rgb = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}
    let src = ImageBuffer<Rgb<u8>, Vec<u8>> {{
        width: {w}, height: {h}, _phantom: (), color: rgb, data: {data}
    }}
    let mask = ImageBuffer<Luma<u8>, Vec<u8>> {{
        width: {mw}, height: {mh}, _phantom: (), color: rgb, data: {mask}
    }}
    let expected: Vec<u8> = {result}
    match swapped_mask(src, mask) {{
        .Some(values) => {{
            assert values.len() == expected.len()
            for k in 0u64..expected.len() {{ assert values[k] == expected[k] }}
        }},
        .None => {{ assert false }},
    }}
}}""")


def alpha_updates(expected, lines):
    function = "images__buffer__ImageBuffer_P__Container__set_alpha_channel"
    lines.append(ALPHA_TEST.split('\ntest "', 1)[0].split("namespace baport", 1)[1])
    for name, width in (("LumaA", 2), ("Rgba", 4)):
        channels = ", ".join(f"data[base + {i}u64]" for i in range(width))
        for ty in ("u8", "u16", "f32"):
            if ty != "u8":
                lines.append(wide_alpha_pixel(name, width, ty))
            lines.append(f"""
impl BaSliceView_BaTrait_traits_Pixel_pixels_from_channels_mut<{ty}> for {name}<{ty}> {{
    fn prepare(mut data: [{ty}], start: u64, end: u64, tag: Option<Self>) -> u64 {{
        assert end <= data.len()
        (end - start) / {width}u64
    }}
    fn get(data: [{ty}], start: u64, end: u64, at: u64) -> Self {{
        let base = start + at * {width}u64
        assert base + {width}u64 <= end
        {name}<{ty}> {{ field0: [{channels}] }}
    }}
    fn put(mut data: [{ty}], start: u64, end: u64, at: u64, move value: Self) {{
        let base = start + at * {width}u64
        assert base + {width}u64 <= end
        for i in 0u64..{width}u64 {{ data[base + i] = value.field0[i] }}
    }}
}}""")
    for i, row in enumerate(expected):
        dims, data, mask, result = row.split("|")
        name, ty, w, h, mw, mh, status = dims.split()
        calls = [function + f"<{ty}, {name}<{ty}>>"]
        if name != "Luma":
            calls.append(function + f"__color__{name}_{ty}__std__vec__Vec_{ty}__std__vec__Vec_{ty}_")
        mask_input = mask
        bits = ty
        convert = ""
        if ty == "f32":
            data, mask_input = float_samples(data), float_samples(mask)
            bits, convert = "u32", ".to_bits()"
        check = "assert outcome.is_ok()" if status == "Ok" else f"""
    match outcome {{
        .Ok(_) => {{ assert false }},
        .Err(err) => {{
            match err.value {{
                .Parameter {{ field0 }} => {{
                    match field0.kind {{ .{status} => (), _ => {{ assert false }} }}
                }},
                _ => {{ assert false }},
            }}
        }},
    }}"""
        for j, call in enumerate(calls):
            lines.append(f"""
test "set alpha {name} {ty} {i} {j}" {{
    let rgb = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}
    let dst = ImageBuffer<{name}<{ty}>, Vec<{ty}>> {{
        width: {w}, height: {h}, _phantom: (), color: rgb, data: {data}
    }}
    let mask = ImageBuffer<Luma<{ty}>, Vec<{ty}>> {{
        width: {mw}, height: {mh}, _phantom: (), color: rgb, data: {mask_input}
    }}
    let outcome = try {call}(mut dst, mask)
    {check}
    let expected: Vec<{bits}> = {result}
    assert dst.data.len() == expected.len()
    for k in 0u64..expected.len() {{ assert dst.data[k]{convert} == expected[k] }}
    let original: Vec<{bits}> = {mask}
    assert mask.data.len() == original.len()
    for k in 0u64..original.len() {{ assert mask.data[k]{convert} == original[k] }}
}}""")


def alpha_masks(expected, lines):
    mask = "images__buffer__ImageBuffer_P__Container__to_alpha_mask"
    for i, row in enumerate(expected):
        dims, data, result = row.split("|")
        if i % 3 == 2:
            w, h, trace = dims.split()
            lines.append(f"""
test "constructor order {i}" {{
    let rgb = CicpRgb {{ primaries: .SRgb, transfer: .Linear, luminance: .NonConstant }}
    let src = ImageBuffer<u8, Vec<u8>> {{
        width: {w}, height: {h}, _phantom: (), color: rgb, data: {data}
    }}
    let trace = 0u32
    let out = ordered_mask<u8, u8>(src, [33u8,22u8], mut trace)
    assert trace == {trace}u32
    assert (match move out {{ .Some(image) => image.width == {w} && image.height == {h}, .None => false }}) == {result}
}}""")
            continue
        name, w, h = dims.split()
        calls = [(name + "<u8>", mask + "__color__" + name + "_u8__std__vec__Vec_u8_")]
        if name == "Luma":
            calls.append(("u8", mask + "<u8, u8, Vec<u8>>"))
        for pixel, call in calls:
            lines.append(f"""
test "mask {pixel} {i}" {{
    let rgb = CicpRgb {{ primaries: .SRgb, transfer: .Linear, luminance: .NonConstant }}
    let src = ImageBuffer<{pixel}, Vec<u8>> {{
        width: {w}, height: {h}, _phantom: (), color: rgb, data: {data}
    }}
    let out = {call}(src)
    let expected: Vec<u8> = {result}
    assert out.width == {w} && out.height == {h}
    assert (match out.color.transfer {{ .SRgb => true, _ => false }})
    assert out.data == expected
    let original: Vec<u8> = {data}
    assert src.data == original
}}""")


def conversions(expected, lines):
    lines.extend([GRAY_PIXEL, """
struct GrayIndex { }
impl BaTrait_imageops_colorops_ColorMap<u8> for GrayIndex {
    fn index_of(arg0: Self, arg1: u8) -> u64 {
        imageops__colorops__BiLevel_index_of(BiLevel { }, Luma<u8> { field0: [arg1] })
    }
}
impl BaTrait_color_FromColor<u8> for Rgb<u8> {
    fn from_color_Other(mut arg0: Self, arg1: u8) -> () {
        color__Rgb_T__from_color_4__u8_u8(mut arg0, Luma<u8> { field0: [arg1] })
    }
}
"""])
    convert = "images__buffer__ImageBuffer_P__Container__convert"
    for i, row in enumerate(expected):
        dims, data, expanded, painted, indexed = row.split("|")
        w, h, other = dims.split()
        for kind, pixel, call in [
            ("generic", "u8", convert + "<u8, u8, Vec<u8>, u8, Rgb<u8>>"),
            ("concrete", "Luma<u8>", "expand"),
        ]:
            lines.append(f"""
test "convert {kind} {i}" {{
    let rgb = CicpRgb {{ primaries: .SRgb, transfer: .Linear, luminance: .NonConstant }}
    let src = ImageBuffer<{pixel}, Vec<u8>> {{
        width: {w}, height: {h}, _phantom: (), color: rgb, data: {data}
    }}
    let result = {call}(src)
    let expected: Vec<u8> = {expanded}
    assert result.width == {w} && result.height == {h}
    assert (match result.color.transfer {{ .Linear => true, _ => false }})
    assert (match result.color.primaries {{ .SRgb => true, _ => false }})
    assert (match result.color.luminance {{ .NonConstant => true, _ => false }})
    assert result.data == expected
    let index = {"threshold(src)" if kind == "concrete" else "index_colors<u8, GrayIndex>(src, GrayIndex { })"}
    let indices: Vec<u8> = {indexed}
    assert index.width == {w} && index.height == {h}
    assert index.color.primaries is .Unspecified
    assert index.color.transfer is .Unspecified
    assert index.data == indices
    let original: Vec<u8> = {data}
    assert src.data == original
}}""")
        lines.append(f"""
test "unequal zip {i}" {{
    let rgb = CicpRgb {{ primaries: .SRgb, transfer: .Linear, luminance: .NonConstant }}
    let src = ImageBuffer<u8, Vec<u8>> {{
        width: {w}, height: {h}, _phantom: (), color: rgb, data: {data}
    }}
    let dst = ImageBuffer<Rgb<u8>, Vec<u8>> {{
        width: {other}, height: 1, _phantom: (), color: rgb, data: {[42] * 19}
    }}
    let result = paint<u8, u8, u8, Rgb<u8>>(src, move dst)
    let expected: Vec<u8> = {painted}
    assert result.data == expected
}}""")


def strided_windows(expected, lines):
    for i, case in enumerate(expected):
        fields, samples, values = case.split("|")
        w, h, cs, xs, ys = fields.split()
        rows = json.loads(values)
        for mode, suffix in (("generic", "<u8, Rgb<u8>>"),
                             ("concrete", "__std__vec__Vec_u8__color__Rgb_u8_")):
            lines.append(f"""
test "strided rows {i} {mode}" {{
    let view = View<Vec<u8>, Rgb<u8>> {{
        inner: FlatSamples_2<Vec<u8>> {{ samples: {samples}, color_hint: .None,
            layout: SampleLayout {{ channels: 3, width: {w}, height: {h}, channel_stride: {cs},
                width_stride: {xs}, height_stride: {ys} }} }},
        phantom: ()
    }}
    let result = images__flat__View_Buffer__P__iter_rows{suffix}(view)""")
            if rows is None:
                lines.append("    assert (match result { .Some(_) => false, .None => true })\n}")
                continue
            lines.append("    let cursor = match move result { .Some(c) => c, .None => { assert false } }")
            for index, row in enumerate(rows):
                lines.append(f"""
    let actual{index} = match baStridedNext(mut cursor) {{ .Some(r) => r, .None => {{ assert false }} }}
    let expected{index}: Vec<u8> = {row}
    assert actual{index}.to_vec() == expected{index}""")
            lines.append("""
    assert (match baStridedNext(mut cursor) { .Some(_) => false, .None => true })
    assert (match baStridedNext(mut cursor) { .Some(_) => false, .None => true })
}""")


def flat_reads(expected, lines, traps):
    for i, case in enumerate(expected):
        fields, samples, result = case.split("|")
        cs, xs, ys, x, y = fields.split()
        for name in (("View", "ViewMut") if cs == "1" else ("View",)):
            for mode, suffix in (("generic", "<u8, Rgb<u8>>"),
                                 ("concrete", "__std__vec__Vec_u8__color__Rgb_u8_")):
                read = f"images__flat__{name}_Buffer__P__get_pixel{suffix}"
                # Every valid sample in the Rust fixture is positive.
                trap = result == "[0, 0, 0]"
                check = "" if trap else f"let expected: [u8; 3] = {result}\n    assert p.field0 == expected"
                target = traps if trap else lines
                target.append(f"""
test "flat read {i} {name} {mode}" {{
    let view = {name}<Vec<u8>, Rgb<u8>> {{
        inner: FlatSamples_2<Vec<u8>> {{ samples: {samples}, color_hint: .None,
            layout: SampleLayout {{ channels: 3, width: 2, height: 2, channel_stride: {cs},
                width_stride: {xs}, height_stride: {ys} }} }},
        phantom: ()
    }}
    let p = {read}(view, {x}u32, {y}u32)
    {check}
}}""")


def mono_views(expected, lines, traps):
    for i, case in enumerate(expected):
        fields, pixel, layout, samples = case.split("|")
        width, height, change = fields.split()
        method = "adjusted" if change == "true" else "with_monocolor"
        for mode, suffix in (("generic", "<u8, Rgb<u8>>"), ("concrete", "__color__Rgb_u8_")):
            call = "images__flat__View___buf___P_as_traits__Pixel___Subpixel___P__" + method + suffix
            body = f"""
    let pixel = Rgb<u8> {{ field0: {pixel} }}
    let view = {call}(pixel, {width}u32, {height}u32)"""
            if layout == "trap":
                traps.append(f'test "snapshot {i} {mode}" {{\n{body}\n}}')
                continue
            n, w, h, cs, xs, ys = layout.split()
            lines.append(f"""
test "snapshot {i} {mode}" {{
    {body}
    let expected: Vec<u8> = {samples}
    assert view.inner.samples == expected
    assert view.inner.color_hint.is_none()
    let expectedLayout = SampleLayout {{ channels: {n}, width: {w}, height: {h},
        channel_stride: {cs}, width_stride: {xs}, height_stride: {ys} }}
    assert view.inner.layout == expectedLayout
}}""")


def flat_writes(expected, lines, traps):
    for i, case in enumerate(expected):
        fields, samples, result = case.split("|")
        xs, ys, x, y, valid = fields.split()
        for mode, suffix, move in (
            ("generic", "<u8, Rgb<u8>>", "move "),
            ("concrete", "__std__vec__Vec_u8__color__Rgb_u8_", ""),
        ):
            setter = "images__flat__ViewMut_Buffer__P__put_pixel" + suffix
            check = ""
            if valid == "true":
                check = f"let expected: Vec<u8> = {result}\n    assert view.inner.samples == expected"
            target = lines if valid == "true" else traps
            target.append(f"""
test "flat write {i} {mode}" {{
    let view = ViewMut<Vec<u8>, Rgb<u8>> {{
        inner: FlatSamples_2<Vec<u8>> {{ samples: {samples}, color_hint: .None,
            layout: SampleLayout {{ channels: 3, width: 2, height: 2, channel_stride: 1,
                width_stride: {xs}, height_stride: {ys} }} }},
        phantom: ()
    }}
    {setter}(mut view, {x}u32, {y}u32, {move}Rgb<u8> {{ field0: [17, 37, 71] }})
    {check}
}}""")


def sample_indices(expected, lines, traps):
    for i, case in enumerate(expected):
        fields, samples, read, result = case.split("|")
        cs, xs, ys, c, x, y = fields.split()
        for mode, suffix in (("generic", "<u8>"), ("concrete", "__std__vec__Vec_u8_")):
            args = f"(flat, ({c}u8, {x}u32, {y}u32))"
            get = f"images__flat__FlatSamples_Buffer__index_2{suffix}{args}"
            put = f"images__flat__FlatSamples_Buffer__index_mut{suffix}(mut flat, ({c}u8, {x}u32, {y}u32))"
            setup = f"""
    let flat = FlatSamples_2<Vec<u8>> {{ samples: {samples}, color_hint: .None,
        layout: SampleLayout {{ channels: 2, width: 3, height: 2, channel_stride: {cs}u64,
            width_stride: {xs}u64, height_stride: {ys}u64 }} }}"""
            if read == "0":  # Rust trapped. All samples start at one or higher.
                for op, call in (("read", get), ("write", put)):
                    traps.append(f'test "flat {op} {mode} {i}" {{\n{setup}\n    let ignored = {call}\n}}')
                continue
            value = "sample[0]" if mode == "generic" else "sample"
            lines.append(f"""
test "flat {mode} {i}" {{
    {setup}
    let sample = {get}
    assert {value} == {read}u8
    let cell = {put}
    assert cell.len() == 1
    cell[0] = 42u8
    let after: Vec<u8> = {result}
    assert flat.samples == after
}}""")


def flat_reborrows(mode, width, height, samples):
    suffix = "<u8, Luma<u8>>" if mode == "generic" else "__std__vec__Vec_u8__color__Luma_u8_"
    lines = [f"""
    let layout = SampleLayout {{ channels: 1, channel_stride: 1, width: {width},
        width_stride: 1, height: {height}, height_stride: {width} }}
    let raw: Vec<u8> = {samples}"""]
    for name in ("View", "ViewMut"):
        lines.append(f"""
    let src{name} = {name}<Vec<u8>, Luma<u8>> {{
        inner: FlatSamples_2<Vec<u8>> {{ samples: {samples}, layout: layout, color_hint: .Some(.L8) }},
        phantom: ()
    }}
    let result{name} = images__flat__{name}_Buffer__P__to_pixel_view{suffix}(src{name})
    if result{name} is .Some(view) {{
        assert view.inner.layout == layout
        assert view.inner.color_hint is .None
        assert view.inner.samples.len() == raw.len()
        for k in 0u64..raw.len() {{ assert view.inner.samples[k] == raw[k] }}
    }} else {{ assert false }}""")
    return "\n".join(lines)


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ProjectedPixels(unittest.TestCase):
    def test_pixels(self):
        pins = json.loads((ROOT / "benchmarks/sources.json").read_text())
        head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=IMAGE, text=True)
        self.assertEqual(head.strip(), pins["image-rs/image"])
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            crate = root / "image"
            shutil.copytree(IMAGE / "src", crate / "src")
            for name in ("Cargo.toml", "Cargo.lock", "README.md"):
                if (IMAGE / name).exists():
                    shutil.copy(IMAGE / name, crate)
            for name in ("examples", "benches", "tests"):
                (crate / name).symlink_to((IMAGE / name).resolve(), target_is_directory=True)
            with (crate / "src/lib.rs").open("a") as output:
                output.write(CALLERS)
                for pixel, dest in (("Luma", "LumaA"), ("Rgb", "Rgba")):
                    for ty in ("u8", "u16", "f32"):
                        output.write(f"""
/// Call the concrete alpha constructor.
pub fn add_{pixel.lower()}_{ty}(src: &ImageBuffer<{pixel}<{ty}>, Vec<{ty}>>,
    mask: &ImageBuffer<Luma<{ty}>, Vec<{ty}>>) -> ImageResult<ImageBuffer<{dest}<{ty}>, Vec<{ty}>>> {{
    src.add_alpha_channel(mask)
}}
""")
            with (crate / "src/images/flat.rs").open("a") as output:
                output.write(VALIDATORS)
            with (crate / "src/images/buffer_par.rs").open("a") as output:
                output.write(PARALLEL_OVERRIDE)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            port = root / "port"
            subprocess.run([*CLI, crate / "Cargo.toml", port], check=True, env=env,
                           stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertTrue(items["read_external"])
            self.assertTrue(items["partial"])
            self.assertTrue(items["escaping_mask"])
            self.assertTrue(items["indirect_mask"])
            self.assertTrue(items["observed_mask"])
            self.assertTrue(items["fixed_mask"])
            self.assertTrue(items["shortened_mask"])
            self.assertIsNone(items["swapped_mask"])
            instances = {f["name"]: f["todo"] for f in report["instances"]}
            for pixel in ("Luma", "Rgb"):
                add = f"images__buffer__ImageBuffer_color__{pixel}_S___std__vec__Vec_S___add_alpha_channel"
                self.assertIsNone(items[add])
                for ty in ("u8", "u16", "f32"):
                    self.assertIsNone(instances[f"{add}__{ty}"])
                    self.assertIsNone(items[f"add_{pixel.lower()}_{ty}"])
            self.assertTrue(items["side_effect"])
            self.assertTrue(items["other_channel"])
            self.assertTrue(items["captured_pixel"])
            self.assertTrue(items["twice_pixel"])
            self.assertTrue(items["images__buffer__ImageBuffer_P__C__custom_cursor"])
            self.assertTrue(items["images__buffer__ImageBuffer_P__C__shorter"])
            for suffix in ("__altered_bgr", "__conditional_bgr", "__altered_constructor", "__indirect_constructor"):
                blocked = [reason for name, reason in items.items() if name.endswith(suffix)]
                self.assertEqual(len(blocked), 1)
                self.assertTrue(blocked[0])
            self.assertIsNone(items["images__buffer__ImageBuffer_P__Container__set_alpha_channel"])
            self.assertIsNone(items["ordered_mask"])
            self.assertIsNone(items["images__buffer__ImageBuffer_P__Container__to_alpha_mask"])
            self.assertIsNone(items["windows"])
            for method in ("observed_rows", "growing_rows"):
                self.assertTrue(items["images__flat__View_B__P__" + method])
            self.assertTrue(items["fixed_index"])
            self.assertTrue(items["double_index"])
            self.assertIsNone(items["index_colors"])
            self.assertIsNone(items["threshold"])
            self.assertIsNone(items["paint"])
            self.assertIsNone(items["expand"])
            indirect = [f for f in report["functions"] if f["name"].endswith("__P__indirect")]
            self.assertEqual(len(indirect), 1)
            self.assertTrue(indirect[0]["todo"])
            with (crate / "src/lib.rs").open("a") as output:
                output.write(FLAT_ORACLE)
            (crate / "src/bin").mkdir(exist_ok=True)
            (crate / "src/bin/projection.rs").write_text(ORACLE)
            expected = subprocess.check_output(
                ["cargo", "+" + TOOLCHAIN, "run", "--quiet", "--bin", "projection"],
                cwd=crate, env=env, text=True,
            ).splitlines()
            self.assertEqual(len(expected), 204)
            prelude = [NATIVE.split('\ntest "', 1)[0], FROM_FN_LUMA_WITNESS, FROM_FN_RGB_IMPLS,
                       item_witness("Luma", 1), item_witness("Rgb", 3), NUMERIC_WITNESSES]
            lines = prelude.copy()
            traps = prelude.copy()
            permuted_masks([row[5:] for row in expected if row.startswith("SWAP ")], lines)
            expected = [row for row in expected if not row.startswith("SWAP ")]
            alpha_additions([row[4:] for row in expected if row.startswith("ADD ")], lines)
            expected = [row for row in expected if not row.startswith("ADD ")]
            bgr_constructors([row[4:] for row in expected if row.startswith("NEW ")], lines)
            expected = [row for row in expected if not row.startswith("NEW ")]
            updates = expected[:54]
            bgr_outputs([row[4:] for row in updates if row.startswith("BGR ")], lines)
            alpha_updates([row for row in updates if not row.startswith("BGR ")], lines)
            expected = expected[54:]
            alpha_masks(expected[:15], lines)
            expected = expected[15:]
            strided_windows(expected[:8], lines)
            expected = expected[8:]
            conversions(expected[:5], lines)
            expected = expected[5:]
            for row in expected[:4]:
                count, data, trace = row.split("|")
                lines.append(f"""
test "limited {count}" {{
    let result = limited({count}u64)
    let expected: [u8; 3] = {data}
    assert result.0 == expected
    assert result.1 == {trace}u64
}}""")
            flat_reads(expected[4:13], lines, traps)
            expected = expected[13:]
            mono_views(expected[:12], lines, traps)
            expected = expected[12:]
            flat_writes(expected[:6], lines, traps)
            sample_indices(expected[6:15], lines, traps)
            function = "images__buffer__ImageBuffer_P__Container__pixels_mut"
            witness = "BaSliceView_BaTrait_traits_Pixel_pixels_from_channels_mut"
            for i, case in enumerate(expected[15:]):
                fields, data, result, inherent, via_trait, unchecked, original = case.split("|")
                pixel, w, h, length, count, nrows = fields.split()
                channels = 1 if pixel == "Luma" else 3
                for mode, call in (
                    ("generic", f"{function}<u8, {pixel}<u8>>"),
                    ("concrete", f"{function}__color__{pixel}_u8__std__vec__Vec_u8_"),
                ):
                    item = call.replace("pixels_mut", "get_pixel_mut")
                    index = call.replace("pixels_mut", "index_mut")
                    checked = call.replace("pixels_mut", "get_pixel_mut_checked")
                    enumerate_pixels = call.replace("pixels_mut", "enumerate_pixels_mut")
                    rows_mut = call.replace("pixels_mut", "rows_mut")
                    enumerate_rows = call.replace("pixels_mut", "enumerate_rows_mut")
                    shared = ""
                    if mode == "concrete":
                        shared = f"""
    let shared = {call.replace("pixels_mut", "enumerate_rows")}(img)
    let indexed = {call.replace("pixels_mut", "par_enumerate_pixels")}(img)
    assert indexed.width == {w} && indexed.pixels.len() == {length}
    assert shared.width == {w} && shared.y == 0
    assert shared.rows.width == {max(1, int(w))}
    assert shared.rows.front == 0 && shared.rows.back == 0
    assert shared.rows.data.len() == {length}
    let original: Vec<u8> = {original}
    for i in 0u64..original.len() {{
        assert shared.rows.data[i / {channels}u64].field0[i % {channels}u64] == original[i]
        assert indexed.pixels[i / {channels}u64].field0[i % {channels}u64] == original[i]
    }}"""
                    writes = ""
                    if int(length):
                        writes = f"{count.replace('_count', '_at')}(mut img, 0u32, 0u32)"
                        for n, (x, y, c, delta) in enumerate((
                            (int(w) - 1, int(h) - 1, channels - 1, 17), (0, 0, 0, 2)
                        )):
                            writes += f"""
    let v{n} = {item}(mut img, {x}u32, {y}u32)
    let end{n} = v{n}.data.len()
    let p{n}: {pixel}<u8> = {ITEM}.get(v{n}.data, 0u64, end{n})
    p{n}.field0[{c}] += {delta}u8
    {ITEM}.put(mut v{n}.data, 0u64, end{n}, move p{n})"""
                        writes += f"""
    let indexed = {index}(mut img, ({int(w) - 1}u32, 0u32))
    let size = indexed.data.len()
    let pixel: {pixel}<u8> = {ITEM}.get(indexed.data, 0u64, size)
    pixel.field0[0] += 11u8
    {ITEM}.put(mut indexed.data, 0u64, size, move pixel)
    let found = {checked}(mut img, 0u32, {int(h) - 1}u32)
    match found {{
        .Some(v) => {{ v.data[0] += 9u8 }},
        .None => {{ assert false }}
    }}"""
                    setters = ""
                    if int(length):
                        for method, v, x, y, expected_data in [
                            ("put_pixel", 73, 0, 0, inherent),
                            ("put_pixel_2", 82, int(w) - 1, int(h) - 1, via_trait),
                            ("unsafe_put_pixel", 91, int(w) // 2, int(h) - 1, unchecked),
                        ]:
                            setter = call.replace("pixels_mut", method)
                            value = f"{pixel}<u8> {{ field0: {[v] * channels} }}"
                            if mode == "generic":
                                value = f"move {value}"
                            write = f"{setter}(mut img, {x}u32, {y}u32, {value})"
                            if method == "unsafe_put_pixel":
                                write = f"provide {{ std.Unsafe }} {{ {write} }}"
                            setters += f"""
    {write}
    let {method}_expected: Vec<u8> = {expected_data}
    assert img.data == {method}_expected"""
                    if (w, h) == ("3", "2"):
                        for x, y in [(w, 0), (0, h)]:
                            for operation, access in (
                                ("get", f"{item}(mut img, {x}u32, {y}u32)"),
                                ("index", f"{index}(mut img, ({x}u32, {y}u32))"),
                            ):
                                traps.append(f"""
test "outside {operation} {mode} {pixel} {x} {y}" {{
    let rgb = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}
    let img = ImageBuffer<{pixel}<u8>, Vec<u8>> {{
        width: {w}, height: {h}, _phantom: (), color: rgb, data: {data}
    }}
    let bad = {access}
}}""")
                    lines.append(f"""
test "pixels {mode} {i}" {{
    {flat_reborrows(mode, w, h, data) if pixel == "Luma" else ""}
    let rgb = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}
    let img = ImageBuffer<{pixel}<u8>, Vec<u8>> {{
        width: {w}, height: {h}, _phantom: (), color: rgb, data: {data}
    }}
    {shared}
    assert {count}(mut img) == {length}
    let view = {call}(mut img)
    assert view.len == {length}
    let end = view.data.len()
    assert end == {int(length) * channels}
    for at in 0u64..view.len {{
        let item: {pixel}<u8> = {witness}.get(view.data, 0u64, end, at)
        item.field0[at % {channels}u64] += at.to_u8() + 1u8
        {witness}.put(mut view.data, 0u64, end, at, move item)
    }}
    let cursor = {enumerate_pixels}(mut img)
    assert cursor.width == {w}
    assert cursor.x == 0 && cursor.y == 0
    assert cursor.pixels.1 == 0
    assert cursor.pixels.0.len == {length}
    let limit = cursor.pixels.0.data.len()
    assert limit == end
    while cursor.pixels.1 < cursor.pixels.0.len {{
        if cursor.x >= cursor.width {{
            cursor.x = 0
            cursor.y += 1
        }}
        let index = cursor.pixels.1
        let p: {pixel}<u8> = {witness}.get(cursor.pixels.0.data, 0u64, limit, index)
        p.field0[{channels - 1}] += (cursor.x + 3u32 * cursor.y + 5u32).to_u8()
        {witness}.put(mut cursor.pixels.0.data, 0u64, limit, index, move p)
        cursor.pixels.1 += 1
        cursor.x += 1
    }}
    let parallel = {call.replace("pixels_mut", "par_enumerate_pixels_mut")}(mut img)
    assert parallel.width == {w}
    assert parallel.pixels.0.len == {length}
    assert parallel.pixels.0.data.len() == end
    assert parallel.pixels.1 == 0
    let stride = parallel.width.to_u64()
    for i in 0u64..parallel.pixels.0.len {{
        let p: {pixel}<u8> = {witness}.get(parallel.pixels.0.data, 0u64, end, i)
        p.field0[0] += (2u64 * (i % stride) + i / stride + 1u64).to_u8()
        {witness}.put(mut parallel.pixels.0.data, 0u64, end, i, move p)
    }}
    let rows = {rows_mut}(mut img)
    assert rows.width == {max(int(w), 1)}
    assert rows.data.len == {length}
    assert rows.front == 0 && rows.back == 0
    let nrows = rows.data.len / rows.width
    assert nrows == {nrows}
    let n = rows.data.data.len()
    for i in 0u64..nrows {{
        let row = if i % 2u64 == 0 {{
            rows.front += 1
            rows.front - 1
        }} else {{
            rows.back += 1
            nrows - rows.back
        }}
        let at = (row + 1) * rows.width - 1
        let p: {pixel}<u8> = {witness}.get(rows.data.data, 0u64, n, at)
        p.field0[0] += i.to_u8() + 1u8
        {witness}.put(mut rows.data.data, 0u64, n, at, move p)
    }}
    assert rows.front + rows.back == nrows
    let numbered = {enumerate_rows}(mut img)
    assert numbered.width == {w}
    assert numbered.y == 0
    assert numbered.rows.width == {max(int(w), 1)}
    assert numbered.rows.front == 0 && numbered.rows.back == 0
    assert numbered.rows.data.len == {length}
    let parts = numbered.rows.data.data.len()
    while numbered.rows.front < nrows {{
        let at = numbered.rows.front * numbered.rows.width
        let q: {pixel}<u8> = {witness}.get(numbered.rows.data.data, 0u64, parts, at)
        q.field0[{channels - 1}] += numbered.y.to_u8() + 7u8
        {witness}.put(mut numbered.rows.data.data, 0u64, parts, at, move q)
        numbered.rows.front += 1
        numbered.y += 1
    }}
    {writes}
    let outsideX = {checked}(mut img, {w}u32, 0u32)
    assert (match outsideX {{ .Some(_) => false, .None => true }})
    let outsideY = {checked}(mut img, 0u32, {h}u32)
    assert (match outsideY {{ .Some(_) => false, .None => true }})
    let expected: Vec<u8> = {result}
    assert img.data == expected
    {setters}
}}""")
            test = port / "pixels_test.blood"
            test.write_text(complete((port / "port.blood").read_text(), "\n".join(lines) + "\n"))
            subprocess.run(["blood", "check", "--db", root / "check.db"],
                           env=env, cwd=port, check=True)
            run = subprocess.run(["blood", "test", "--engine", "native", "--db",
                                  root / "test.db", test.name], cwd=port, env=env,
                                 capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("executed=372 passed=372 failed=0 skipped=0 refused=0", run.stdout)
            # A read from the returned slice after mutating its lender must be rejected.
            conflict = "\n".join(lines).replace(
                "assert view.inner.layout == layout",
                "srcView.inner.samples[0] = 9u8\n        assert view.inner.layout == layout",
                1,
            )
            test.write_text(complete((port / "port.blood").read_text(), conflict))
            invalid = subprocess.run(["blood", "test", "--engine", "native", "--db",
                                      root / "conflict.db", test.name], cwd=port, env=env,
                                     capture_output=True, text=True)
            self.assertNotEqual(invalid.returncode, 0)
            self.assertIn("live_view", invalid.stdout + invalid.stderr)
            test.write_text(complete((port / "port.blood").read_text(), "\n".join(traps) + "\n"))
            panic = subprocess.run(["blood", "test", "--engine", "native", "--db",
                                    root / "panic.db", test.name], cwd=port, env=env,
                                   capture_output=True, text=True)
            self.assertIn("executed=54 passed=0 failed=54 skipped=0 refused=0",
                          panic.stdout + panic.stderr)

    def test_projected_assignment_order(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "order.rs"
            source.write_text(ORDERED)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, env=env, stdout=subprocess.DEVNULL)
            main = root / "main.rs"
            main.write_text(ORDERED + r"""
fn main() {
    for width in [0, 1, 3, 9] {
        let mut store = Store { width, data: vec![4, 8, 9, 6], marker: std::marker::PhantomData };
        call_ordered(&mut store, Pair([width as u8, 57]));
        assert!(store.range(5).is_none());
        store.range(2).unwrap().0[1] += 9;
        let previous = store.data.clone();
        overwrite_pair(&mut store, Pair([width as u8, 61]));
        println!("{} {} {:?}|{:?}", width, store.width, previous, store.data);
    }
}
""")
            subprocess.run(["rustc", "+" + TOOLCHAIN, main, "-o", root / "oracle"], check=True)
            rows = subprocess.check_output([root / "oracle"], text=True).splitlines()
            self.assertEqual(len(rows), 4)
            witness = item_witness("Pair", 2).replace("Pair<u8>", "Pair")
            lines = ["namespace baport", witness.replace(ITEM, "BaView_BaTrait_Project_item")]
            for row in rows:
                before, after, vectors = row.split(" ", 2)
                data, final_data = vectors.split("|")
                for mode, call in [
                    ("generic", "Store_P__C__ordered<u8, Pair>"),
                    ("concrete", "Store_P__C__ordered__Pair_std__vec__Vec_u8_"),
                    ("caller", "call_ordered"),
                ]:
                    move = "move " if mode == "generic" else ""
                    lookup = ("Store_P__C__range<u8, Pair>" if mode == "generic"
                              else "Store_P__C__range__Pair_std__vec__Vec_u8_")
                    overwrite = call.replace("ordered", "overwrite")
                    if mode == "caller":
                        overwrite = "overwrite_pair"
                    lines.append(f"""
test "order {mode} {before}" {{
    let s = Store<Pair, Vec<u8>> {{ width: {before}, data: [4, 8, 9, 6], marker: () }}
    {call}(mut s, {move}Pair {{ field0: [{before}, 57] }})
    let missing = {lookup}(mut s, 5u64)
    assert (match missing {{ .None => true, .Some(_) => false }})
    let present = {lookup}(mut s, 2u64)
    match present {{
        .Some(v) => {{ v.data[1] += 9u8 }},
        .None => {{ assert false }}
    }}
    let expected: Vec<u8> = {data}
    assert s.data == expected
    provide {{ std.Unsafe }} {{
        {overwrite}(mut s, {move}Pair {{ field0: [{before}, 61] }})
    }}
    assert s.width == {after}
    let finalData: Vec<u8> = {final_data}
    assert s.data == finalData
}}""")
            test = port / "order_test.blood"
            test.write_text(complete((port / "port.blood").read_text(), "\n".join(lines) + "\n"))
            subprocess.run(["blood", "check", "--db", root / "check.db"],
                           env=env, cwd=port, check=True)
            run = subprocess.run(["blood", "test", "--engine", "native", "--db",
                                  root / "order.db", test.name], cwd=port, env=env,
                                 capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("executed=12 passed=12 failed=0 skipped=0 refused=0", run.stdout)

    def test_concrete_layout_and_effects(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            for label, code in (
                ("effect", NEGATIVE),
                ("layout", NEGATIVE.replace("samples[0] += 1;", "").replace("#[repr(transparent)]", "")),
            ):
                source = root / "store.rs"
                source.write_text(code)
                port = root / label
                subprocess.run([*CLI, source, port], check=True, env=env, stdout=subprocess.DEVNULL)
                report = json.loads((port / "translation.json").read_text())
                items = {f["name"]: f["todo"] for f in report["functions"] + report["instances"]}
                self.assertIsNone(items["Store_P__C__projected"])
                self.assertTrue(items["Grid_B__alternate"])
                self.assertTrue(items["Grid_B__external"])
                self.assertTrue(items["Store_P__C__guarded"])
                self.assertIsNone(items["Store_P__C__scan"])
                self.assertIn("observes projected elements", items["Store_P__C__reversed"])
                self.assertTrue(items["Store_P__C__table"])
                self.assertTrue(items["scan_pair"])
                self.assertTrue(items["Store_P__C__changed"])
                self.assertTrue(items["effectful"])
                self.assertIn("unproven concrete mutable slice layout", items.values(), items)
                self.assertIsNone(items["Store_P__C__first"])
                self.assertIsNone(items["Store_P__C__forward"])
                self.assertIsNone(items["Store_P__C__maybe"])
                self.assertIsNone(items["Store_P__C__replace"])
                self.assertIsNone(items["Store_P__C__overwrite"])
                self.assertTrue(items["Store_P__C__indirect"])
                self.assertTrue(items["Store_P__C__duplicate"])
                self.assertTrue(items["Store_P__C__shifted"])
                if label == "layout":
                    self.assertTrue(items["overwrite_pair"])
                    self.assertTrue(items["select"])
                    self.assertTrue(items["forward_pair"])
                    self.assertTrue(items["maybe_pair"])
                    self.assertTrue(items["replace_pair"])
                else:
                    self.assertIsNone(items["select"])
                    self.assertIsNone(items["forward_pair"])
                    self.assertIsNone(items["maybe_pair"])
                    self.assertIsNone(items["replace_pair"])
                subprocess.run(["blood", "check", "--db", root / f"{label}.db"],
                               env=env, cwd=port, check=True)
