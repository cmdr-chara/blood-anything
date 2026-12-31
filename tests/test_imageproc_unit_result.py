"""Exercise a direct Result<(), E>::unwrap and its concrete MIR substitutions."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

from test_imageproc_histogram import WITNESS
from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed
from test_imageproc_projected_view import mutable_view


# Append helpers only to a temporary copy. The calls force rustc to select
# concrete instances of the same draw_cross and copy_from used in the crate.
PROBES = r"""
/// Copy polygon.
pub fn filled_copy(src: &Tiny, points: &[point::Point<i32>]) -> image::GrayImage {
    drawing::draw_polygon(src, points, image::Luma([37]))
}
/// Copy before plotting.
pub fn copy_line_segment(src: &Tiny, start: (i32, i32), end: (i32, i32)) -> image::GrayImage {
    drawing::draw_antialiased_line_segment(src, start, end, image::Luma([37]), shade)
}

/// Forward the callback to every segment on the copied image.
pub fn copy_polygon(src: &Tiny, points: &[point::Point<i32>]) -> image::GrayImage {
    drawing::draw_antialiased_polygon(src, points, image::Luma([37]), shade)
}

/// Reborrow the image through the helper, then read it back.
pub fn oracle_polar_mut(img: &mut image::GrayImage, lines: &[hough::PolarLine]) {
    hough::draw_polar_lines_mut(img, lines, image::Luma([97]));
}

/// Apply the copying variant to the same source.
pub fn oracle_polar(img: &image::GrayImage, lines: &[hough::PolarLine]) -> image::GrayImage {
    hough::draw_polar_lines(img, lines, image::Luma([97]))
}

/// Concrete mutable input, with an owned result.
pub fn oracle_polygon(img: &mut Tiny, points: &[point::Point<f32>]) -> image::GrayImage {
    drawing::draw_hollow_polygon(img, points, image::Luma([97]))
}

/// Vary the width of the same overlapping slice iterator.
pub fn window_copy<I: image::GenericImage>(
    src: &I, data: &[u32], width: usize, color: I::Pixel,
) -> definitions::Image<I::Pixel> {
    use image::GenericImage;
    let mut result = definitions::Image::new(src.width(), src.height());
    result.copy_from(src, 0, 0).unwrap();
    plot_windows(&mut result, data, width, color);
    result
}

fn plot_windows<C: drawing::Canvas>(dst: &mut C, data: &[u32], width: usize, color: C::Pixel) {
    for row in data.windows(width) {
        dst.draw_pixel(row[0], row[width - 1], color);
    }
}

/// Concrete window width probe.
pub fn oracle_windows(src: &Tiny, data: &[u32], width: usize) -> image::GrayImage {
    window_copy(src, data, width, image::Luma([97]))
}

/// Select a concrete projection for the two pixel constructors.
pub fn oracle_haar(img: &Tiny, feature: haar::HaarFeature) -> image::GrayImage {
    haar::draw_haar_feature(img, feature)
}

/// Concrete drawing caller.
pub fn oracle_cross(img: &Tiny, x: i32, y: i32) -> image::GrayImage {
    drawing::draw_cross(img, image::Luma([97]), x, y)
}
/// Exercise an exclusive receiver forwarded through nested drawing calls.
pub fn oracle_circle(img: &Tiny, center: (i32, i32), radius: i32) -> image::GrayImage {
    drawing::draw_hollow_circle(img, center, radius, image::Luma([97]))
}
/// Concrete filled-circle caller.
pub fn oracle_filled_circle(img: &Tiny, center: (i32, i32), radius: i32) -> image::GrayImage {
    drawing::draw_filled_circle(img, center, radius, image::Luma([97]))
}
/// Concrete hollow ellipse caller.
pub fn oracle_hollow_ellipse(img: &Tiny, center: (i32, i32), rx: i32, ry: i32) -> image::GrayImage {
    drawing::draw_hollow_ellipse(img, center, rx, ry, image::Luma([97]))
}

/// Concrete filled ellipse caller.
pub fn oracle_filled_ellipse(img: &Tiny, center: (i32, i32), rx: i32, ry: i32) -> image::GrayImage {
    drawing::draw_filled_ellipse(img, center, rx, ry, image::Luma([97]))
}

/// Exercise float intrinsics and repeated closure calls.
pub fn oracle_bezier(img: &Tiny, start: (f32, f32), end: (f32, f32),
                     a: (f32, f32), b: (f32, f32)) -> image::GrayImage {
    drawing::draw_cubic_bezier_curve(img, start, end, a, b, image::Luma([97]))
}
/// Concrete line caller.
pub fn oracle_line(img: &Tiny, start: (f32, f32), end: (f32, f32)) -> image::GrayImage {
    drawing::draw_line_segment(img, start, end, image::Luma([97]))
}
/// Concrete rectangle callers.
pub fn oracle_hollow_rect(img: &Tiny, bounds: rect::Rect) -> image::GrayImage {
    drawing::draw_hollow_rect(img, bounds, image::Luma([97]))
}
/// Fill a rectangle.
pub fn oracle_filled_rect(img: &Tiny, bounds: rect::Rect) -> image::GrayImage {
    drawing::draw_filled_rect(img, bounds, image::Luma([97]))
}
/// Expose both dimension errors by varying the copy offset.
pub fn checked_copy<I: image::GenericImage>(
    src: &I,
    x: u32,
    y: u32,
) -> definitions::Image<I::Pixel> {
    use image::GenericImage;
    let mut out = definitions::Image::new(src.width(), src.height());
    out.copy_from(src, x, y).unwrap();
    out
}
/// Concrete copy caller.
pub fn oracle_copy(img: &Tiny, x: u32, y: u32) -> image::GrayImage {
    checked_copy(img, x, y)
}
/// Record every write in order, including repeated visits to a single pixel.
#[derive(Clone, Copy)]
pub struct Trace {
    /// Number of writes.
    pub count: usize,
    /// Pixel and position in order of arrival.
    pub writes: [u32; 64],
}
impl drawing::Canvas for Trace {
    type Pixel = image::Luma<u8>;
    fn dimensions(&self) -> (u32, u32) { (7, 7) }
    fn get_pixel(&self, _x: u32, _y: u32) -> Self::Pixel { image::Luma([0]) }
    fn draw_pixel(&mut self, x: u32, y: u32, pixel: Self::Pixel) {
        assert!(x < 7 && y < 7);
        self.writes[self.count] = 100 * pixel.0[0] as u32 + 10 * y + x;
        self.count += 1;
    }
}
/// Record the order of scanline fills and all subsequent outline calls.
pub fn trace_polygon(dst: &mut Trace, points: &[point::Point<i32>]) {
    drawing::draw_polygon_mut(dst, points, image::Luma([37]));
}
/// Exercise a concrete Canvas.
pub fn trace_outline(dst: &mut Trace, center: (i32, i32), rx: i32, ry: i32) {
    drawing::draw_hollow_ellipse_mut(dst, center, rx, ry, image::Luma([37]));
}
/// Exercise a concrete Canvas with scanline fills.
pub fn trace_fill(dst: &mut Trace, center: (i32, i32), rx: i32, ry: i32) {
    drawing::draw_filled_ellipse_mut(dst, center, rx, ry, image::Luma([37]));
}
/// Fixed storage.
#[derive(Clone, Copy)]
pub struct Tiny {
    width: u32,
    height: u32,
    /// Include padding to expose out-of-bounds writes.
    pub data: [image::Luma<u8>; 9],
    /// Record repeated writes to the same pixel, including their values.
    pub trace: Trace,
}
impl Tiny {
    /// Distinct intensities make transpositions and missed writes visible.
    pub fn sample(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            trace: Trace { count: 0, writes: [0; 64] },
            data: std::array::from_fn(|i| image::Luma([i as u8 + 1])),
        }
    }
}
impl image::GenericImageView for Tiny {
    type Pixel = image::Luma<u8>;
    fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    fn get_pixel(&self, x: u32, y: u32) -> Self::Pixel {
        self.data[(y * self.width + x) as usize]
    }
}
impl image::GenericImage for Tiny {
    fn get_pixel_mut(&mut self, x: u32, y: u32) -> &mut Self::Pixel {
        &mut self.data[(y * self.width + x) as usize]
    }
    fn put_pixel(&mut self, x: u32, y: u32, p: Self::Pixel) {
        assert!(x < self.width && y < self.height);
        let index = y * self.width + x;
        drawing::Canvas::draw_pixel(&mut self.trace, x, y, p);
        self.data[index as usize] = p;
    }
    fn blend_pixel(&mut self, x: u32, y: u32, p: Self::Pixel) {
        self.put_pixel(x, y, p);
    }
}
/// The contribution of all three parameters is visible even for zero weight.
pub fn shade(line: image::Luma<u8>, old: image::Luma<u8>, weight: f32) -> image::Luma<u8> {
    image::Luma([line.0[0] + old.0[0] % 32 + ((weight + 1.0) * 50.0) as u8])
}

/// Pass the blend callback through the polygon outline closure.
pub fn oracle_aa_poly(dst: &mut Tiny, points: &[point::Point<i32>]) {
    drawing::draw_antialiased_polygon_mut(dst, points, image::Luma([37]), shade);
}

/// Concrete caller with a named blending function.
pub fn oracle_aa(dst: &mut Tiny, start: (i32, i32), end: (i32, i32)) {
    drawing::draw_antialiased_line_segment_mut(dst, start, end, image::Luma([37]), shade);
}

fn mark(trace: &mut u32, n: u32) -> u32 {
    *trace = *trace * 10 + n;
    0
}
/// Test argument order.
pub fn ordered(src: &Tiny, trace: &mut u32) -> [image::GrayImage; 1] {
    use image::GenericImage;
    let mut dst = [image::GrayImage::new(src.width, src.height)];
    dst[mark(trace, 1) as usize]
        .copy_from(
            {
                mark(trace, 2);
                src
            },
            mark(trace, 3),
            mark(trace, 4),
        )
        .unwrap();
    mark(trace, 5);
    dst
}
"""

# Appended after translation so only the Rust oracle needs visibility
# into the private helper and the record's fields.
PLOTTER_ORACLE = r"""
/// Check both axes, perform one point write and then draw the entire segment.
pub fn plotter_case(image: &mut crate::Tiny, start: (i32, i32), end: (i32, i32)) -> bool {
    let mut plotter = Plotter { image, transform: |x, y| (y, x), blend: crate::shade };
    let inside = plotter.in_bounds(start.0, start.1);
    plotter.plot(start.0, start.1, image::Luma([37]), 0.25);
    plot_wu_line(plotter, start, end, image::Luma([37]));
    inside
}
"""

ORACLE = r"""
use imageproc::{
    drawing::draw_hollow_polygon, point::Point, oracle_polygon, window_copy, oracle_windows,
    haar::{draw_haar_feature, enumerate_haar_features}, oracle_haar,
    hough::{draw_polar_lines, PolarLine}, oracle_polar, oracle_polar_mut,
    Tiny, Trace, filled_copy, copy_line_segment, copy_polygon, oracle_aa, shade, trace_polygon, trace_fill, trace_outline, checked_copy,
    drawing::{draw_cubic_bezier_curve, draw_cross, draw_hollow_circle, draw_filled_circle, draw_line_segment,
              draw_hollow_rect, draw_filled_rect, draw_hollow_ellipse, draw_filled_ellipse},
    oracle_bezier, oracle_hollow_ellipse, oracle_filled_ellipse,
    rect::Rect,
    oracle_filled_circle, oracle_line, oracle_hollow_rect, oracle_filled_rect,
    image::{GrayImage, Luma},
    oracle_circle, oracle_copy, oracle_cross, ordered,
};
use std::panic::catch_unwind;

use imageproc::oracle_aa_poly;

fn main() {
    use imageproc::drawing::plotter_case;
    assert!(catch_unwind(|| {
        plotter_case(&mut Tiny::sample(3, 3), (i32::MAX, 0), (i32::MAX, 1))
    }).is_err());
    for (w, h) in [(3, 3), (3, 2), (1, 1), (0, 3), (3, 0)] {
        for (start, end) in [
            ((0, 0), (2, 1)), ((2, 1), (0, 0)), ((1, 2), (0, 0)),
            ((2, 0), (1, 2)), ((1, 2), (1, 0)), ((2, 1), (0, 1)),
            ((1, 1), (1, 1)), ((-1, -1), (3, 2)), ((-1, 0), (1, 3)),
            ((-2, 3), (0, 4)), ((2, -1), (0, 2)),
        ] {
            let mut plot = Tiny::sample(w, h);
            let inside = plotter_case(&mut plot, start, end);
            let values = plot.data.map(|p| p.0[0]);
            println!("plot {w} {h} {} {} {} {} {inside} {} {values:?} {:?}",
                     start.0, start.1, end.0, end.1, plot.trace.count, plot.trace.writes);

            let mut actual = Tiny::sample(w, h);
            oracle_aa(&mut actual, start, end);
            let mut direct = Tiny::sample(w, h);
            imageproc::drawing::draw_antialiased_line_segment_mut(
                &mut direct, start, end, Luma([37]), shade
            );
            assert_eq!(actual.data, direct.data);
            assert_eq!(actual.trace.writes, direct.trace.writes);
            let pixels = actual.data.map(|p| p.0[0]);
            let copy = copy_line_segment(&Tiny::sample(w, h), start, end);
            assert_eq!(copy.as_raw(), &pixels[..(w * h) as usize]);
            println!("aa {w} {h} {} {} {} {} {} {pixels:?} {:?}", start.0, start.1, end.0, end.1,
                     actual.trace.count, actual.trace.writes);
        }
        for coords in [
            vec![], vec![(1, 1)], vec![(0, 0), (2, 1)], vec![(2, 1), (2, 1), (2, 1)],
            vec![(0, 0), (2, 1), (0, 2)], vec![(0, 0), (2, 1), (0, 2), (0, 0)],
            vec![(-1, 0), (2, 1), (1, 4), (0, 2)], vec![(8, 5), (9, 4), (8, 4)],
        ] {
            let points: Vec<_> = coords.iter().map(|&(x,y)| Point::new(x,y)).collect();
            // The fill clamps to scanline zero even for height zero.
            // Check actual image bounds as well as our fixed storage.
            let gray = GrayImage::from_vec(w, h, (1..=w*h).map(|x| x as u8).collect()).unwrap();
            let expected = catch_unwind(|| {
                let mut dst = gray.clone();
                imageproc::drawing::draw_antialiased_polygon_mut(&mut dst, &points, Luma([37]), shade);
                dst
            });
            if h == 0 && matches!(coords.as_slice(), [(0, 0), (2, 1), ..]) {
                assert!(expected.is_err());
                assert!(catch_unwind(|| copy_polygon(&Tiny::sample(w, h), &points)).is_err());
                assert!(catch_unwind(|| oracle_aa_poly(&mut Tiny::sample(w, h), &points)).is_err());
                continue;
            }
            let mut actual = Tiny::sample(w, h);
            oracle_aa_poly(&mut actual, &points);
            let mut direct = Tiny::sample(w, h);
            imageproc::drawing::draw_antialiased_polygon_mut(&mut direct, &points, Luma([37]), shade);
            assert_eq!(actual.data, direct.data);
            assert_eq!(actual.trace.writes, direct.trace.writes);
            let pixels = actual.data.map(|p| p.0[0]);
            assert_eq!(&pixels[..(w * h) as usize], expected.unwrap().as_raw());
            let copy = copy_polygon(&Tiny::sample(w, h), &points);
            assert_eq!(copy.as_raw(), &pixels[..(w * h) as usize]);
            print!("aap {w} {h}");
            for (x, y) in coords { print!(" {x} {y}"); }
            println!(" {} {pixels:?} {:?}", actual.trace.count, actual.trace.writes);
        }
    }
    let extreme = [Point::new(0, 0), Point::new(i32::MIN, 0)];
    assert!(catch_unwind(|| oracle_aa_poly(&mut Tiny::sample(3, 3), &extreme)).is_err());
    assert!(catch_unwind(|| copy_polygon(&Tiny::sample(3, 3), &extreme)).is_err());
    for (start, end) in [((0, 0), (i32::MIN, 0)), ((0, i32::MIN), (0, 1)),
                         ((i32::MAX, 0), (i32::MAX, 0))] {
        assert!(catch_unwind(|| oracle_aa(&mut Tiny::sample(3, 3), start, end)).is_err());
        assert!(catch_unwind(|| copy_line_segment(&Tiny::sample(3, 3), start, end)).is_err());
    }
    for (w, h, x, y) in [
        (3, 3, 1, 1),
        (3, 2, 0, 0),
        (2, 3, -1, 2),
        (3, 1, 3, 0),
        (1, 1, 0, 0),
        (0, 3, 1, 1),
        (2, 0, 0, 0),
        (3, 3, 20, -4),
    ] {
        let input = Tiny::sample(w, h);
        let raw: Vec<u8> = (1..=w * h).map(|v| v as u8).collect();
        let gray = GrayImage::from_vec(w, h, raw.clone()).unwrap();
        let expected = draw_cross(&gray, Luma([97]), x, y);
        assert_eq!(oracle_cross(&input, x, y), expected);
        assert_eq!(oracle_copy(&input, 0, 0), gray);
        let mut trace = 0;
        assert_eq!(ordered(&input, &mut trace)[0], gray);
        assert_eq!(trace, 12345);
        for (rx, ry) in [(1, 1), (0, 2), (2, 0), (1, 2), (2, 1), (4, 3), (-1, 2), (2, -1)] {
            let hollow = draw_hollow_ellipse(&gray, (x, y), rx, ry, Luma([97]));
            let filled = draw_filled_ellipse(&gray, (x, y), rx, ry, Luma([97]));
            assert_eq!(oracle_hollow_ellipse(&input, (x, y), rx, ry), hollow);
            assert_eq!(oracle_filled_ellipse(&input, (x, y), rx, ry), filled);
            println!("hollow_ellipse {w} {h} {x} {y} {rx} {ry} {:?}", hollow.as_raw());
            println!("filled_ellipse {w} {h} {x} {y} {rx} {ry} {:?}", filled.as_raw());
        }
        for radius in [-1, 0, 1, 2, 4] {
            let circle = draw_hollow_circle(&gray, (x, y), radius, Luma([97]));
            assert_eq!(oracle_circle(&input, (x, y), radius), circle);
            println!("hollow_circle {w} {h} {x} {y} {radius} {:?}", circle.as_raw());
            let filled = draw_filled_circle(&gray, (x, y), radius, Luma([97]));
            assert_eq!(oracle_filled_circle(&input, (x, y), radius), filled);
            println!("filled_circle {w} {h} {x} {y} {radius} {:?}", filled.as_raw());
        }
        for (rw, rh) in [(1, 1), (2, 3), (5, 4)] {
            let rect = Rect::at(x, y).of_size(rw, rh);
            let hollow = draw_hollow_rect(&gray, rect, Luma([97]));
            let filled = draw_filled_rect(&gray, rect, Luma([97]));
            assert_eq!(oracle_hollow_rect(&input, rect), hollow);
            assert_eq!(oracle_filled_rect(&input, rect), filled);
            println!("hollow_rect {w} {h} {x} {y} {rw} {rh} {:?}", hollow.as_raw());
            println!("filled_rect {w} {h} {x} {y} {rw} {rh} {:?}", filled.as_raw());
        }
        let start = (x as f32, y as f32);
        for (end, a, b) in [
            (start, start, start),
            ((2.0, 2.0), (-2.25, 0.25), (2.5, 1.5)),
            ((-1.0, 1.5), (4.0, 1.0), (0.0, -8.5)),
            ((1.0, -1.0), (f32::NAN, 0.0), (0.0, 1.0)),
        ] {
            let curve = draw_cubic_bezier_curve(&gray, start, end, a, b, Luma([97]));
            assert_eq!(oracle_bezier(&input, start, end, a, b), curve);
            println!("cubic_bezier_curve {w} {h} {x} {y} {} {} {} {} {} {} {:?}",
                     end.0, end.1, a.0, a.1, b.0, b.1, curve.as_raw());
        }
        for end in [start, (-0.25, 2.75), (2.5, -1.0), (1.0, 4.0)] {
            let line = draw_line_segment(&gray, start, end, Luma([97]));
            assert_eq!(oracle_line(&input, start, end), line);
            println!("line_segment {w} {h} {x} {y} {} {} {:?}", end.0, end.1, line.as_raw());
        }
        println!("cross {w} {h} {x} {y} {trace} {:?}", expected.as_raw());
    }
    for (w, h) in [(7, 5), (1, 1), (0, 2), (3, 0)] {
        let raw: Vec<u8> = (1..=w * h).map(|v| v as u8).collect();
        let gray = GrayImage::from_vec(w, h, raw.clone()).unwrap();
        for specs in [
            &[][..], &[(2.0, 0)], &[(1.5, 90)], &[(-1.0, 0)], &[(80.0, 90)],
            &[(f32::NAN, 45)], &[(1.6, 30)], &[(-1.0, 135)], &[(0.0, 0), (0.0, 90)],
            &[(1.0, 0), (2.5, 90), (3.0, 45), (0.0, 90)],
        ] {
            let lines: Vec<_> = specs.iter().map(|&(r, angle_in_degrees)| {
                PolarLine { r, angle_in_degrees }
            }).collect();
            let expected = draw_polar_lines(&gray, &lines, Luma([97]));
            let mut dst = gray.clone();
            oracle_polar_mut(&mut dst, &lines);
            assert_eq!(expected, dst);
            assert_eq!(expected, oracle_polar(&gray, &lines));
            assert_eq!(gray.as_raw(), &raw);
            print!("polar {w} {h}");
            for line in lines {
                print!(" {} {}", line.r.to_bits(), line.angle_in_degrees);
            }
            println!(" {:?}", expected.as_raw());
        }
    }
    let src = Tiny::sample(3, 3);
    let gray = GrayImage::from_vec(3, 3, (1..=9).collect()).unwrap();
    for coords in [
        vec![], vec![(1., 1.), (1., 1.)], vec![(0., 0.), (2., 2.)],
        vec![(0., 0.), (2., 0.), (1., 2.)],
        vec![(0., 0.), (2., 0.), (1., 2.), (0., 0.)],
        vec![(-2.5, 2.), (3., -1.5), (2., 2.), (0., 2.), (0., 0.)],
        vec![(4., 4.), (6., 4.), (6., 6.)],
    ] {
        let points: Vec<Point<f32>> = coords.into_iter().map(|(x, y)| Point::new(x, y)).collect();
        let mut image = gray.clone();
        let expected = draw_hollow_polygon(&mut image, &points, Luma([97]));
        assert_eq!(image, gray);
        assert_eq!(oracle_polygon(&mut src.clone(), &points), expected);
        print!("polygon");
        for p in &points { print!(" {} {}", p.x.to_bits(), p.y.to_bits()); }
        println!(" {:?}", expected.as_raw());
    }
    let one = [Point::new(0., 1.)];
    assert!(catch_unwind(|| draw_hollow_polygon(&mut gray.clone(), &one, Luma([97]))).is_err());
    assert!(catch_unwind(|| oracle_polygon(&mut src.clone(), &one)).is_err());
    let sequence = [0, 2, 1, 0, 1];
    for width in [1, 2, 3, 5, 6, usize::MAX] {
        let expected = window_copy(&src, &sequence, width, Luma([97]));
        assert_eq!(oracle_windows(&src, &sequence, width), expected);
        println!("window {width} {:?}", expected.as_raw());
    }
    assert!(catch_unwind(|| window_copy(&src, &sequence, 0, Luma([97]))).is_err());
    assert!(catch_unwind(|| oracle_windows(&src, &sequence, 0)).is_err());
    let features = enumerate_haar_features(3, 3);
    for (i, &feature) in features.iter().enumerate() {
        let expected = draw_haar_feature(&gray, feature);
        assert_eq!(oracle_haar(&src, feature), expected);
        println!("haar {i} {:?}", expected.as_raw());
    }
    let small = Tiny::sample(1, 1);
    assert!(catch_unwind(|| draw_haar_feature(&small, features[0])).is_err());
    assert!(catch_unwind(|| oracle_haar(&small, features[0])).is_err());
    let empty = Trace { count: 0, writes: [0; 64] };
    for coords in [
        vec![], vec![(1, 1)], vec![(0, 0), (2, 2)],
        vec![(2, 2), (2, 2), (2, 2)],
        vec![(1, 1), (5, 1), (5, 5), (1, 5)],
        vec![(1, 1), (5, 1), (5, 5), (1, 5), (1, 1)],
        vec![(-3, -1), (1, 5), (8, 2)], vec![(8, 8), (8, 9), (9, 8)],
        vec![(0, 0), (2, 4), (4, 0), (4, 5), (0, 5)],
        vec![(0, 2), (4, 2), (1, 2)],
    ] {
        let mut dst = empty;
        let points: Vec<_> = coords.iter().map(|&(x, y)| Point::new(x, y)).collect();
        for (w, h) in [(3, 3), (1, 1), (0, 3)] {
            let src = Tiny::sample(w, h);
            let copy = filled_copy(&src, &points);
            let gray = image::GrayImage::from_fn(w, h, |x, y| src.data[(y * w + x) as usize]);
            assert_eq!(copy, imageproc::drawing::draw_polygon(&gray, &points, Luma([37])));
            print!("copied {w} {h} ");
            for (x, y) in &coords { print!("{x} {y} "); }
            println!("{:?}", copy.as_raw());
        }
        trace_polygon(&mut dst, &points);
        let mut direct = empty;
        imageproc::drawing::draw_polygon_mut(&mut direct, &points, Luma([37]));
        assert_eq!(dst.writes, direct.writes);
        assert_eq!(dst.count, direct.count);
        print!("fill {} ", dst.count);
        for (x, y) in coords { print!("{x} {y} "); }
        println!("{:?}", dst.writes);
    }
    let tall = [Point::new(0, i32::MIN), Point::new(2, i32::MAX)];
    assert!(catch_unwind(|| filled_copy(&Tiny::sample(3, 3), &tall)).is_err());
    assert!(catch_unwind(|| trace_polygon(&mut empty.clone(), &tall)).is_err());
    for (x, y) in [(3, 3), (0, 0), (6, 5), (-2, 2)] {
        for (rx, ry) in [(1, 1), (2, 3), (3, 2), (2, 0), (0, 2), (-1, 2)] {
            let mut outline = empty;
            let mut fill = empty;
            trace_outline(&mut outline, (x, y), rx, ry);
            trace_fill(&mut fill, (x, y), rx, ry);
            println!("trace_hollow {x} {y} {rx} {ry} {} {:?}", outline.count, outline.writes);
            println!("trace_filled {x} {y} {rx} {ry} {} {:?}", fill.count, fill.writes);
        }
    }
    assert!(catch_unwind(|| trace_outline(&mut empty.clone(), (1, 1), 46341, 1)).is_err());
    assert!(catch_unwind(|| trace_fill(&mut empty.clone(), (1, 1), 1, -46340)).is_err());
    let input = Tiny::sample(3, 3);
    for (x, y) in [(1, 0), (0, 1)] {
        assert!(catch_unwind(|| checked_copy(&input, x, y)).is_err());
        assert!(catch_unwind(|| oracle_copy(&input, x, y)).is_err());
    }
    let point = (i32::MAX as f32, 1.0);
    assert!(catch_unwind(|| oracle_bezier(&input, point, point, point, point)).is_err());
    assert!(catch_unwind(|| oracle_line(&input, point, point)).is_err());
    assert!(catch_unwind(|| oracle_hollow_ellipse(&input, (1, 1), 46341, 1)).is_err());
    assert!(catch_unwind(|| oracle_filled_ellipse(&input, (1, 1), 1, -46340)).is_err());
    let wide = Rect::at(0, 0).of_size(u32::MAX, 1);
    assert!(catch_unwind(|| oracle_hollow_rect(&input, wide)).is_err());
    assert!(catch_unwind(|| oracle_filled_rect(&input, wide)).is_err());
    assert!(catch_unwind(|| oracle_filled_circle(&input, (i32::MAX, 1), 1)).is_err());
    assert!(catch_unwind(|| oracle_circle(&input, (i32::MAX, 1), 1)).is_err());
    assert!(catch_unwind(|| oracle_cross(&input, i32::MAX, 1)).is_err());
}
"""

PLOTTER = "drawing__line__Plotter_____I__T__B__"
VIEW = """
fn exchange_axes(x: i32, y: i32) -> (i32, i32) { (y, x) }

impl BaTrait_image_GenericImage<Ext_image__Luma<u8>> for Tiny {
    fn put_pixel(mut dst: Tiny, move x: u32, move y: u32, move p: Ext_image__Luma<u8>) {
        Tiny_put_pixel(mut dst, x, y, p)
    }
}

impl BaTrait_image_GenericImageView<Ext_image__Luma<u8>> for Tiny {
    fn in_bounds(p: Self, move x: u32, move y: u32) -> bool { x < BaTrait_image_GenericImageView.width(p) && y < BaTrait_image_GenericImageView.height(p) }
    fn pixels(p: Self) -> Ext_image__Pixels<Tiny> {
        Ext_image__Pixels<Tiny> { image: p, x: 0u32, y: 0u32, width: p.width, height: p.height }
    }
    fn dimensions(src: Tiny) -> (u32, u32) { (src.width, src.height) }
    fn get_pixel(src: Tiny, move x: u32, move y: u32) -> Ext_image__Luma<u8> {
        assert x < src.width && y < src.height
        Tiny_get_pixel(src, x, y)
    }
    fn height(src: Tiny) -> u32 { src.height }
    fn width(src: Tiny) -> u32 { src.width }
    fn pixel_CHANNEL_COUNT() -> u8 { 1u8 }
    fn pixel_black() -> Ext_image__Luma<u8> { Ext_image__Luma<u8> { field0: [0u8] } }
    fn pixel_blend(mut dst: Ext_image__Luma<u8>, src: Ext_image__Luma<u8>) -> () { dst = src }
    fn pixel_eq(a: Ext_image__Luma<u8>, b: Ext_image__Luma<u8>) -> bool { a.field0[0] == b.field0[0] }
    fn pixel_white() -> Ext_image__Luma<u8> { Ext_image__Luma<u8> { field0: [255u8] } }
    fn unsafe_get_pixel(src: Tiny, move x: u32, move y: u32) -> Ext_image__Luma<u8> {
        BaTrait_image_GenericImageView.get_pixel(src, move x, move y)
    }
}
"""

PIXEL = "Ext_image__Luma<u8>"
ARGS = f"<{PIXEL}, Tiny, u8>"


def sample(width, height):
    pixels = ", ".join(f"{PIXEL} {{ field0: [{i}] }}" for i in range(1, 10))
    return f"Tiny {{ width: {width}, height: {height}, trace: {EMPTY_TRACE}, data: [{pixels}] }}"


DRAWINGS = {
    "hollow_circle": "oracle_circle",
    "filled_circle": "oracle_filled_circle",
    "hollow_ellipse": "oracle_hollow_ellipse",
    "filled_ellipse": "oracle_filled_ellipse",
    "cubic_bezier_curve": "oracle_bezier",
    "line_segment": "oracle_line",
    "hollow_rect": "oracle_hollow_rect",
    "filled_rect": "oracle_filled_rect",
}


EMPTY_TRACE = "Trace { count: 0, writes: [" + ", ".join(["0"] * 64) + "] }"


def provide_drawing_ffi(fixture, prefixes):
    """The MSVC math lowering needs the generated C service at the test root."""
    def wrap(match):
        name, body = match.groups()
        if not name.startswith(prefixes):
            return match.group(0)
        return f'test "{name}" {{\n    provide {{ BaFfi }} {{\n{body}    }}\n}}'
    return re.sub(r'^test "([^"\n]+)" \{\n(.*?)^\}', wrap, fixture, flags=re.M | re.S)


def trace_case(kind, row):
    numbers, data = row.split(" [", 1)
    x, y, rx, ry, count = numbers.split()
    args = f"({x}, {y}), {rx}, {ry}"
    target = f"draw_{kind}_ellipse_mut"
    return f"""
test "writes {kind} {numbers}" {{
    let expected: [u32; 64] = [{data}
    let direct = {EMPTY_TRACE}
    let concrete = {EMPTY_TRACE}
    {target}<{PIXEL}, Trace>(mut direct, {args}, move {PIXEL} {{ field0: [37] }})
    {target}__Trace(mut concrete, {args}, {PIXEL} {{ field0: [37] }})
    assert direct.count == {count} && concrete.count == {count}
    assert direct.writes == expected && concrete.writes == expected
}}
"""


def polar_case(row):
    numbers, data = row.split(" [", 1)
    width, height, *coords = numbers.split()
    lines = ", ".join(
        f"PolarLine {{ r: f32.from_bits({bits}u32), angle_in_degrees: {angle} }}"
        for bits, angle in zip(coords[::2], coords[1::2])
    )
    raw = list(range(1, int(width) * int(height) + 1))
    return f"""
test "polar {numbers}" {{
    let src = Ext_image__ImageBuffer<{PIXEL}, Vec<u8>> {{
        width: {width}, height: {height}, _phantom: (), data: {raw},
        color: Ext_image__metadata__cicp__CicpRgb {{
            primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant
        }}
    }}
    let lines: Vec<PolarLine> = [{lines}]
    let expected: Vec<u8> = [{data}
    let original: Vec<u8> = {raw}
    let direct = src.clone()
    let concrete = src.clone()
    provide {{ BaFfi }} {{
        let out = draw_polar_lines<u8, {PIXEL}>(src, lines, move {PIXEL} {{ field0: [97] }})
        let via = oracle_polar(src, lines)
        assert out.width == {width} && out.height == {height}
        assert out.data == expected && via.data == expected
        draw_polar_lines_mut<u8, {PIXEL}>(mut direct, lines, move {PIXEL} {{ field0: [97] }})
        oracle_polar_mut(mut concrete, lines)
        assert direct.data == expected && concrete.data == expected
        assert src.data == original
    }}
}}
"""


def haar_case(row):
    index, data = row.split(" [", 1)
    return f"""
test "haar {index}" {{
    let src = {sample(3, 3)}
    let features = enumerate_haar_features(3, 3)
    let expected: Vec<u8> = [{data}
    let direct = draw_haar_feature{ARGS}(src, features[{index}])
    let concrete = draw_haar_feature__Tiny(src, features[{index}])
    let via = oracle_haar(src, features[{index}])
    assert direct.width == 3 && direct.height == 3
    assert direct.data == expected && concrete.data == expected && via.data == expected
}}
"""


def copied_case(row):
    numbers, data = row.split("[", 1)
    w, h, *coords = numbers.split()
    points = ", ".join(
        f"Point<i32> {{ x: {x}, y: {y} }}" for x, y in zip(coords[::2], coords[1::2])
    )
    return f"""
test "copied {numbers}" {{
    let src = {sample(w, h)}
    let points: Vec<Point<i32>> = [{points}]
    let expected: Vec<u8> = [{data}
    let direct = draw_polygon{ARGS}(src, points, move {PIXEL} {{ field0: [37] }})
    let concrete = filled_copy(src, points)
    assert direct.width == {w} && direct.height == {h}
    assert concrete.width == {w} && concrete.height == {h}
    assert direct.data == expected && concrete.data == expected
    let original = {sample(w, h)}
    for i in 0..9 {{ assert src.data[i].field0[0] == original.data[i].field0[0] }}
}}
"""


def fill_case(row):
    numbers, data = row.split("[", 1)
    count, *coords = numbers.split()
    points = ", ".join(
        f"Point<i32> {{ x: {x}, y: {y} }}" for x, y in zip(coords[::2], coords[1::2])
    )
    return f"""
test "fill {numbers}" {{
    let points: Vec<Point<i32>> = [{points}]
    let expected: [u32; 64] = [{data}
    let direct = {EMPTY_TRACE}
    let concrete = {EMPTY_TRACE}
    draw_polygon_mut<{PIXEL}, Trace>(mut direct, points, move {PIXEL} {{ field0: [37] }})
    trace_polygon(mut concrete, points)
    assert direct.count == {count} && concrete.count == {count}
    assert direct.writes == expected && concrete.writes == expected
}}
"""


def polygon_case(row):
    numbers, data = row.split("[", 1)
    coords = numbers.split()
    points = ", ".join(
        f"Point<f32> {{ x: f32.from_bits({x}u32), y: f32.from_bits({y}u32) }}"
        for x, y in zip(coords[::2], coords[1::2])
    )
    return f"""
test "polygon {numbers}" {{
    let src = {sample(3, 3)}
    let points: Vec<Point<f32>> = [{points}]
    let expected: Vec<u8> = [{data}
    let direct = draw_hollow_polygon{ARGS}(mut src, points, move {PIXEL} {{ field0: [97] }})
    let concrete = draw_hollow_polygon__Tiny(mut src, points, {PIXEL} {{ field0: [97] }})
    let via = oracle_polygon(mut src, points)
    assert direct.width == 3 && direct.height == 3
    assert direct.data == expected && concrete.data == expected && via.data == expected
    let original = {sample(3, 3)}
    for i in 0..9 {{ assert src.data[i].field0[0] == original.data[i].field0[0] }}
}}
"""


def window_case(row):
    width, data = row.split(" [", 1)
    return f"""
test "window {width}" {{
    let src = {sample(3, 3)}
    let items: Vec<u32> = [0, 2, 1, 0, 1]
    let expected: Vec<u8> = [{data}
    let direct = window_copy{ARGS}(src, items, {width}u64, move {PIXEL} {{ field0: [97] }})
    let via = oracle_windows(src, items, {width}u64)
    assert direct.data == expected && via.data == expected
}}
"""


def plotter_case(row):
    numbers, data, writes = row.split(" [")
    w, h, x, y, u, v, inside, count = numbers.split()
    arguments = f"<{PIXEL}, Tiny>"
    tail = f"move {PIXEL} {{ field0: [37] }}, exchange_axes, shade"
    checks = "\n".join(
        f"    assert dst.data[{i}].field0[0] == {pixel}"
        for i, pixel in enumerate(data.rstrip("]").split(", "))
    )
    return f"""
test "callback record {numbers}" {{
    let dst = {sample(w, h)}
    let expected: [u32; 64] = [{writes}
    assert {PLOTTER}in_bounds{arguments}(dst, {x}, {y}, exchange_axes, shade) == {inside}
    {PLOTTER}plot{arguments}(mut dst, {x}, {y}, move {PIXEL} {{ field0: [37] }}, 0.25, exchange_axes, shade)
    plot_wu_line{arguments}(mut dst, ({x}, {y}), ({u}, {v}), {tail})
    assert dst.trace.count == {count} && dst.trace.writes == expected
{checks}
}}
"""


def aa_case(kind, row):
    numbers, data, writes = row.split(" [")
    w, h, *coords, count = numbers.split()
    setup = ""
    if kind == "aap":
        function, caller, args = "polygon", "oracle_aa_poly", "points"
        points = ", ".join(
            f"Point<i32> {{ x: {x}, y: {y} }}" for x, y in zip(coords[::2], coords[1::2])
        )
        setup = f"let points: Vec<Point<i32>> = [{points}]"
    else:
        function, caller = "line_segment", "oracle_aa"
        x, y, u, v = coords
        args = f"({x}, {y}), ({u}, {v})"
    checks = "\n".join(
        f"    assert {value}.data[{i}].field0[0] == {pixel}"
        for i, pixel in enumerate(data.rstrip("]").split(", "))
        for value in ("direct", "concrete")
    )
    pixels = data.rstrip("]").split(", ")[:int(w) * int(h)]
    return f"""
test "copy antialias {kind} {numbers}" {{
    {setup}
    let src = {sample(w, h)}
    let expected: Vec<u8> = [{", ".join(pixels)}]
    let direct = draw_antialiased_{function}{ARGS}(src, {args}, move {PIXEL} {{ field0: [37] }}, shade)
    let concrete = copy_{function}(src, {args})
    assert direct.width == {w} && direct.height == {h}
    assert concrete.width == {w} && concrete.height == {h}
    assert direct.data == expected && concrete.data == expected
}}
test "antialias {kind} {numbers}" {{
    {setup}
    let expected: [u32; 64] = [{writes}
    let direct = {sample(w, h)}
    let concrete = {sample(w, h)}
    draw_antialiased_{function}_mut<{PIXEL}, Tiny>(mut direct, {args}, move {PIXEL} {{ field0: [37] }}, shade)
    {caller}(mut concrete, {args})
    assert direct.trace.count == {count} && concrete.trace.count == {count}
    assert direct.trace.writes == expected && concrete.trace.writes == expected
{checks}
}}
"""


def drawing_case(line):
    kind, row = line.split(" ", 1)
    if kind == "plot":
        return plotter_case(row)
    if kind in ("aa", "aap"):
        return aa_case(kind, row)
    if kind == "copied":
        return copied_case(row)
    if kind == "fill":
        return fill_case(row)
    if kind == "polygon":
        return polygon_case(row)
    if kind == "window":
        return window_case(row)
    if kind == "haar":
        return haar_case(row)
    if kind == "polar":
        return polar_case(row)
    if kind.startswith("trace_"):
        return trace_case(kind.removeprefix("trace_"), row)
    if kind == "cross":
        return cross_case(row)
    numbers, data = row.split(" [", 1)
    w, h, x, y, *sizes = numbers.split()
    if kind.endswith("circle"):
        args = f"({x}, {y}), {sizes[0]}"
    elif kind.endswith("ellipse"):
        args = f"({x}, {y}), {sizes[0]}, {sizes[1]}"
    elif kind.endswith("rect"):
        args = f"Rect {{ left: {x}, top: {y}, width: {sizes[0]}, height: {sizes[1]} }}"
    else:
        coords = ["f32.from_bits(2143289344u32)" if v == "NaN" else f"{float(v)}f32"
                  for v in [x, y, *sizes]]
        args = ", ".join(f"({a}, {b})" for a, b in zip(coords[::2], coords[1::2]))
    return f"""
test "{kind} {numbers}" {{
    let src = {sample(w, h)}
    let expected: Vec<u8> = [{data}
    let direct = draw_{kind}{ARGS}(src, {args}, move {PIXEL} {{ field0: [97] }})
    let concrete = draw_{kind}__Tiny(src, {args}, {PIXEL} {{ field0: [97] }})
    let via = {DRAWINGS[kind]}(src, {args})
    assert direct.width == {w} && direct.height == {h}
    assert concrete.width == {w} && concrete.height == {h}
    assert direct.data == expected && concrete.data == expected && via.data == expected
}}
"""


def cross_case(row):
    w, h, x, y, trace, data = row.split(" ", 5)
    raw = list(range(1, int(w) * int(h) + 1))
    return f"""
test "draw {w}x{h} at {x} {y}" {{
    let src = {sample(w, h)}
    let expected: Vec<u8> = {data}
    let original: Vec<u8> = {raw}
    let direct = draw_cross{ARGS}(src, move {PIXEL} {{ field0: [97] }}, {x}, {y})
    let concrete = draw_cross__Tiny(src, {PIXEL} {{ field0: [97] }}, {x}, {y})
    let via = oracle_cross(src, {x}, {y})
    assert direct.width == {w} && direct.height == {h}
    assert concrete.width == {w} && concrete.height == {h}
    assert direct.data == expected && concrete.data == expected && via.data == expected
    let copy = checked_copy{ARGS}(src, 0, 0)
    let specialized = oracle_copy(src, 0, 0)
    assert copy.data == original && specialized.data == original
    let trace = 0u32
    let outputs = ordered(src, mut trace)
    assert trace == {trace} && outputs[0].data == original
}}
"""


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and imageproc checkout")
class ImageprocUnitResult(unittest.TestCase):
    def test_direct_and_specialized_unwrap(self):
        checkout = IMAGEPROC.resolve()
        pin = json.loads((ROOT / "benchmarks/sources.json").read_text())["image-rs/imageproc"]
        self.assertEqual(subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=checkout, text=True
        ).strip(), pin)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            shutil.copytree(checkout / "src", root / "src")
            for name in ("Cargo.toml", "README.md", "Cargo.lock"):
                if (checkout / name).exists():
                    shutil.copy(checkout / name, root / name)
            # imageproc uses a semver range. Match the dependency used by
            # the pinned benchmark even when the checkout has no lock file.
            manifest = root / "Cargo.toml"
            manifest.write_text(manifest.read_text().replace('version = "0.25.8"', 'version = "=0.25.9"'))
            with (root / "src/lib.rs").open("a") as f:
                f.write(PROBES)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, manifest, port], check=True, env=env, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f for f in report["functions"] + report["instances"]}
            items = {name: item["todo"] for name, item in functions.items()}
            ffi_drawings = tuple(
                kind for kind in ("hollow_ellipse", "filled_ellipse", "cubic_bezier_curve")
                if any(name.startswith(f"draw_{kind}") and "BaFfi" in item.get("needs", [])
                       for name, item in functions.items())
            )
            ffi_positive_prefixes = tuple(kind + " " for kind in ffi_drawings) + tuple(
                f"writes {kind.split('_')[0]} " for kind in ffi_drawings if kind.endswith("_ellipse"))
            ffi_negative_prefixes = tuple(f"reject {kind} overflow" for kind in ffi_drawings) + tuple(
                f"reject {kind.split('_')[0]} overflow " for kind in ffi_drawings if kind.endswith("_ellipse"))
            for name in ("checked_copy", "draw_cross", "checked_copy__Tiny", "draw_cross__Tiny",
                         "oracle_cross", "oracle_copy", "ordered"):
                self.assertIsNone(items[name], name)

            # Concrete callers must share the generic blanket impl.
            source = (port / "port.blood").read_text()
            self.assertIn("impl BaTrait_drawing_canvas_Canvas<Ext_image__Luma<u8>> for Tiny {", source)
            canvas_impls = re.findall(
                r"^impl.* BaTrait_drawing_canvas_Canvas<.*> for Ext_image__ImageBuffer<", source, re.M
            )
            self.assertEqual(len(canvas_impls), 1)
            self.assertTrue(canvas_impls[0].startswith("impl<"))
            for name in ("draw_polygon__Tiny", "draw_polygon_with__Tiny_L", "draw_antialiased_polygon__Tiny_B",
                         "filled_copy", "copy_polygon", "draw_antialiased_line_segment__Tiny_B", "copy_line_segment",
                         "draw_antialiased_polygon", "draw_antialiased_line_segment", "draw_polygon", "draw_polygon_with",
                         "draw_antialiased_line_segment_mut", "shade", "oracle_aa", "oracle_aa_poly",
                         "draw_antialiased_polygon_mut", "draw_polygon_mut", "draw_polygon_mut__Trace", "draw_polygon_with_mut", "trace_polygon"):
                self.assertIsNone(items[name], (name, items[name]))

            for name in ("draw_hollow_polygon", "draw_hollow_polygon__Tiny", "oracle_polygon",
                         "window_copy", "window_copy__Tiny", "oracle_windows"):
                self.assertIsNone(items[name], items[name])

            for name in ("draw_haar_feature", "draw_haar_feature__Tiny", "oracle_haar"):
                self.assertIsNone(items[name], items[name])

            for name in ("draw_polar_lines", "draw_polar_lines_mut", "draw_polar_line"):
                self.assertIsNone(items[name], name)
                self.assertIsNone(items[name + "__image__Luma_u8_"], name)

            for kind, caller in DRAWINGS.items():
                for name in (f"draw_{kind}", f"draw_{kind}__Tiny", caller):
                    self.assertIsNone(items[name], name)

            for name in ("plot_wu_line", PLOTTER + "in_bounds", PLOTTER + "plot"):
                self.assertIsNone(items[name], (name, items[name]))
            with (root / "src/drawing/line.rs").open("a") as f:
                f.write(PLOTTER_ORACLE)
            with (root / "src/drawing/mod.rs").open("a") as f:
                f.write("\npub use self::line::plotter_case;\n")
            (root / "src/main.rs").write_text(ORACLE)
            rust = subprocess.run(["cargo", "run", "--quiet"], cwd=root, text=True, env=env,
                                  capture_output=True)
            self.assertEqual(rust.returncode, 0, rust.stderr[-2000:])
            self.assertEqual(rust.stderr.count("DimensionMismatch"), 4, rust.stderr[-1500:])
            self.assertIn("attempt to add with overflow", rust.stderr)
            rows = rust.stdout.splitlines()
            self.assertEqual(len(rows), 696)
            positive = "".join(map(drawing_case, rows))
            # Blood also selects tests that depend on impls in the
            # selected file. Keep both suites separate from the witnesses.
            (port / "witnesses.blood").write_text(
                "namespace baport\n" + VIEW + WITNESS + mutable_view(PIXEL, 1, "u8")
            )
            (port / "ok.blood").write_text("namespace baport\n" + provide_drawing_ffi(positive, ffi_positive_prefixes))
            negative = f"""
namespace baport
test "reject overflowing segment extent" {{
    let dst = {sample(3, 3)}
    plot_wu_line<{PIXEL}, Tiny>(mut dst, (2147483647, 0), (2147483647, 1),
        move {PIXEL} {{ field0: [37] }}, exchange_axes, shade)
}}
test "reject generic antialias polygon overflow" {{
    let points: Vec<Point<i32>> = [Point<i32> {{ x: 0, y: 0 }}, Point<i32> {{ x: -2147483648i32, y: 0 }}]
    let result = draw_antialiased_polygon{ARGS}({sample(3, 3)}, points, move {PIXEL} {{ field0: [37] }}, shade)
    assert result.width == 3
}}
test "reject copy antialias polygon overflow" {{
    let points: Vec<Point<i32>> = [Point<i32> {{ x: 0, y: 0 }}, Point<i32> {{ x: -2147483648i32, y: 0 }}]
    let result = copy_polygon({sample(3, 3)}, points)
    assert result.width == 3
}}
test "reject antialias polygon overflow" {{
    let dst = {sample(3, 3)}
    let points: Vec<Point<i32>> = [Point<i32> {{ x: 0, y: 0 }}, Point<i32> {{ x: -2147483648i32, y: 0 }}]
    oracle_aa_poly(mut dst, points)
}}
"""
            for n in (2, 3, 4):
                coords = [(0, 0), (2, 1), (0, 2), (0, 0)][:n]
                points = ", ".join(f"Point<i32> {{ x: {x}, y: {y} }}" for x, y in coords)
                negative += f"""
test "reject generic polygon on empty image {n}" {{
    let points: Vec<Point<i32>> = [{points}]
    let result = draw_antialiased_polygon{ARGS}({sample(3, 0)}, points, move {PIXEL} {{ field0: [37] }}, shade)
    assert result.width == 3
}}
test "reject copied polygon on empty image {n}" {{
    let points: Vec<Point<i32>> = [{points}]
    let result = copy_polygon({sample(3, 0)}, points)
    assert result.width == 3
}}
test "reject antialias polygon on empty image {n}" {{
    let dst = {sample(3, 0)}
    let points: Vec<Point<i32>> = [{points}]
    oracle_aa_poly(mut dst, points)
}}
"""
            for args in ["(0, 0), (-2147483648i32, 0)", "(0, -2147483648i32), (0, 1)",
                         "(2147483647, 0), (2147483647, 0)"]:
                negative += f"""
test "reject copy antialias overflow {args}" {{
    let result = copy_line_segment({sample(3, 3)}, {args})
    assert result.width == 3
}}
test "reject antialias overflow {args}" {{
    let dst = {sample(3, 3)}
    oracle_aa(mut dst, {args})
}}
"""
            for call in (f"checked_copy{ARGS}", "oracle_copy"):
                for x, y in [(1, 0), (0, 1)]:
                    negative += f"""
test "reject {call} {x} {y}" {{
    let result = {call}({sample(3, 3)}, {x}, {y})
    assert result.width == 3
}}
"""
            for suffix, move in [(ARGS, "move "), ("__Tiny", "")]:
                negative += f"""
test "reject singleton polygon {suffix}" {{
    let src = {sample(3, 3)}
    let points: Vec<Point<f32>> = [Point<f32> {{ x: 0.0f32, y: 1.0f32 }}]
    let out = draw_hollow_polygon{suffix}(mut src, points, {move}{PIXEL} {{ field0: [97] }})
    assert out.width == 3
}}
test "reject zero window {suffix}" {{
    let items: Vec<u32> = [0, 2, 1, 0, 1]
    let out = window_copy{suffix}({sample(3, 3)}, items, 0, {move}{PIXEL} {{ field0: [97] }})
    assert out.width == 3
}}
"""
            for call, color in [(f"draw_polygon{ARGS}", f", move {PIXEL} {{ field0: [37] }}"), ("filled_copy", "")]:
                negative += f"""
test "reject copied polygon overflow {call}" {{
    let points: Vec<Point<i32>> = [Point<i32> {{ x: 0, y: -2147483648 }}, Point<i32> {{ x: 2, y: 2147483647 }}]
    let out = {call}({sample(3, 3)}, points{color})
    assert out.width == 3
}}
"""
            for call, color in [(f"draw_polygon_mut<{PIXEL}, Trace>", f", move {PIXEL} {{ field0: [37] }}"),
                                ("trace_polygon", "")]:
                negative += f"""
test "reject polygon overflow {call}" {{
    let dst = {EMPTY_TRACE}
    let points: Vec<Point<i32>> = [Point<i32> {{ x: 0, y: -2147483648 }}, Point<i32> {{ x: 2, y: 2147483647 }}]
    {call}(mut dst, points{color})
}}
"""
            for call in (f"draw_haar_feature{ARGS}", "oracle_haar"):
                negative += f"""
test "reject haar {call}" {{
    let features = enumerate_haar_features(3, 3)
    let out = {call}({sample(1, 1)}, features[0])
    assert out.width == 1
}}
"""
            for kind, args in [("hollow", "46341, 1"), ("filled", "1, -46340")]:
                for suffix, mode in [(f"<{PIXEL}, Trace>", "move "), ("__Trace", "")]:
                    negative += f"""
test "reject {kind} overflow {suffix}" {{
    let dst = {EMPTY_TRACE}
    draw_{kind}_ellipse_mut{suffix}(mut dst, (1, 1), {args}, {mode}{PIXEL} {{ field0: [37] }})
}}
"""
            overflow = {
                "hollow_ellipse": "(1, 1), 46341, 1",
                "filled_ellipse": "(1, 1), 1, -46340",
                "cubic_bezier_curve": ", ".join(["(2147483648.0f32, 1.0f32)"] * 4),
                "filled_circle": "(2147483647, 1), 1",
                "line_segment": "(2147483648.0f32, 1.0f32), (2147483648.0f32, 1.0f32)",
                "hollow_rect": "Rect { left: 0, top: 0, width: 4294967295, height: 1 }",
                "filled_rect": "Rect { left: 0, top: 0, width: 4294967295, height: 1 }",
            }
            for kind, args in overflow.items():
                negative += f"""
test "reject {kind} overflow" {{
    let result = {DRAWINGS[kind]}({sample(3, 3)}, {args})
    assert result.width == 3
}}
"""
            negative += f"""
test "reject circle overflow" {{
    let result = oracle_circle({sample(3, 3)}, (2147483647, 1), 1)
    assert result.width == 3
}}
test "reject overflow" {{
    let result = oracle_cross({sample(3, 3)}, 2147483647, 1)
    assert result.width == 3
}}
"""
            (port / "negative.blood").write_text(provide_drawing_ffi(negative, ffi_negative_prefixes))
            checked = subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check"],
                                     cwd=port, env=env, text=True, capture_output=True)
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])
            copies = sum(line.startswith(("aa ", "aap ")) for line in rows)
            self.assertEqual(copies, 92)
            for name, rc, passed, failed in [("ok", 0, len(rows) + copies, 0), ("negative", 1, 0, 46)]:
                run = subprocess.run(["blood", "test", name + ".blood", "--engine", "native",
                                      "--db", root / name], cwd=port, env=env, text=True,
                                     capture_output=True)
                output = run.stdout + run.stderr
                self.assertEqual(run.returncode, rc, output[-3000:])
                self.assertIn(f"executed={passed + failed} passed={passed} failed={failed} "
                              "skipped=0 refused=0", output)
            # Require the trap to come from the unwrap itself, even if a
            # different bounds check in the same function would also fail.
            lines = (port / "port.blood").read_text().splitlines()
            overflow_traps = re.findall(r"integer_overflow in [^ ]*?\.(\w+)(?:#[^ ]+)? at port.blood:(\d+)", output)
            self.assertCountEqual([name for name, _ in overflow_traps],
                                  ["draw_polygon_with_mut"] * 4
                                  + ["drawing__line__BresenhamLineIter_next"] * 3)
            polygon = [line for name, line in overflow_traps if name == "draw_polygon_with_mut"]
            self.assertEqual(polygon[0], polygon[1])
            steps = {line for name, line in overflow_traps if name != "draw_polygon_with_mut"}
            self.assertEqual([lines[int(line) - 1].strip() for line in steps], ["this.x += baOperand43"])
            for test, name in (("cubic_bezier_curve", "draw_cubic_bezier_curve__Tiny"),
                               ("filled_circle", "draw_filled_circle__Tiny"),
                               ("line_segment", "draw_line_segment__Tiny")):
                # The named native test invokes exactly this generated caller.
                # Require its own overflow at the verified iterator site, even
                # on Windows where the backtrace only contains PE offsets.
                self.assertRegex(output, r"baport\.reject " + test
                                 + r" overflow [^\n]*\n\s+fail cases=1: blood trap: integer_overflow in [^\n]*\.drawing__line__BresenhamLineIter_next at port\.blood:")
                if os.name != "nt":
                    self.assertRegex(output, r"BresenhamLineIter_next \(\w+\)\n\s+#1 \S*\." + name + " ")
            traps = re.findall(r"assertion_failed in [^ ]*?\.(\w+)(?:#[^ ]+)? at port.blood:(\d+)", output)
            self.assertCountEqual([name for name, _ in traps],
                                  ["BaTrait_drawing_canvas_Canvas_for_Ext_image__ImageBuffer_I_Pixel_Vec"] * 6
                                  + ["plot_wu_line", "draw_antialiased_polygon", "draw_antialiased_polygon__Tiny_B"]
                                  + ["draw_antialiased_line_segment__Tiny_B"] * 3
                                  + ["Tiny_put_pixel"] * 3
                                  + ["draw_antialiased_line_segment_mut"] * 4
                                  + ["checked_copy"] * 2 + ["checked_copy__Tiny"] * 2 + ["draw_cross__Tiny", "draw_hollow_circle__Tiny",
                                   "draw_hollow_ellipse__Tiny", "draw_filled_ellipse__Tiny",
                                   "draw_hollow_polygon", "draw_hollow_polygon__Tiny",
                                   "window_copy", "window_copy__Tiny",
                                   "draw_haar_feature", "draw_haar_feature__Tiny",
                                   "draw_hollow_ellipse_mut", "draw_filled_ellipse_mut",
                                   "draw_hollow_ellipse_mut__Trace", "draw_filled_ellipse_mut__Trace",
                                   "rect__Rect_right", "rect__Rect_right"])
            for name, lineno in traps:
                if name.startswith("window_copy"):
                    self.assertEqual(lines[int(lineno) - 1].strip(), "assert baWidth > 0")
                if name.startswith("checked_copy"):
                    self.assertEqual(lines[int(lineno) - 1].strip(), "assert baSucceeded")


if __name__ == "__main__":
    unittest.main()
