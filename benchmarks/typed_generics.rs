//! Generate Blood tests from the pinned Rust crates' return values.
//! Prepare the private helpers as in docs/status.md.
mod find_byte {
    include!("find_byte.rs");
}
mod maybe_static_original {
    include!("log_sources.rs");
}
mod pnm_snapshot_original {
    include!("pnm_snapshot_sources.rs");
}
mod animation_original {
    include!("animation_sources.rs");
}
mod jpeg_color_original {
    include!("jpeg_color_sources.rs");
}
mod cow_json_original {
    include!("cow_json_sources.rs");
}
mod avif_color_original {
    include!("avif_color_sources.rs");
}
mod gif_frame_original {
    include!("gif_frame_sources.rs");
}

use imageproc::{corners::Corner, point::Point};
use itertools::EitherOrBoth::{self, Both, Left, Right};
use libm::support::Round;

mod hexparse;
#[path = "hill_cipher.rs"]
mod hill_extract;
mod typed_external;
mod typed_merged;
mod typed_witness;
mod typed_missing;
mod missing_image_thumbnail;
mod size_hint;
use size_hint::SizeHint;

#[derive(Copy)]
struct CloneContainerProbe {
    data: [u8; 6],
    cloned: u32,
}

impl Clone for CloneContainerProbe {
    fn clone(&self) -> Self {
        let mut data = self.data;
        for value in &mut data {
            *value = value.wrapping_add(1);
        }
        Self {
            data,
            cloned: self.cloned + 1,
        }
    }

    fn clone_from(&mut self, source: &Self) {
        *self = source.clone();
    }
}

impl core::ops::Deref for CloneContainerProbe {
    type Target = [u8];

    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

fn print_image_clone_witnesses() {
    println!("impl BaTrait_std_clone_Clone for [u8; 12] {{");
    println!("    fn clone_op(arg0: Self) -> Self {{ arg0 }}");
    println!("    fn clone_from(mut arg0: Self, arg1: Self) -> () {{ arg0 = arg1 }}");
    println!("}}");
}

fn print_clone_container_probe() {
    println!("@derive(Copy)\npub struct CloneContainerProbe {{ data: [u8; 6], cloned: u32 }}");
    println!("impl BaTrait_std_clone_Clone for CloneContainerProbe {{");
    println!("    fn clone_op(arg0: Self) -> Self {{");
    println!("        let data = arg0.data");
    for index in 0..6 {
        println!("        data[{index}] = data[{index}] + 1");
    }
    println!("        CloneContainerProbe {{ data: data, cloned: arg0.cloned + 1 }}");
    println!("    }}");
    println!("    fn clone_from(mut arg0: Self, arg1: Self) -> () {{");
    println!("        let copied = BaTrait_std_clone_Clone.clone_op(arg1)");
    println!("        arg0.data = copied.data");
    println!("        arg0.cloned = copied.cloned");
    println!("    }}");
    println!("}}");
}

#[derive(Clone, Copy)]
struct CanvasProbe {
    data: [u8; 16],
}

impl imageproc::image::GenericImageView for CanvasProbe {
    type Pixel = imageproc::image::Luma<u8>;

    fn dimensions(&self) -> (u32, u32) {
        (4, 4)
    }

    fn get_pixel(&self, x: u32, y: u32) -> Self::Pixel {
        imageproc::image::Luma([self.data[(y * 4 + x) as usize]])
    }
}

impl imageproc::image::GenericImage for CanvasProbe {
    fn get_pixel_mut(&mut self, _x: u32, _y: u32) -> &mut Self::Pixel {
        unimplemented!()
    }

    fn put_pixel(&mut self, x: u32, y: u32, pixel: Self::Pixel) {
        self.data[(y * 4 + x) as usize] = pixel.0[0];
    }

    fn blend_pixel(&mut self, _x: u32, _y: u32, _pixel: Self::Pixel) {
        unimplemented!()
    }
}

fn print_canvas_probe() {
    use imageproc::definitions::{HasBlack, HasWhite};
    use imageproc::image::Luma;

    // The Blood probe represents a Luma<u8> pixel by its single channel.
    let black = Luma::<u8>::black().0[0];
    let white = Luma::<u8>::white().0[0];
    println!("@derive(Copy)\npub struct CanvasProbe {{ data: [u8; 16] }}");
    println!("impl BaTrait_definitions_HasBlack for u8 {{ fn black() -> u8 {{ {black}u8 }} }}");
    println!("impl BaTrait_definitions_HasWhite for u8 {{ fn white() -> u8 {{ {white}u8 }} }}");
    println!("impl BaTrait_image_GenericImageView<u8> for CanvasProbe {{");
    println!("    fn pixels(p: Self) -> Ext_image__Pixels<CanvasProbe> {{");
    println!("        Ext_image__Pixels<CanvasProbe> {{ image: p, x: 0u32, y: 0u32, width: 4u32, height: 4u32 }}");
    println!("    }}");
    println!("    fn in_bounds(p: Self, move x: u32, move y: u32) -> bool {{ x < 4 && y < 4 }}");
    println!("    fn pixel_CHANNEL_COUNT() -> u8 {{ 1u8 }}");
    println!("    fn dimensions(arg0: Self) -> (u32, u32) {{ (4, 4) }}");
    println!("    fn width(arg0: Self) -> u32 {{ 4 }}");
    println!("    fn height(arg0: Self) -> u32 {{ 4 }}");
    for method in ["get_pixel", "unsafe_get_pixel"] {
        println!("    fn {method}(arg0: Self, move arg1: u32, move arg2: u32) -> u8 {{");
        println!("        let at: u64 = ((arg2 * 4) + arg1).to_u64()");
        println!("        arg0.data[at]");
        println!("    }}");
    }
    println!("    fn pixel_black() -> u8 {{ {black}u8 }}");
    println!("    fn pixel_eq(arg0: u8, arg1: u8) -> bool {{ arg0 == arg1 }}");
    println!("    fn pixel_white() -> u8 {{ {white}u8 }}");
    println!("    fn pixel_blend(mut arg0: u8, arg1: u8) -> () {{ arg0 = arg1 }}");
    println!("}}");
    println!("impl BaTrait_image_GenericImage<u8> for CanvasProbe {{");
    println!("    fn put_pixel(mut arg0: Self, move x: u32, move y: u32, move pixel: u8) -> () {{");
    println!("        let at: u64 = ((y * 4) + x).to_u64()");
    println!("        arg0.data[at] = pixel");
    println!("    }}\n}}");
    println!("impl BaTrait_drawing_canvas_Canvas<u8> for CanvasProbe {{");
    println!("    fn get_pixel(arg0: Self, move x: u32, move y: u32) -> u8 {{ BaTrait_image_GenericImageView.get_pixel(arg0, move x, move y) }}");
    println!("    fn dimensions(arg0: Self) -> (u32, u32) {{ (4, 4) }}");
    println!("    fn width(arg0: Self) -> u32 {{ 4 }}");
    println!("    fn height(arg0: Self) -> u32 {{ 4 }}");
    println!("    fn draw_pixel(mut arg0: Self, move x: u32, move y: u32, move pixel: u8) -> () {{");
    println!("        let at: u64 = ((y * 4) + x).to_u64()");
    println!("        arg0.data[at] = pixel");
    println!("    }}\n}}");
}

fn canvas_projection_snapshots() {
    use imageproc::drawing::{Blend, Canvas};

    print_canvas_probe();
    for (case, (x, y)) in [(0u32, 0u32), (3, 2), (1, 3)].into_iter().enumerate() {
        let data = core::array::from_fn(|i| (i * 7 + case) as u8);
        let probe = CanvasProbe { data };
        let direct = Canvas::get_pixel(&probe, x, y).0[0];
        let blended = Canvas::get_pixel(&Blend(probe), x, y).0[0];
        println!("test \"canvas pixel projection {case}\" {{");
        println!("    let p = CanvasProbe {{ data: {data:?} }}");
        let direct_dimensions = imageproc::image::GenericImageView::dimensions(&probe);
        let blend_dimensions = Canvas::dimensions(&Blend(probe));
        println!("    let dim{case} = I_dimensions<u8, CanvasProbe>(p)");
        println!(
            "    assert dim{case}.0 == {} && dim{case}.1 == {}",
            direct_dimensions.0, direct_dimensions.1
        );
        println!("    let bd{case} = drawing__canvas__Blend_I__dimensions<u8, CanvasProbe>(Blend<CanvasProbe> {{ field0: p }})");
        println!(
            "    assert bd{case}.0 == {} && bd{case}.1 == {}",
            blend_dimensions.0, blend_dimensions.1
        );
        println!("    assert I_get_pixel<u8, CanvasProbe>(p, {x}, {y}) == {direct}");
        println!(
            "    assert drawing__canvas__Blend_I__get_pixel<u8, CanvasProbe>(Blend<CanvasProbe> {{ field0: p }}, {x}, {y}) == {blended}"
        );
        let mut direct_mut = probe;
        Canvas::draw_pixel(&mut direct_mut, x, y, imageproc::image::Luma([240]));
        let mut blend_mut = imageproc::drawing::Blend(probe);
        Canvas::draw_pixel(&mut blend_mut, x, y, imageproc::image::Luma([230]));
        let at = (y * 4 + x) as usize;
        println!("    I_draw_pixel<u8, CanvasProbe>(mut p, {x}, {y}, move 240)");
        println!("    assert p.data[{at}] == {}", direct_mut.data[at]);
        println!("    let bp{case} = Blend<CanvasProbe> {{ field0: p }}");
        println!("    drawing__canvas__Blend_I__draw_pixel<u8, CanvasProbe>(mut bp{case}, {x}, {y}, move 230)");
        println!("    assert bp{case}.field0.data[{at}] == {}", blend_mut.0.data[at]);
        println!("}}");
    }


    println!("test \"canvas draw_pixel generic operations\" {{");
    for (case, (x, y, color)) in [(0u32, 1u32, 250u8), (3, 2, 17), (2, 3, 0)].into_iter().enumerate() {
        let data = core::array::from_fn(|i| (i * 11 + 3) as u8);
        let mut direct = CanvasProbe { data };
        Canvas::draw_pixel(&mut direct, x, y, imageproc::image::Luma([color]));
        println!("    let dp{case} = CanvasProbe {{ data: {data:?} }}");
        println!("    I_draw_pixel<u8, CanvasProbe>(mut dp{case}, {x}, {y}, {color})");
        println!("    assert dp{case}.data == {:?}", direct.data);
        let mut wrapped = Blend(CanvasProbe { data });
        Canvas::draw_pixel(&mut wrapped, x, y, imageproc::image::Luma([color]));
        println!("    let bp{case} = CanvasProbe {{ data: {data:?} }}");
        println!("    let bb{case} = Blend<CanvasProbe> {{ field0: bp{case} }}");
        println!("    drawing__canvas__Blend_I__draw_pixel<u8, CanvasProbe>(mut bb{case}, {x}, {y}, {color})");
        println!("    assert bb{case}.field0.data == {:?}", wrapped.0.data);
    }
    println!("}}");

    println!("test \"haar draw feature mut direct generic\" {{");
    let data = core::array::from_fn(|i| (i * 5 + 1) as u8);
    let mut probe = CanvasProbe { data };
    let feature = imageproc::haar::enumerate_haar_features(4, 4).remove(0);
    imageproc::haar::draw_haar_feature_mut(&mut probe, feature);
    println!("    let hp = CanvasProbe {{ data: {data:?} }}");
    println!("    let hb = haar__Size_T__new<Pixels>(1, 1)");
    println!("    let hf = HaarFeature {{ sign: .Positive, feature_type: HaarFeatureType.TwoRegionHorizontal, block_size: hb, left: 0, top: 0 }}");
    println!("    draw_haar_feature_mut<u8, CanvasProbe>(mut hp, hf)");
    println!("    assert hp.data == {:?}", probe.data);
    println!("}}");

    fn draw_ray_original<I>(image: &mut I, theta: f32, color: I::Pixel)
    where
        I: imageproc::image::GenericImage,
    {
        use std::cmp;

        let (width, height) = image.dimensions();
        let scale = cmp::max(width, height) as f32 / 2f32;
        let start_x = (width / 2) as f32;
        let start_y = (height / 2) as f32;
        let start = (start_x, start_y);
        let x_step = -scale * theta.sin();
        let y_step = scale * theta.cos();
        let end = (start_x + x_step, start_y + y_step);

        imageproc::drawing::draw_line_segment_mut(image, start, end, color);
    }

    fn draw_star_original<I>(image: &mut I, hist: &[f32], signed: bool)
    where
        I: imageproc::image::GenericImage<Pixel = imageproc::image::Luma<u8>>,
    {
        use imageproc::definitions::Clamp;

        let orientations = hist.len() as f32;
        for bucket in 0..hist.len() {
            if signed {
                let dir = (2f32 * std::f32::consts::PI * bucket as f32) / orientations;
                let intensity = Clamp::clamp(hist[bucket]);
                draw_ray_original(image, dir, imageproc::image::Luma([intensity]));
            } else {
                let dir = (std::f32::consts::PI * bucket as f32) / orientations;
                let intensity = Clamp::clamp(hist[bucket]);
                draw_ray_original(image, dir, imageproc::image::Luma([intensity]));
                draw_ray_original(image, dir + std::f32::consts::PI, imageproc::image::Luma([intensity]));
            }
        }
    }

    let f32lit = |x: f32| format!("{:?}f32", x);
    println!("test \"hog draw ray mut direct generic\" {{");
    for (case, theta, color) in [(0usize, 0.0f32, 250u8), (1, 0.7853982, 17), (2, -1.2, 0)] {
        let data = [0u8; 16];
        let mut oracle = CanvasProbe { data };
        draw_ray_original(&mut oracle, theta, imageproc::image::Luma([color]));
        println!("    let rp{case} = CanvasProbe {{ data: {data:?} }}");
        println!("    provide {{ BaFfi }} {{ draw_ray_mut<u8, CanvasProbe>(mut rp{case}, {}, {color}) }}", f32lit(theta));
        println!("    assert rp{case}.data == {:?}", oracle.data);
    }
    println!("}}");

    println!("@derive(Copy)\npub struct StarProbe {{ data: [u8; 16] }}");
    println!("impl BaTrait_image_GenericImageView<Ext_image__Luma<u8>> for StarProbe {{");
    println!("    fn pixels(p: Self) -> Ext_image__Pixels<StarProbe> {{");
    println!("        Ext_image__Pixels<StarProbe> {{ image: p, x: 0u32, y: 0u32, width: 4u32, height: 4u32 }}");
    println!("    }}");
    println!("    fn in_bounds(p: Self, move x: u32, move y: u32) -> bool {{ x < 4 && y < 4 }}");
    println!("    fn pixel_CHANNEL_COUNT() -> u8 {{ 1u8 }}");
    println!("    fn dimensions(arg0: Self) -> (u32, u32) {{ (4, 4) }}");
    println!("    fn width(arg0: Self) -> u32 {{ 4 }}");
    println!("    fn height(arg0: Self) -> u32 {{ 4 }}");
    for method in ["get_pixel", "unsafe_get_pixel"] {
        println!("    fn {method}(arg0: Self, move x: u32, move y: u32) -> Ext_image__Luma<u8> {{ let at: u64 = ((y * 4) + x).to_u64()\n        Ext_image__Luma<u8> {{ field0: [arg0.data[at]] }} }}");
    }
    println!("    fn pixel_black() -> Ext_image__Luma<u8> {{ Ext_image__Luma<u8> {{ field0: [0u8] }} }}");
    println!("    fn pixel_eq(arg0: Ext_image__Luma<u8>, arg1: Ext_image__Luma<u8>) -> bool {{ arg0.field0[0] == arg1.field0[0] }}");
    println!("    fn pixel_white() -> Ext_image__Luma<u8> {{ Ext_image__Luma<u8> {{ field0: [255u8] }} }}");
    println!("    fn pixel_blend(mut arg0: Ext_image__Luma<u8>, other: Ext_image__Luma<u8>) -> () {{ arg0 = other }}");
    println!("}}");
    println!("impl BaTrait_drawing_canvas_Canvas<Ext_image__Luma<u8>> for StarProbe {{");
    println!("    fn get_pixel(arg0: Self, move x: u32, move y: u32) -> Ext_image__Luma<u8> {{ BaTrait_image_GenericImageView.get_pixel(arg0, move x, move y) }}");
    println!("    fn dimensions(arg0: Self) -> (u32, u32) {{ (4, 4) }}");
    println!("    fn width(arg0: Self) -> u32 {{ 4 }}");
    println!("    fn height(arg0: Self) -> u32 {{ 4 }}");
    println!("    fn draw_pixel(mut arg0: Self, move x: u32, move y: u32, move pixel: Ext_image__Luma<u8>) -> () {{ let at: u64 = ((y * 4) + x).to_u64()\n        arg0.data[at] = pixel.field0[0] }}");
    println!("}}");
    println!("test \"hog draw star mut direct generic\" {{");
    for (case, hist, signed) in [
        (0usize, [0.0f32, 0.5, 1.0, 0.75], true),
        (1, [1.0, -1.0, 2.0, 0.25], false),
    ] {
        let data = [0u8; 16];
        let mut oracle = CanvasProbe { data };
        draw_star_original(&mut oracle, &hist, signed);
        let hist_text = hist.iter().map(|x| f32lit(*x)).collect::<Vec<_>>().join(", ");
        println!("    let sp{case} = StarProbe {{ data: {data:?} }}");
        println!("    provide {{ BaFfi }} {{ draw_star_mut<StarProbe>(mut sp{case}, [{hist_text}], {signed}) }}");
        println!("    assert sp{case}.data == {:?}", oracle.data);
    }
    println!("}}");
}

fn generic_operator_snapshots() {
    use imageproc::image::{Luma, Rgb, Rgba};
    use imageproc::integral_image::ArrayData;

    println!("test \"imageproc generic operator impls\" {{");
    for (a, b) in [(1u32, 2u32), (17, 5), (900, 76)] {
        let la = Luma([a]);
        let lb = Luma([b]);
        let ra = Rgb([a, a + 1, a + 2]);
        let rb = Rgb([b, b + 1, b + 2]);
        let aa = Rgba([a, a + 1, a + 2, a + 3]);
        let ab = Rgba([b, b + 1, b + 2, b + 3]);
        let pa = imageproc::point::Point::new(a as i32, (a + 4) as i32);
        let pb = imageproc::point::Point::new(b as i32, (b + 3) as i32);
        let add = pa + pb;
        let sub = pa - pb;
        let mut assign = pa;
        assign += pb;
        let mut sub_assign = pa;
        sub_assign -= pb;
        println!("    assert image__Luma_T__add<u32>([{}], [{}]) == [{}]", a, b, <Luma<u32> as ArrayData>::add(la.0, lb.0)[0]);
        println!("    assert image__Luma_T__sub<u32>([{}], [{}]) == [{}]", a + 1000, b, <Luma<u32> as ArrayData>::sub([a + 1000], lb.0)[0]);
        println!(
            "    assert image__Rgb_T__add<u32>([{}, {}, {}], [{}, {}, {}]) == [{}, {}, {}]",
            a, a + 1, a + 2, b, b + 1, b + 2, <Rgb<u32> as ArrayData>::add(ra.0, rb.0)[0], <Rgb<u32> as ArrayData>::add(ra.0, rb.0)[1], <Rgb<u32> as ArrayData>::add(ra.0, rb.0)[2]
        );
        println!(
            "    assert image__Rgb_T__sub<u32>([{}, {}, {}], [{}, {}, {}]) == [{}, {}, {}]",
            a + 1000, a + 1001, a + 1002, b, b + 1, b + 2,
            <Rgb<u32> as ArrayData>::sub([a + 1000, a + 1001, a + 1002], rb.0)[0], <Rgb<u32> as ArrayData>::sub([a + 1000, a + 1001, a + 1002], rb.0)[1], <Rgb<u32> as ArrayData>::sub([a + 1000, a + 1001, a + 1002], rb.0)[2]
        );
        println!(
            "    assert image__Rgba_T__add<u32>([{}, {}, {}, {}], [{}, {}, {}, {}]) == [{}, {}, {}, {}]",
            a, a + 1, a + 2, a + 3, b, b + 1, b + 2, b + 3,
            <Rgba<u32> as ArrayData>::add(aa.0, ab.0)[0], <Rgba<u32> as ArrayData>::add(aa.0, ab.0)[1], <Rgba<u32> as ArrayData>::add(aa.0, ab.0)[2], <Rgba<u32> as ArrayData>::add(aa.0, ab.0)[3]
        );
        println!(
            "    assert image__Rgba_T__sub<u32>([{}, {}, {}, {}], [{}, {}, {}, {}]) == [{}, {}, {}, {}]",
            a + 1000, a + 1001, a + 1002, a + 1003, b, b + 1, b + 2, b + 3,
            <Rgba<u32> as ArrayData>::sub([a + 1000, a + 1001, a + 1002, a + 1003], ab.0)[0], <Rgba<u32> as ArrayData>::sub([a + 1000, a + 1001, a + 1002, a + 1003], ab.0)[1], <Rgba<u32> as ArrayData>::sub([a + 1000, a + 1001, a + 1002, a + 1003], ab.0)[2], <Rgba<u32> as ArrayData>::sub([a + 1000, a + 1001, a + 1002, a + 1003], ab.0)[3]
        );
        for (prefix, function) in [
            ("po", "point__Point_T__add<i32>"),
            ("special", "point__Point_T__add__i32"),
        ] {
            println!(
                "    let {prefix}{a}_{b} = {function}(Point<i32> {{ x: {}, y: {} }}, Point<i32> {{ x: {}, y: {} }})",
                pa.x, pa.y, pb.x, pb.y
            );
            println!("    assert {prefix}{a}_{b}.x == {} && {prefix}{a}_{b}.y == {}", add.x, add.y);
        }
        println!(
            "    let ps{a}_{b} = point__Point_T__sub<i32>(Point<i32> {{ x: {}, y: {} }}, Point<i32> {{ x: {}, y: {} }})",
            pa.x, pa.y, pb.x, pb.y
        );
        println!("    assert ps{a}_{b}.x == {} && ps{a}_{b}.y == {}", sub.x, sub.y);
        println!(
            "    let pa{a}_{b} = Point<i32> {{ x: {}, y: {} }}\n    point__Point_T__add_assign<i32>(mut pa{a}_{b}, Point<i32> {{ x: {}, y: {} }})",
            pa.x, pa.y, pb.x, pb.y
        );
        println!("    assert pa{a}_{b}.x == {} && pa{a}_{b}.y == {}", assign.x, assign.y);
        println!(
            "    let pu{a}_{b} = Point<i32> {{ x: {}, y: {} }}\n    point__Point_T__sub_assign<i32>(mut pu{a}_{b}, Point<i32> {{ x: {}, y: {} }})",
            pa.x, pa.y, pb.x, pb.y
        );
        println!("    assert pu{a}_{b}.x == {} && pu{a}_{b}.y == {}", sub_assign.x, sub_assign.y);
    }
    println!("}}");
    println!("test \"imageproc generic drawing impls\" {{");
    for (case, x, y) in [(0usize, 1i32, 1i32), (1, 2, 2)] {
        let mut probe = CanvasProbe { data: [0; 16] };
        imageproc::drawing::draw_cross_mut(&mut probe, imageproc::image::Luma([9]), x, y);
        println!("    let dc{case} = CanvasProbe {{ data: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] }}");
        println!("    draw_cross_mut<u8, CanvasProbe>(mut dc{case}, 9u8, {x}, {y})");
        println!("    assert dc{case}.data == {:?}", probe.data);
    }
    for (case, center, radius) in [(0usize, (2i32, 2i32), 1i32), (1, (1, 1), 2)] {
        let mut probe = CanvasProbe { data: [0; 16] };
        imageproc::drawing::draw_hollow_circle_mut(&mut probe, center, radius, imageproc::image::Luma([7]));
        println!("    let hc{case} = CanvasProbe {{ data: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] }}");
        println!("    draw_hollow_circle_mut<u8, CanvasProbe>(mut hc{case}, ({}, {}), {}, 7u8)", center.0, center.1, radius);
        println!("    assert hc{case}.data == {:?}", probe.data);
    }
    let f32lit = |x: f32| format!("{:?}f32", x);
    for (case, start, end) in [
        (0usize, (0.0f32, 0.0f32), (3.0f32, 3.0f32)),
        (1, (-1.0, 1.0), (4.0, 2.0)),
    ] {
        let mut probe = CanvasProbe { data: [0; 16] };
        imageproc::drawing::draw_line_segment_mut(&mut probe, start, end, imageproc::image::Luma([9]));
        println!("    let ls{case} = CanvasProbe {{ data: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] }}");
        println!(
            "    draw_line_segment_mut<u8, CanvasProbe>(mut ls{case}, ({}, {}), ({}, {}), 9u8)",
            f32lit(start.0), f32lit(start.1), f32lit(end.0), f32lit(end.1)
        );
        println!("    assert ls{case}.data == {:?}", probe.data);
    }
    for (case, center, radius) in [(0usize, (2i32, 2i32), 2i32), (1, (1, 1), 3)] {
        let mut probe = CanvasProbe { data: [0; 16] };
        imageproc::drawing::draw_filled_circle_mut(&mut probe, center, radius, imageproc::image::Luma([6]));
        println!("    let fc{case} = CanvasProbe {{ data: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] }}");
        println!("    draw_filled_circle_mut<u8, CanvasProbe>(mut fc{case}, ({}, {}), {}, 6u8)", center.0, center.1, radius);
        println!("    assert fc{case}.data == {:?}", probe.data);
    }
    for (case, rect) in [
        (0usize, imageproc::rect::Rect::at(0, 0).of_size(3, 3)),
        (1, imageproc::rect::Rect::at(-1, 1).of_size(4, 3)),
    ] {
        let mut probe = CanvasProbe { data: [0; 16] };
        imageproc::drawing::draw_hollow_rect_mut(&mut probe, rect, imageproc::image::Luma([5]));
        println!("    let hr{case} = CanvasProbe {{ data: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] }}");
        println!(
            "    draw_hollow_rect_mut<u8, CanvasProbe>(mut hr{case}, Rect {{ left: {}, top: {}, width: {}, height: {} }}, 5u8)",
            rect.left(), rect.top(), rect.width(), rect.height()
        );
        println!("    assert hr{case}.data == {:?}", probe.data);
    }
    for (case, start, end, control_a, control_b) in [
        (0usize, (0.0f32, 0.0f32), (3.0f32, 0.0f32), (1.0f32, 2.0f32), (2.0f32, 2.0f32)),
        (1, (0.0, 3.0), (3.0, 3.0), (1.0, 0.0), (2.0, 0.0)),
    ] {
        let mut probe = CanvasProbe { data: [0; 16] };
        imageproc::drawing::draw_cubic_bezier_curve_mut(&mut probe, start, end, control_a, control_b, imageproc::image::Luma([8]));
        println!("    let cb{case} = CanvasProbe {{ data: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] }}");
        println!(
            "    draw_cubic_bezier_curve_mut<u8, CanvasProbe>(mut cb{case}, ({}, {}), ({}, {}), ({}, {}), ({}, {}), 8u8)",
            f32lit(start.0), f32lit(start.1), f32lit(end.0), f32lit(end.1),
            f32lit(control_a.0), f32lit(control_a.1), f32lit(control_b.0), f32lit(control_b.1)
        );
        println!("    assert cb{case}.data == {:?}", probe.data);
    }
    println!("}}");
}

fn rect_tryfrom_runtime_tests() {
    use imageproc::kernel::Kernel;
    use imageproc::rect::{Rect, Region};

    println!("test \"rectangle conversion boundaries\" {{");
    for (case, x, y, width, height) in [
        (0usize, 0i32, 0i32, 1u32, 1u32),
        (1, -4, 2, 5, 7),
        (2, 3, -3, 8, 1),
        (3, 0, 0, i32::MAX as u32, 2),
        (4, 0, 0, 2, i32::MAX as u32),
        (5, i32::MAX - 1, i32::MAX - 1, 1, 1),
    ] {
        let rect = Rect::at(x, y).of_size(width, height);
        println!("    let r{case} = Rect {{ left: {x}, top: {y}, width: {width}, height: {height} }}");
        println!(
            "    assert rect__Rect_bottom(r{case}) == {} && rect__Rect_right(r{case}) == {}",
            rect.bottom(),
            rect.right()
        );
        for (px, py) in [(x, y), (rect.right(), rect.bottom()), (x - 1, y - 1)] {
            let int_contains = <Rect as Region<i32>>::contains(&rect, px, py);
            let float_contains = <Rect as Region<f32>>::contains(&rect, px as f32 + 0.25, py as f32 + 0.25);
            println!(
                "    assert rect__Rect_contains(r{case}, {px}, {py}) == {int_contains}"
            );
            println!(
                "    assert rect__Rect_contains_2(r{case}, {:.2}f32, {:.2}f32) == {float_contains}",
                px as f32 + 0.25,
                py as f32 + 0.25
            );
        }
    }
    println!("}}");

    println!("test \"rectangle intersections\" {{");
    for (case, first, second) in [
        (0usize, (0i32, 0i32, 5u32, 5u32), (1i32, 1i32, 3u32, 3u32)),
        (1, (0, 0, 5, 5), (-2, 2, 4, 8)),
        (2, (0, 0, 5, 5), (10, 10, 3, 3)),
        (3, (-4, -4, 4, 4), (-2, -3, 5, 2)),
        (4, (0, 0, i32::MAX as u32, 2), (5, 0, 7, 1)),
    ] {
        let a = Rect::at(first.0, first.1).of_size(first.2, first.3);
        let b = Rect::at(second.0, second.1).of_size(second.2, second.3);
        println!(
            "    let ia{case} = Rect {{ left: {}, top: {}, width: {}, height: {} }}",
            first.0, first.1, first.2, first.3
        );
        println!(
            "    let ib{case} = Rect {{ left: {}, top: {}, width: {}, height: {} }}",
            second.0, second.1, second.2, second.3
        );
        match a.intersect(b) {
            Some(hit) => {
                println!("    match rect__Rect_intersect(ia{case}, ib{case}) {{");
                println!("        .Some(hit) => assert hit.left == {} && hit.top == {} && hit.width == {} && hit.height == {}", hit.left(), hit.top(), hit.width(), hit.height());
                println!("        .None => assert false");
                println!("    }}");
            }
            None => println!("    assert rect__Rect_intersect(ia{case}, ib{case}).is_none()"),
        }
    }
    println!("}}");

    println!("test \"kernel conversion indexing\" {{");
    for (case, data, width, height, x, y) in [
        (0usize, vec![3i32, 4, 5, 6, 7, 8], 3u32, 2u32, 2u32, 1u32),
        (1, vec![-1, 0, 1, 2], 2, 2, 0, 1),
        (2, vec![9, 8, 7, 6, 5, 4, 3, 2, 1, 0, -1, -2], 4, 3, 3, 2),
    ] {
        let kernel = Kernel::new(&data, width, height);
        println!("    let kd{case}: [i32] = {data:?}");
        println!("    let k{case} = kernel__Kernel__a__K__new<i32>(kd{case}, {width}, {height})");
        println!(
            "    assert kernel__Kernel__a__K__get<i32>(k{case}, {x}, {y}) == {}",
            kernel.get(x, y)
        );
    }
    println!("}}");

    println!("test \"filled rectangle conversion clipping\" {{");
    for (case, x, y, width, height, color) in [
        (0usize, 1i32, 1i32, 2u32, 2u32, 9u8),
        (1, -1, 0, 3, 2, 7),
        (2, 3, 3, 4, 4, 5),
        (3, -3, -3, 2, 2, 4),
    ] {
        let rect = Rect::at(x, y).of_size(width, height);
        let mut probe = CanvasProbe { data: [0; 16] };
        imageproc::drawing::draw_filled_rect_mut(
            &mut probe,
            rect,
            imageproc::image::Luma([color]),
        );
        println!("    let fc{case} = CanvasProbe {{ data: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] }}");
        println!(
            "    draw_filled_rect_mut<u8, CanvasProbe>(mut fc{case}, Rect {{ left: {x}, top: {y}, width: {width}, height: {height} }}, {color}u8)"
        );
        println!("    assert fc{case}.data == {:?}", probe.data);
    }
    println!("}}");
}

fn rect_tryfrom_panic_tests() {
    use imageproc::rect::{Rect, Region};
    use std::panic::{catch_unwind, AssertUnwindSafe};

    let overflowing_width = i32::MAX as u32 + 1;
    let overflowing_height = i32::MAX as u32 + 1;
    let right_rect = Rect::at(0, 0).of_size(overflowing_width, 1);
    let bottom_rect = Rect::at(0, 0).of_size(1, overflowing_height);
    assert!(catch_unwind(|| right_rect.right()).is_err());
    assert!(catch_unwind(|| bottom_rect.bottom()).is_err());
    assert!(catch_unwind(|| right_rect.intersect(bottom_rect)).is_err());
    assert!(catch_unwind(|| <Rect as Region<i32>>::contains(&right_rect, 0, 0)).is_err());
    assert!(catch_unwind(|| <Rect as Region<f32>>::contains(&right_rect, 0.0, 0.0)).is_err());
    let overflowing_addition = Rect::at(i32::MAX, i32::MAX).of_size(1, 1);
    assert!(catch_unwind(|| overflowing_addition.right()).is_err());
    assert!(catch_unwind(|| overflowing_addition.bottom()).is_err());
    assert!(catch_unwind(|| overflowing_addition.intersect(overflowing_addition)).is_err());
    assert!(catch_unwind(|| <Rect as Region<i32>>::contains(
        &overflowing_addition,
        i32::MAX,
        i32::MAX
    ))
    .is_err());
    assert!(catch_unwind(|| <Rect as Region<f32>>::contains(
        &overflowing_addition,
        f32::MAX,
        f32::MAX
    ))
    .is_err());
    assert!(catch_unwind(AssertUnwindSafe(|| {
        let mut probe = CanvasProbe { data: [0; 16] };
        imageproc::drawing::draw_filled_rect_mut(
            &mut probe,
            right_rect,
            imageproc::image::Luma([9]),
        );
    }))
    .is_err());
    assert!(catch_unwind(AssertUnwindSafe(|| {
        let mut probe = CanvasProbe { data: [0; 16] };
        imageproc::drawing::draw_filled_rect_mut(
            &mut probe,
            overflowing_addition,
            imageproc::image::Luma([9]),
        );
    }))
    .is_err());

    print_canvas_probe();
    println!("test \"rect right conversion panic\" {{");
    println!("    let r = Rect {{ left: 0, top: 0, width: {overflowing_width}, height: 1 }}");
    println!("    assert rect__Rect_right(r) >= 0");
    println!("}}");
    println!("test \"rect bottom conversion panic\" {{");
    println!("    let r = Rect {{ left: 0, top: 0, width: 1, height: {overflowing_height} }}");
    println!("    assert rect__Rect_bottom(r) >= 0");
    println!("}}");
    println!("test \"rect intersect conversion panic\" {{");
    println!("    let a = Rect {{ left: 0, top: 0, width: {overflowing_width}, height: 1 }}");
    println!("    let b = Rect {{ left: 0, top: 0, width: 1, height: {overflowing_height} }}");
    println!("    assert rect__Rect_intersect(a, b).is_none()");
    println!("}}");
    println!("test \"rect contains conversion panic\" {{");
    println!("    let r = Rect {{ left: 0, top: 0, width: {overflowing_width}, height: 1 }}");
    println!("    assert rect__Rect_contains(r, 0, 0)");
    println!("}}");
    println!("test \"rect right addition overflow panic\" {{");
    println!("    let r = Rect {{ left: 2147483647, top: 2147483647, width: 1, height: 1 }}");
    println!("    assert rect__Rect_right(r) >= 0");
    println!("}}");
    println!("test \"rect bottom addition overflow panic\" {{");
    println!("    let r = Rect {{ left: 2147483647, top: 2147483647, width: 1, height: 1 }}");
    println!("    assert rect__Rect_bottom(r) >= 0");
    println!("}}");
    println!("test \"rect intersect addition overflow panic\" {{");
    println!("    let r = Rect {{ left: 2147483647, top: 2147483647, width: 1, height: 1 }}");
    println!("    assert rect__Rect_intersect(r, r).is_none()");
    println!("}}");
    println!("test \"rect contains addition overflow panic\" {{");
    println!("    let r = Rect {{ left: 2147483647, top: 2147483647, width: 1, height: 1 }}");
    println!("    assert rect__Rect_contains(r, 2147483647, 2147483647)");
    println!("}}");
    println!("test \"rect float contains addition overflow panic\" {{");
    println!("    let r = Rect {{ left: 2147483647, top: 2147483647, width: 1, height: 1 }}");
    println!("    assert rect__Rect_contains_2(r, 3.4028235e38, 3.4028235e38)");
    println!("}}");
    println!("test \"filled rect addition overflow panic\" {{");
    println!("    let c = CanvasProbe {{ data: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] }}");
    println!("    draw_filled_rect_mut<u8, CanvasProbe>(mut c, Rect {{ left: 2147483647, top: 2147483647, width: 1, height: 1 }}, 9u8)");
    println!("}}");
    println!("test \"rect float contains conversion panic\" {{");
    println!("    let r = Rect {{ left: 0, top: 0, width: {overflowing_width}, height: 1 }}");
    println!("    assert rect__Rect_contains_2(r, 0.0, 0.0)");
    println!("}}");
    println!("test \"filled rect conversion panic\" {{");
    println!("    let c = CanvasProbe {{ data: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] }}");
    println!("    draw_filled_rect_mut<u8, CanvasProbe>(mut c, Rect {{ left: 0, top: 0, width: {overflowing_width}, height: 1 }}, 9u8)");
    println!("}}");
}

fn cons_tuple_projection_snapshots() {
    let this = &mut ConsTuplesFn;
    {
        let input: ((u32, u32), u32) = ((1, 2), 3);
        let expected = <ConsTuplesFn as MapSpecialCaseFn<((u32, u32), u32)>>::call(this, input);
        println!("test \"cons tuple projection 3\" {{");
        println!("    let input: ((u32, u32), u32) = ((1, 2), 3)");
        println!("    let out = cons_tuples_impl__ConsTuplesFn_call<u32, u32, u32>(mut ConsTuplesFn {{ }}, input)");
        println!("    assert out.0 == {}", expected.0);
        println!("    assert out.1 == {}", expected.1);
        println!("    assert out.2 == {}", expected.2);
        println!("}}");
    }
    {
        let input: ((u32, u32, u32), u32) = ((1, 2, 3), 4);
        let expected = <ConsTuplesFn as MapSpecialCaseFn<((u32, u32, u32), u32)>>::call(this, input);
        println!("test \"cons tuple projection 4\" {{");
        println!("    let input: ((u32, u32, u32), u32) = ((1, 2, 3), 4)");
        println!("    let out = cons_tuples_impl__ConsTuplesFn_call_2<u32, u32, u32, u32>(mut ConsTuplesFn {{ }}, input)");
        println!("    assert out.0 == {}", expected.0);
        println!("    assert out.1 == {}", expected.1);
        println!("    assert out.2 == {}", expected.2);
        println!("    assert out.3 == {}", expected.3);
        println!("}}");
    }
    {
        let input: ((u32, u32, u32, u32), u32) = ((1, 2, 3, 4), 5);
        let expected = <ConsTuplesFn as MapSpecialCaseFn<((u32, u32, u32, u32), u32)>>::call(this, input);
        println!("test \"cons tuple projection 5\" {{");
        println!("    let input: ((u32, u32, u32, u32), u32) = ((1, 2, 3, 4), 5)");
        println!("    let out = cons_tuples_impl__ConsTuplesFn_call_3<u32, u32, u32, u32, u32>(mut ConsTuplesFn {{ }}, input)");
        println!("    assert out.0 == {}", expected.0);
        println!("    assert out.1 == {}", expected.1);
        println!("    assert out.2 == {}", expected.2);
        println!("    assert out.3 == {}", expected.3);
        println!("    assert out.4 == {}", expected.4);
        println!("}}");
    }
    {
        let input: ((u32, u32, u32, u32, u32), u32) = ((1, 2, 3, 4, 5), 6);
        let expected = <ConsTuplesFn as MapSpecialCaseFn<((u32, u32, u32, u32, u32), u32)>>::call(this, input);
        println!("test \"cons tuple projection 6\" {{");
        println!("    let input: ((u32, u32, u32, u32, u32), u32) = ((1, 2, 3, 4, 5), 6)");
        println!("    let out = cons_tuples_impl__ConsTuplesFn_call_4<u32, u32, u32, u32, u32, u32>(mut ConsTuplesFn {{ }}, input)");
        println!("    assert out.0 == {}", expected.0);
        println!("    assert out.1 == {}", expected.1);
        println!("    assert out.2 == {}", expected.2);
        println!("    assert out.3 == {}", expected.3);
        println!("    assert out.4 == {}", expected.4);
        println!("    assert out.5 == {}", expected.5);
        println!("}}");
    }
    {
        let input: ((u32, u32, u32, u32, u32, u32), u32) = ((1, 2, 3, 4, 5, 6), 7);
        let expected = <ConsTuplesFn as MapSpecialCaseFn<((u32, u32, u32, u32, u32, u32), u32)>>::call(this, input);
        println!("test \"cons tuple projection 7\" {{");
        println!("    let input: ((u32, u32, u32, u32, u32, u32), u32) = ((1, 2, 3, 4, 5, 6), 7)");
        println!("    let out = cons_tuples_impl__ConsTuplesFn_call_5<u32, u32, u32, u32, u32, u32, u32>(mut ConsTuplesFn {{ }}, input)");
        println!("    assert out.0 == {}", expected.0);
        println!("    assert out.1 == {}", expected.1);
        println!("    assert out.2 == {}", expected.2);
        println!("    assert out.3 == {}", expected.3);
        println!("    assert out.4 == {}", expected.4);
        println!("    assert out.5 == {}", expected.5);
        println!("    assert out.6 == {}", expected.6);
        println!("}}");
    }
    {
        let input: ((u32, u32, u32, u32, u32, u32, u32), u32) = ((1, 2, 3, 4, 5, 6, 7), 8);
        let expected = <ConsTuplesFn as MapSpecialCaseFn<((u32, u32, u32, u32, u32, u32, u32), u32)>>::call(this, input);
        println!("test \"cons tuple projection 8\" {{");
        println!("    let input: ((u32, u32, u32, u32, u32, u32, u32), u32) = ((1, 2, 3, 4, 5, 6, 7), 8)");
        println!("    let out = cons_tuples_impl__ConsTuplesFn_call_6<u32, u32, u32, u32, u32, u32, u32, u32>(mut ConsTuplesFn {{ }}, input)");
        println!("    assert out.0 == {}", expected.0);
        println!("    assert out.1 == {}", expected.1);
        println!("    assert out.2 == {}", expected.2);
        println!("    assert out.3 == {}", expected.3);
        println!("    assert out.4 == {}", expected.4);
        println!("    assert out.5 == {}", expected.5);
        println!("    assert out.6 == {}", expected.6);
        println!("    assert out.7 == {}", expected.7);
        println!("}}");
    }
    {
        let input: ((u32, u32, u32, u32, u32, u32, u32, u32), u32) = ((1, 2, 3, 4, 5, 6, 7, 8), 9);
        let expected = <ConsTuplesFn as MapSpecialCaseFn<((u32, u32, u32, u32, u32, u32, u32, u32), u32)>>::call(this, input);
        println!("test \"cons tuple projection 9\" {{");
        println!("    let input: ((u32, u32, u32, u32, u32, u32, u32, u32), u32) = ((1, 2, 3, 4, 5, 6, 7, 8), 9)");
        println!("    let out = cons_tuples_impl__ConsTuplesFn_call_7<u32, u32, u32, u32, u32, u32, u32, u32, u32>(mut ConsTuplesFn {{ }}, input)");
        println!("    assert out.0 == {}", expected.0);
        println!("    assert out.1 == {}", expected.1);
        println!("    assert out.2 == {}", expected.2);
        println!("    assert out.3 == {}", expected.3);
        println!("    assert out.4 == {}", expected.4);
        println!("    assert out.5 == {}", expected.5);
        println!("    assert out.6 == {}", expected.6);
        println!("    assert out.7 == {}", expected.7);
        println!("    assert out.8 == {}", expected.8);
        println!("}}");
    }
    {
        let input: ((u32, u32, u32, u32, u32, u32, u32, u32, u32), u32) = ((1, 2, 3, 4, 5, 6, 7, 8, 9), 10);
        let expected = <ConsTuplesFn as MapSpecialCaseFn<((u32, u32, u32, u32, u32, u32, u32, u32, u32), u32)>>::call(this, input);
        println!("test \"cons tuple projection 10\" {{");
        println!("    let input: ((u32, u32, u32, u32, u32, u32, u32, u32, u32), u32) = ((1, 2, 3, 4, 5, 6, 7, 8, 9), 10)");
        println!("    let out = cons_tuples_impl__ConsTuplesFn_call_8<u32, u32, u32, u32, u32, u32, u32, u32, u32, u32>(mut ConsTuplesFn {{ }}, input)");
        println!("    assert out.0 == {}", expected.0);
        println!("    assert out.1 == {}", expected.1);
        println!("    assert out.2 == {}", expected.2);
        println!("    assert out.3 == {}", expected.3);
        println!("    assert out.4 == {}", expected.4);
        println!("    assert out.5 == {}", expected.5);
        println!("    assert out.6 == {}", expected.6);
        println!("    assert out.7 == {}", expected.7);
        println!("    assert out.8 == {}", expected.8);
        println!("    assert out.9 == {}", expected.9);
        println!("}}");
    }
    {
        let input: ((u32, u32, u32, u32, u32, u32, u32, u32, u32, u32), u32) = ((1, 2, 3, 4, 5, 6, 7, 8, 9, 10), 11);
        let expected = <ConsTuplesFn as MapSpecialCaseFn<((u32, u32, u32, u32, u32, u32, u32, u32, u32, u32), u32)>>::call(this, input);
        println!("test \"cons tuple projection 11\" {{");
        println!("    let input: ((u32, u32, u32, u32, u32, u32, u32, u32, u32, u32), u32) = ((1, 2, 3, 4, 5, 6, 7, 8, 9, 10), 11)");
        println!("    let out = cons_tuples_impl__ConsTuplesFn_call_9<u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32>(mut ConsTuplesFn {{ }}, input)");
        println!("    assert out.0 == {}", expected.0);
        println!("    assert out.1 == {}", expected.1);
        println!("    assert out.2 == {}", expected.2);
        println!("    assert out.3 == {}", expected.3);
        println!("    assert out.4 == {}", expected.4);
        println!("    assert out.5 == {}", expected.5);
        println!("    assert out.6 == {}", expected.6);
        println!("    assert out.7 == {}", expected.7);
        println!("    assert out.8 == {}", expected.8);
        println!("    assert out.9 == {}", expected.9);
        println!("    assert out.10 == {}", expected.10);
        println!("}}");
    }
    {
        let input: ((u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32), u32) = ((1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11), 12);
        let expected = <ConsTuplesFn as MapSpecialCaseFn<((u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32), u32)>>::call(this, input);
        println!("test \"cons tuple projection 12\" {{");
        println!("    let input: ((u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32), u32) = ((1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11), 12)");
        println!("    let out = cons_tuples_impl__ConsTuplesFn_call_10<u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32>(mut ConsTuplesFn {{ }}, input)");
        println!("    assert out.0 == {}", expected.0);
        println!("    assert out.1 == {}", expected.1);
        println!("    assert out.2 == {}", expected.2);
        println!("    assert out.3 == {}", expected.3);
        println!("    assert out.4 == {}", expected.4);
        println!("    assert out.5 == {}", expected.5);
        println!("    assert out.6 == {}", expected.6);
        println!("    assert out.7 == {}", expected.7);
        println!("    assert out.8 == {}", expected.8);
        println!("    assert out.9 == {}", expected.9);
        println!("    assert out.10 == {}", expected.10);
        println!("    assert out.11 == {}", expected.11);
        println!("}}");
    }
}

fn check_index(call: &str, expected: Option<usize>) {
    match expected {
        Some(n) => println!("    assert match {call} {{ .Some(v) => v == {n}, .None => false }}"),
        None => println!("    assert {call}.is_none()"),
    }
}

fn size_hints() {
    fn literal((lower, upper): SizeHint) -> String {
        format!("({lower}, Option<u64>.{upper:?})")
    }
    let cases = [
        (0, None),
        (0, Some(0)),
        (1, Some(3)),
        (4, None),
        (usize::MAX, Some(usize::MAX)),
    ];
    for (i, left) in cases.into_iter().enumerate() {
        println!("test \"Size hint {i}\" {{");
        println!("    let a: (u64, Option<u64>) = {}", literal(left));
        for (j, right) in cases.into_iter().enumerate() {
            println!("    let b{j}: (u64, Option<u64>) = {}", literal(right));
            for (k, (name, expected)) in [
                ("add", size_hint::add(left, right)),
                ("mul", size_hint::mul(left, right)),
                ("min_2", size_hint::min(left, right)),
                ("max_2", size_hint::max(left, right)),
                (
                    "merge_join__MergeFuncLR_F__std__cmp__Ordering__size_hint<i32, i32, i32>",
                    merge_hint_1(left, right),
                ),
                (
                    "merge_join__MergeFuncLR_F__bool__size_hint<i32, i32, i32>",
                    merge_hint_2(left, right),
                ),
                ("F_size_hint<i32, i32>", merge_hint_3(left, right)),
                (
                    "merge_join__MergeLte_size_hint<i32>",
                    merge_hint_4(left, right),
                ),
                ("add_scalar", size_hint::add_scalar(left, right.0)),
                ("sub_scalar", size_hint::sub_scalar(left, right.0)),
            ]
            .into_iter()
            .enumerate()
            {
                let arg = if name.ends_with("_scalar") {
                    format!("b{j}.0")
                } else {
                    format!("b{j}")
                };
                let result = format!("hint{j}_{k}");
                println!("    let {result} = {name}(a, {arg})");
                println!("    assert {result}.0 == {}", expected.0);
                check_index(&format!("{result}.1"), expected.1);
            }
        }
        println!("}}");
    }
}

mod marker {
    include!("marker.rs");

    pub fn compare() {
        let marker = MapSpecialCaseFnInto::<i32>(PhantomData).clone();
        let PhantomData = marker.0;
        println!("test \"Cloned conversion marker\" {{");
        println!("    let marker = MapSpecialCaseFnInto<i32> {{ field0: () }}");
        println!("    assert adaptors__map__MapSpecialCaseFnInto_U__clone(marker).field0 == ()");
        println!("}}");
    }
}

fn either_or_both() {
    println!("impl BaTrait_std_default_Default for i32 {{ fn default() -> i32 {{ 0 }} }}");
    println!("impl BaTrait_std_default_Default for u32 {{ fn default() -> u32 {{ 0u32 }} }}");
    marker::compare();
    size_hints();
    itertools_repeatn_owned_take();
    itertools_key_refs();
    itertools_projection_snapshots();
    let cases: [EitherOrBoth<i32, u32>; 3] = [Left(-7), Right(42), Both(1, 2)];
    let prefix = "either_or_both__EitherOrBoth_A__B__";
    for (i, item) in cases.into_iter().enumerate() {
        let variant = match item {
            Left(x) => format!("Left {{ field0: {x} }}"),
            Right(y) => format!("Right {{ field0: {y} }}"),
            Both(x, y) => format!("Both {{ field0: {x}, field1: {y} }}"),
        };
        println!("test \"EitherOrBoth {i}\" {{");
        println!("    let v: EitherOrBoth<i32, u32> = EitherOrBoth<i32, u32>.{variant}");
        println!("    assert {prefix}is_left(v) == {}", item.is_left());
        println!("    assert {prefix}is_right(v) == {}", item.is_right());
        for (method, result) in [
            ("left", item.left().map(i64::from)),
            ("right", item.right().map(i64::from)),
            ("just_left", item.just_left().map(i64::from)),
            ("just_right", item.just_right().map(i64::from)),
        ] {
            match result {
                Some(expected) => {
                    println!("    assert {prefix}{method}(v).unwrap_or(0) == {expected}")
                }
                None => println!("    assert {prefix}{method}(v).is_none()"),
            }
        }
        if let Some((left, right)) = item.both() {
            println!("    let pair = {prefix}both(v).unwrap_or((0, 0))");
            println!("    assert pair.0 == {left} && pair.1 == {right}");
        } else {
            println!("    assert {prefix}both(v).is_none()");
        }
        let (left, right) = item.or(-99, 99);
        println!("    let selected = {prefix}or(v, -99, 99)");
        println!("    assert selected.0 == {left} && selected.1 == {right}");
        let (default_left, default_right) = item.or_default();
        println!("    let defaulted = {prefix}or_default(v)");
        println!("    assert defaulted.0 == {default_left} && defaulted.1 == {default_right}");
        let flipped = match item.flip() {
            Left(x) => format!(".Left(a) => a == {x}"),
            Right(y) => format!(".Right(b) => b == {y}"),
            Both(x, y) => format!(".Both {{ field0: a, field1: b }} => a == {x} && b == {y}"),
        };
        println!("    assert match {prefix}flip(v) {{ {flipped}, _ => false }}");
        let mapped_left = item.map_left(|x| i64::from(x) * 3 - 2);
        let left_check = match mapped_left {
            Left(x) => format!(".Left(a) => a == {x}"),
            Right(y) => format!(".Right(b) => b == {y}"),
            Both(x, y) => format!(".Both {{ field0: a, field1: b }} => a == {x} && b == {y}"),
        };
        println!("    assert match either_or_both__EitherOrBoth_A__B__map_left<i32, u32, i64>(v, {{ (move x: i32) -> i64 => x.to_i64() * 3 - 2 }}) {{ {left_check}, _ => false }}");
        let mapped_right = item.map_right(|y| i64::from(y) + 7);
        let right_check = match mapped_right {
            Left(x) => format!(".Left(a) => a == {x}"),
            Right(y) => format!(".Right(b) => b == {y}"),
            Both(x, y) => format!(".Both {{ field0: a, field1: b }} => a == {x} && b == {y}"),
        };
        println!("    assert match either_or_both__EitherOrBoth_A__B__map_right<i32, u32, i64>(v, {{ (move y: u32) -> i64 => y.to_i64() + 7 }}) {{ {right_check}, _ => false }}");
        let mapped_any = item.map_any(|x| i64::from(x) - 10, |y| u64::from(y) + 20);
        let any_check = match mapped_any {
            Left(x) => format!(".Left(a) => a == {x}"),
            Right(y) => format!(".Right(b) => b == {y}"),
            Both(x, y) => format!(".Both {{ field0: a, field1: b }} => a == {x} && b == {y}"),
        };
        println!("    assert match either_or_both__EitherOrBoth_A__B__map_any<i32, u32, i64, u64>(v, {{ (move x: i32) -> i64 => x.to_i64() - 10 }}, {{ (move y: u32) -> u64 => y.to_u64() + 20 }}) {{ {any_check}, _ => false }}");
        let chained_left = item.left_and_then(|x| if x < 0 { Left(i64::from(x) * 2) } else { Both(i64::from(x) + 1, 9) });
        let chain_left_check = match chained_left {
            Left(x) => format!(".Left(a) => a == {x}"),
            Right(y) => format!(".Right(b) => b == {y}"),
            Both(x, y) => format!(".Both {{ field0: a, field1: b }} => a == {x} && b == {y}"),
        };
        println!("    assert match either_or_both__EitherOrBoth_A__B__left_and_then<i32, u32, i64>(v, {{ (move x: i32) -> EitherOrBoth<i64, u32> => if x < 0 {{ EitherOrBoth<i64, u32>.Left {{ field0: x.to_i64() * 2 }} }} else {{ EitherOrBoth<i64, u32>.Both {{ field0: x.to_i64() + 1, field1: 9u32 }} }} }}) {{ {chain_left_check}, _ => false }}");
        let chained_right = item.right_and_then(|y| if y % 2 == 0 { Right(u64::from(y) / 2) } else { Both(-4, u64::from(y) + 1) });
        let chain_right_check = match chained_right {
            Left(x) => format!(".Left(a) => a == {x}"),
            Right(y) => format!(".Right(b) => b == {y}"),
            Both(x, y) => format!(".Both {{ field0: a, field1: b }} => a == {x} && b == {y}"),
        };
        println!("    assert match either_or_both__EitherOrBoth_A__B__right_and_then<i32, u32, u64>(v, {{ (move y: u32) -> EitherOrBoth<i32, u64> => if y % 2 == 0 {{ EitherOrBoth<i32, u64>.Right {{ field0: y.to_u64() / 2 }} }} else {{ EitherOrBoth<i32, u64>.Both {{ field0: -4, field1: y.to_u64() + 1 }} }} }}) {{ {chain_right_check}, _ => false }}");
        let (or_left, or_right) = item.or_else(|| -17, || 19u32);
        println!("    let generated = either_or_both__EitherOrBoth_A__B__or_else<i32, u32>(v, {{ () -> i32 => -17 }}, {{ () -> u32 => 19u32 }})");
        println!("    assert generated.0 == {or_left} && generated.1 == {or_right}");
        let ((lazy_left, lazy_right), lazy_l, lazy_r) = match item {
            Left(..) => {
                let pair = item.or_else(|| panic!("unexpected left fallback"), || 19u32);
                (
                    pair,
                    "{ () -> i32 => { assert false } }",
                    "{ () -> u32 => 19u32 }",
                )
            }
            Right(..) => {
                let pair = item.or_else(|| -17, || panic!("unexpected right fallback"));
                (
                    pair,
                    "{ () -> i32 => -17 }",
                    "{ () -> u32 => { assert false } }",
                )
            }
            Both(..) => {
                let pair = item.or_else(
                    || panic!("unexpected left fallback"),
                    || panic!("unexpected right fallback"),
                );
                (
                    pair,
                    "{ () -> i32 => { assert false } }",
                    "{ () -> u32 => { assert false } }",
                )
            }
        };
        println!("    let lazy = either_or_both__EitherOrBoth_A__B__or_else<i32, u32>(v, {lazy_l}, {lazy_r})");
        println!("    assert lazy.0 == {lazy_left} && lazy.1 == {lazy_right}");
        let reduced = match item {
            Left(x) => i64::from(x),
            Right(y) => i64::from(y),
            Both(x, y) => i64::from(x) + i64::from(y) * 2,
        };
        println!("    assert either_or_both__EitherOrBoth_T__reduce<i64>(either_or_both__EitherOrBoth_A__B__map_any<i32, u32, i64, i64>(v, {{ (move x: i32) -> i64 => x.to_i64() }}, {{ (move y: u32) -> i64 => y.to_i64() }}), {{ (move a: i64, move b: i64) -> i64 => a + b * 2 }}) == {reduced}");
        println!("}}");
    }
    use itertools::FoldWhile::{Continue, Done};
    println!("test \"FoldWhile alternatives\" {{");
    for (name, item) in [("Continue", Continue(-5)), ("Done", Done(10))] {
        let expected = item.into_inner();
        println!(
            "    assert FoldWhile_T__into_inner(FoldWhile<i32>.{name} {{ field0: {expected} }}) == {expected}"
        );
    }
    println!("}}");

    println!("test \"itertools generic predicate impls\" {{");
    for (a, b) in [(3u32, 3u32), (3, 4), (9, 2)] {
        println!(
            "    assert adaptors__coalesce__DedupEq_dedup_pair<u32>(mut DedupEq {{  }}, {}u32, {}u32) == {}",
            a, b, a == b
        );
        println!(
            "    assert kmerge_impl__KMergeByLt_kmerge_pred<u32>(mut KMergeByLt {{  }}, {}u32, {}u32) == {}",
            a, b, a < b
        );
    }
    println!("}}");
}

#[allow(dead_code)]
mod pixels {
    fn dynamic_images() {
        use image::{DynamicImage, GenericImageView, ImageBuffer, Luma, LumaA, Rgba};
        let prefix = "images__dynimage__DynamicImage_";
        macro_rules! check {
            ($pixel:ident, $ty:ident, $channels:literal, $variant:ident, $suffix:literal, $accessor:ident, $negative:ident) => {{
                let samples: Vec<$ty> = (1..=2 * $channels).map(|i| i as $ty).collect();
                let image = ImageBuffer::<$pixel<$ty>, _>::from_raw(2, 1, samples.clone()).unwrap();
                let dynamic = DynamicImage::from(image);
                let variant = stringify!($variant);
                let ty = stringify!($ty);
                let pixel = stringify!($pixel);
                println!("test \"{variant} conversion and metadata\" {{");
                println!("    let data: Vec<{ty}> = {samples:?}");
                println!("    let srgb = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}");
                println!("    let img = ImageBuffer<{pixel}<{ty}>, Vec<{ty}>> {{ width: 2, height: 1, color: srgb, data: data, _phantom: () }}");
                println!("    let dynamic = {prefix}from{}(move img)", $suffix);
                println!("    assert match {prefix}color(dynamic) {{ .{:?} => true, _ => false }}", dynamic.color());
                println!("    assert {prefix}has_alpha(dynamic) == {}", dynamic.has_alpha());
                println!("    assert {prefix}width(dynamic) == {}", dynamic.width());
                println!("    assert {prefix}height(dynamic) == {}", dynamic.height());
                let (w, h) = dynamic.dimensions();
                println!("    let dims = {prefix}dimensions(dynamic)");
                println!("    assert dims.0 == {w} && dims.1 == {h}");
                let accessed = dynamic.$accessor().expect("matching image variant");
                let (aw, ah) = accessed.dimensions();
                let accessed_values: Vec<_> = accessed.as_raw().iter().copied().collect();
                println!(
                    "    assert match {prefix}{}(dynamic) {{ .Some(x) => {{",
                    stringify!($accessor)
                );
                println!(
                    "        assert x.width == {aw} && x.height == {ah} && x.data.len() == {}",
                    accessed_values.len()
                );
                for (i, value) in accessed_values.iter().enumerate() {
                    println!("        assert x.data[{i}] == {value:?}");
                }
                println!("        true
    }}, _ => false }}");
                println!(
                    "    assert {prefix}{}(dynamic).is_none() == {}",
                    stringify!($negative),
                    dynamic.$negative().is_none()
                );
                let DynamicImage::$variant(buffer) = dynamic else { panic!("unexpected image variant") };
                let values = buffer.into_raw();
                println!("    assert match dynamic {{ .{variant} {{ field0: v }} => {{");
                println!("        assert v.width == {w} && v.height == {h} && v.data.len() == {}", values.len());
                for (i, value) in values.iter().enumerate() {
                    println!("        assert v.data[{i}] == {value:?}");
                }
                println!("        true\n    }}, _ => false }}\n}}");
            }};
        }
        check!(Luma, u8, 1, ImageLuma8, "", as_luma8, as_rgb8);
        check!(LumaA, u8, 2, ImageLumaA8, "_2", as_luma_alpha8, as_rgb8);
        check!(Rgb, u8, 3, ImageRgb8, "_3", as_rgb8, as_luma8);
        check!(Rgba, u8, 4, ImageRgba8, "_4", as_rgba8, as_rgb8);
        check!(Luma, u16, 1, ImageLuma16, "_5", as_luma16, as_rgb16);
        check!(LumaA, u16, 2, ImageLumaA16, "_6", as_luma_alpha16, as_rgb16);
        check!(Rgb, u16, 3, ImageRgb16, "_7", as_rgb16, as_luma16);
        check!(Rgba, u16, 4, ImageRgba16, "_8", as_rgba16, as_rgb16);
        check!(Rgb, f32, 3, ImageRgb32F, "_9", as_rgb32f, as_luma32f);
        check!(Rgba, f32, 4, ImageRgba32F, "_10", as_rgba32f, as_rgb32f);
        check!(Luma, f32, 1, ImageLuma32F, "_11", as_luma32f, as_rgb32f);
        check!(
            LumaA,
            f32,
            2,
            ImageLumaA32F,
            "_12",
            as_luma_alpha32f,
            as_rgb32f
        );
    }

    fn image_buffers() {
        dynamic_images();
        use image::{GenericImageView, ImageBuffer, metadata::Cicp};
        let prefix = "images__buffer__ImageBuffer_P__Container__";
        for (width, height) in [(1, 2), (2, 1)] {
            let data = [1u8, 2, 3, 4, 5, 6];
            let mut image = ImageBuffer::<Rgb<u8>, _>::from_raw(width, height, &data[..]).unwrap();
            println!("test \"RGB buffer {width} by {height}\" {{");
            println!(
                "    let srgb = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}"
            );
            println!(
                "    let img = ImageBuffer<Rgb<u8>, [u8; 6]> {{ width: {width}, height: {height}, color: srgb, data: {data:?}, _phantom: () }}"
            );
            println!("    assert {prefix}width(img) == {}", image.width());
            println!("    assert {prefix}height(img) == {}", image.height());
            for (suffix, (w, h)) in [
                ("", image.dimensions()),
                ("_2", GenericImageView::dimensions(&image)),
            ] {
                println!("    let dims{suffix} = {prefix}dimensions{suffix}(img)");
                println!("    assert dims{suffix}.0 == {w} && dims{suffix}.1 == {h}");
            }
            image.set_rgb_primaries(CicpColorPrimaries::Rgb2020);
            println!("    {prefix}set_rgb_primaries(mut img, .Rgb2020)");
            println!(
                "    assert match img.color.primaries {{ .{:?} => true, _ => false }}",
                image.color_space().primaries
            );
            image.set_transfer_function(CicpTransferCharacteristics::Linear);
            println!("    {prefix}set_transfer_function(mut img, .Linear)");
            println!(
                "    assert match img.color.transfer {{ .{:?} => true, _ => false }}",
                image.color_space().transfer
            );
            let color = |c: Cicp| CicpRgb {
                primaries: c.primaries,
                transfer: c.transfer,
                luminance: DerivedLuminance::NonConstant,
            };
            let mut buffer = ColorBuffer {
                color: color(image.color_space()),
            };
            buffer.set_rgb_color_space(color(Cicp::SRGB));
            println!("    {prefix}set_rgb_color_space(mut img, srgb)");
            println!(
                "    assert match img.color.primaries {{ .{:?} => true, _ => false }}",
                buffer.color.primaries
            );
            println!(
                "    assert match img.color.transfer {{ .{:?} => true, _ => false }}",
                buffer.color.transfer
            );
            let DerivedLuminance::NonConstant = buffer.color.luminance else {
                unreachable!()
            };
            println!("    assert match img.color.luminance {{ .NonConstant => true, _ => false }}");
            println!("    let shared_raw = {prefix}as_raw(img)");
            for (i, value) in image.as_raw().iter().enumerate() {
                println!("    assert shared_raw[{i}] == {value}");
            }
            // Deref exposes the whole container, including trailing samples.
            let mut samples = data.to_vec();
            samples.extend([77, 99]);
            let owned = ImageBuffer::<Rgb<u8>, _>::from_vec(width, height, samples.clone()).unwrap();
            let view: &[u8] = std::ops::Deref::deref(&owned);
            println!("    let owned = ImageBuffer<Rgb<u8>, Vec<u8>> {{ width: {width}, height: {height}, color: srgb, data: {samples:?}, _phantom: () }}");
            println!("    let view = {prefix}deref<u8, Rgb<u8>, Vec<u8>>(owned)");
            println!("    assert view.len() == {}u64", view.len());
            for (i, value) in view.iter().enumerate() {
                println!("    assert view[{i}] == {value}u8");
            }
            println!("    let raw = {prefix}into_raw(move img)");
            for (i, value) in image.into_raw().iter().enumerate() {
                println!("    assert raw[{i}] == {value}");
            }
            println!("}}");
            let layout = image::flat::SampleLayout::row_major_packed(3, width, height);
            let mut flat = image::FlatSamples {
                samples: data,
                layout,
                color_hint: None,
            };
            println!("test \"Shrink {width} by {height}\" {{");
            println!(
                "    let layout = SampleLayout {{ channels: 3, channel_stride: 1, width: {width}, width_stride: 3, height: {height}, height_stride: {} }}",
                layout.height_stride
            );
            println!(
                "    let flat = FlatSamples_2<[u8; 6]> {{ samples: {data:?}, layout: layout, color_hint: .None }}"
            );
            let mut smaller = layout;
            smaller.shrink_to(2, 1, 1);
            let mut cropped = flat.clone();
            cropped.shrink_to(4, 1, 1);
            println!("    images__flat__SampleLayout_shrink_to(mut layout, 2, 1, 1)");
            println!(
                "    assert layout.channels == {} && layout.width == {} && layout.height == {}",
                smaller.channels, smaller.width, smaller.height
            );
            for name in ["View", "ViewMut"] {
                let dims = if name == "View" {
                    let mut view = flat.as_view::<Rgb<u8>>().unwrap();
                    view.shrink_to(1, 1);
                    view.dimensions()
                } else {
                    let mut view = flat.as_view_mut::<Rgb<u8>>().unwrap();
                    view.shrink_to(1, 1);
                    view.dimensions()
                };
                println!(
                    "    let v{name} = {name}<[u8; 6], Rgb<u8>> {{ inner: flat.clone(), phantom: () }}"
                );
                println!("    images__flat__{name}_Buffer__P__shrink_to(mut v{name}, 1, 1)");
                println!(
                    "    assert v{name}.inner.layout.width == {} && v{name}.inner.layout.height == {}",
                    dims.0, dims.1
                );
                println!("    assert v{name}.inner.layout.channels == 3");
            }
            println!("    images__flat__FlatSamples_Buffer__shrink_to(mut flat, 4, 1, 1)");
            let small = cropped.layout;
            println!(
                "    assert flat.layout.channels == {} && flat.layout.width == {} && flat.layout.height == {}",
                small.channels, small.width, small.height
            );
            println!("}}");
            for name in ["View", "ViewMut"] {
                let prefix = format!("images__flat__{name}_Buffer__P__");
                println!("test \"{name} {width} by {height}\" {{");
                println!(
                    "    let layout = SampleLayout {{ channels: 3, channel_stride: 1, width: {width}, width_stride: 3, height: {height}, height_stride: {} }}",
                    layout.height_stride
                );
                println!(
                    "    let flat = FlatSamples_2<[u8; 6]> {{ samples: {data:?}, layout: layout, color_hint: .None }}"
                );
                println!("    let v = {name}<[u8; 6], Rgb<u8>> {{ inner: flat, phantom: () }}");
                let ((w, h), length, inner) = if name == "View" {
                    let v = flat.as_view::<Rgb<u8>>().unwrap();
                    let (sx, sy) = ViewLayout {
                        inner: flat.clone(),
                    }
                    .strides_wh();
                    println!("    let strides = {prefix}strides_wh(v)");
                    println!("    assert strides.0 == {sx} && strides.1 == {sy}");
                    let sample_values: Vec<_> = v.samples().iter().copied().collect();
                    println!("    let samples = {prefix}samples(v)");
                    println!("    assert samples.len() == {}", sample_values.len());
                    for (i, value) in sample_values.iter().enumerate() {
                        println!("    assert samples[{i}] == {value}");
                    }
                    (v.dimensions(), v.min_length(), v.into_inner())
                } else {
                    let v = flat.as_view_mut::<Rgb<u8>>().unwrap();
                    let sample_values: Vec<_> = v.samples().iter().copied().collect();
                    println!("    let samples = {prefix}samples(v)");
                    println!("    assert samples.len() == {}", sample_values.len());
                    for (i, value) in sample_values.iter().enumerate() {
                        println!("    assert samples[{i}] == {value}");
                    }
                    let dims = v.dimensions();
                    let len = v.min_length();
                    let inner = v.into_inner();
                    (
                        dims,
                        len,
                        image::FlatSamples {
                            samples: &*inner.samples,
                            layout: inner.layout,
                            color_hint: inner.color_hint,
                        },
                    )
                };
                println!("    let dims = {prefix}dimensions(v)");
                println!("    assert dims.0 == {w} && dims.1 == {h}");
                println!("    assert {prefix}min_length(v) == {length}");
                println!("    let inner = {prefix}into_inner(move v)");
                assert!(inner.color_hint.is_none());
                println!("    assert inner.color_hint.is_none()");
                for (i, value) in inner.samples.iter().enumerate() {
                    println!("    assert inner.samples[{i}] == {value}");
                }
                let l = inner.layout;
                println!(
                    "    assert inner.layout.width == {} && inner.layout.height == {} && inner.layout.channels == {}",
                    l.width, l.height, l.channels
                );
                println!(
                    "    assert inner.layout.width_stride == {} && inner.layout.height_stride == {} && inner.layout.channel_stride == {}",
                    l.width_stride, l.height_stride, l.channel_stride
                );
                println!("}}");
            }
        }
    }

    fn layouts() {
        image_buffers();
        use image::{FlatSamples, flat::SampleLayout};
        for (i, (width, stride)) in [(3, 9), (0, 0), (2, 0), (1, usize::MAX - 2), (2, usize::MAX)]
            .into_iter()
            .enumerate()
        {
            let layout = SampleLayout {
                channels: 3,
                channel_stride: 1,
                width,
                width_stride: 3,
                height: 2,
                height_stride: stride,
            };
            let flat = FlatSamples {
                samples: 0u8,
                layout,
                color_hint: None,
            };
            println!("test \"Flat layout {i}\" {{");
            println!(
                "    let layout = SampleLayout {{ channels: 3, channel_stride: 1, width: {width}, width_stride: 3, height: 2, height_stride: {stride} }}"
            );
            println!(
                "    let flat: FlatSamples_2<u8> = FlatSamples_2<u8> {{ samples: 0, layout: layout, color_hint: .None }}"
            );
            for (prefix, receiver, length) in [
                ("images__flat__SampleLayout_", "layout", layout.min_length()),
                (
                    "images__flat__FlatSamples_Buffer__",
                    "flat",
                    flat.min_length(),
                ),
            ] {
                super::check_index(&format!("{prefix}min_length({receiver})"), length);
                for len in [0, 17, 18, usize::MAX] {
                    let expected = if receiver == "flat" {
                        flat.fits(len)
                    } else {
                        layout.fits(len)
                    };
                    println!("    assert {prefix}fits({receiver}, {len}) == {expected}");
                }
                for (c, x, y) in [(0, 0, 0), (2, 0, 1), (2, 2, 1), (3, 0, 0), (0, 1, 2)] {
                    let raw = (c as usize, x as usize, y as usize);
                    let (checked, unchecked) = if receiver == "flat" {
                        (
                            flat.index(c, x, y),
                            flat.index_ignoring_bounds(raw.0, raw.1, raw.2),
                        )
                    } else {
                        (
                            layout.index(c, x, y),
                            layout.index_ignoring_bounds(raw.0, raw.1, raw.2),
                        )
                    };
                    let args = format!("{receiver}, {c}, {x}, {y}");
                    super::check_index(&format!("{prefix}index({args})"), checked);
                    super::check_index(
                        &format!("{prefix}index_ignoring_bounds({args})"),
                        unchecked,
                    );
                }
            }
            println!("}}");
        }
    }
    include!("image_helpers.rs");

    fn checked_frames() {
        println!("struct EncodedFrame {{ data: Vec<u8> }}");
        println!("impl BaTrait_std_convert_Into<BaCowBytes> for EncodedFrame {{");
        println!("    fn into_T(move arg0: EncodedFrame) -> BaCowBytes {{ .Owned {{ field0: arg0.data }} }}");
        println!("}}");
        for (w, h) in [(1, 1), (256, 255), (32, 256), (0, 0), (257, 3), (2, 257)] {
            let result = IcoFrame::with_encoded(vec![0, 42, 255], w, h, ExtendedColorType::Rgb8);
            println!("test \"icon frame {w} by {h}\" {{");
            println!("    let frame = EncodedFrame {{ data: [0u8, 42u8, 255u8] }}");
            println!("    let result = try codecs__ico__encoder__IcoFrame__a__with_encoded<EncodedFrame>(move frame, {w}, {h}, .Rgb8)");
            match result {
                Ok(frame) => {
                    println!("    assert match result {{ .Ok(f) => f.width == {} && f.height == {}, _ => false }}", frame.width, frame.height);
                    println!("    assert match result {{ .Ok(IcoFrame {{ encoded_image: .Owned {{ field0: data }}, .. }}) => data.len() == 3u64 && data[1] == 42, _ => false }}");
                }
                Err(ImageError::Parameter(err)) => {
                    let ParameterErrorKind::Generic(message) = err.kind() else { unreachable!() };
                    println!("    assert match result {{ .Err(e) => match e.value {{ .Parameter {{ field0: p }} => match p.kind {{ .Generic {{ field0: msg }} => msg == {message:?}, _ => false }}, _ => false }}, _ => false }}");
                }
                Err(err) => panic!("{err}"),
            }
            println!("}}");
        }
    }

    fn checked_color_spaces() {
        use image::metadata::{Cicp, CicpMatrixCoefficients};
        let mut image = image::GrayImage::new(1, 1);
        let mut invalid = Cicp::SRGB;
        invalid.matrix = CicpMatrixCoefficients::Bt709;
        println!("test \"color profile updates preserve the previous profile on failure\" {{");
        println!("    let rgb = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}");
        println!("    let buf = ImageBuffer<Luma<u8>, Vec<u8>> {{ width: 1, height: 1, color: rgb, data: [9u8], _phantom: () }}");
        for (i, space) in [Cicp::DISPLAY_P3, invalid, Cicp::SRGB].into_iter().enumerate() {
            let ok = image.set_color_space(space).is_ok();
            println!("    let space{i} = Cicp {{ primaries: .{:?}, transfer: .SRgb, matrix: .{:?}, full_range: .FullRange }}", space.primaries, space.matrix);
            println!("    assert match (try images__buffer__ImageBuffer_P__Container__set_color_space<Luma<u8>, Vec<u8>>(mut buf, space{i})) {{ .Ok(_) => {ok}, .Err(_) => {} }}", !ok);
            println!("    assert match buf.color.primaries {{ .{:?} => true, _ => false }}", image.color_space().primaries);
        }
        println!("}}");
    }

    pub fn compare() {
        checked_frames();
        checked_color_spaces();
        layouts();
        println!("test \"Storage conversions and geometry\" {{");
        for n in [
            0u32,
            16383,
            16384,
            32768,
            255 << 15,
            256 << 15,
            1 << 31,
            u32::MAX - 16384,
        ] {
            let byte: u8 = n.to_();
            let word: u16 = n.to_();
            println!("    assert u32_to_({n}) == {byte}");
            println!("    assert u32_to__2({n}) == {word}");
        }
        for (x, y) in [(0, 0), (3, 5), (10, 7), (u32::MAX, 12)] {
            let (w, h) = image::imageops::overlay_bounds((10, 9), (8, 7), x, y);
            println!("    let pair{x} = overlay_bounds((10, 9), (8, 7), {x}, {y})");
            println!("    assert pair{x}.0 == {w} && pair{x}.1 == {h}");
        }
        for a in 0..=4 {
            let expected = compare_fraction((a, 4), (1, 2));
            println!(
                "    assert match compare_fraction(({a}, 4), (1, 2)) {{ .{expected:?} => true, _ => false }}"
            );
        }
        println!("}}");
        println!("test \"Clipped overlay coordinates\" {{");
        for x in [i64::MIN, -8, -2, 0, 3, 10, i64::MAX] {
            for y in [-7, -1, 0, 1, 9] {
                let (a, b, c, d, w, h) = overlay_bounds_ext((10, 9), (8, 7), x, y);
                println!("    let bounds = overlay_bounds_ext((10, 9), (8, 7), {x}, {y})");
                for (i, expected) in [a, b, c, d, w, h].into_iter().enumerate() {
                    println!("    assert bounds.{i} == {expected}");
                }
            }
        }
        println!("}}");
        println!("test \"Color sample widths\" {{");
        for n in [0u8, 1, 2, 127, 128, 254, 255] {
            println!(
                "    assert u16_from_primitive_2({n}) == {}",
                u16::from_primitive(n)
            );
        }
        for n in [0u16, 1, 128, 129, 256, 257, 32767, 32768, 65534, 65535] {
            println!(
                "    assert u8_from_primitive_2({n}) == {}",
                u8::from_primitive(n)
            );
        }
        println!("}}");
        for (width, height) in [(0, 0), (1, 0), (0, 255), (255, 128)] {
            let entry = DirEntry {
                width,
                height,
                color_count: 0,
                reserved: 0,
                num_color_planes: 1,
                bits_per_pixel: 32,
                image_length: 0,
                image_offset: 0,
            };
            println!("test \"Icon {width} by {height}\" {{");
            println!(
                "    let entry = DirEntry {{ width: {width}, height: {height}, color_count: 0, reserved: 0, num_color_planes: 1, bits_per_pixel: 32, image_length: 0, image_offset: 0 }}"
            );
            println!(
                "    assert codecs__ico__decoder__DirEntry_real_width(entry) == {}",
                entry.real_width()
            );
            println!(
                "    assert codecs__ico__decoder__DirEntry_real_height(entry) == {}",
                entry.real_height()
            );
            for (w, h) in [(1, 256), (512, 255), (255, 128), (256, 256)] {
                let expected = entry.matches_dimensions(w, h);
                println!(
                    "    assert codecs__ico__decoder__DirEntry_matches_dimensions(entry, {w}, {h}) == {expected}"
                );
            }
            println!("}}");
        }
        for e in [0, 1, 2, 127, 128, 255] {
            let rgb = Rgbe8Pixel {
                c: [1, 128, 255],
                e,
            }
            .to_hdr();
            println!("test \"HDR exponent {e}\" {{");
            println!(
                "    let rgb = codecs__hdr__decoder__Rgbe8Pixel_to_hdr(Rgbe8Pixel {{ c: [1, 128, 255], e: {e} }})"
            );
            for (i, value) in rgb.0.iter().enumerate() {
                println!(
                    "    assert rgb.field0[{i}].to_bits() == {}",
                    value.to_bits()
                );
            }
            println!("}}");
        }
        println!("test \"Rectangle boundaries\" {{");
        for (x, y, width, height) in [
            (0, 0, 8, 8),
            (1, 1, 7, 7),
            (0, 2, 8, 7),
            (u32::MAX, 0, 1, 1),
            (0, u32::MAX, 1, 1),
        ] {
            let rect = Rect {
                x,
                y,
                width,
                height,
            };
            println!(
                "    assert math__rect__Rect_is_in_bounds(Rect {{ x: {x}, y: {y}, width: {width}, height: {height} }}, (8, 8)) == {}",
                rect.is_in_bounds((8, 8))
            );
            let ok = rect.test_in_bounds_of(&image::GrayImage::new(8, 8)).is_ok();
            println!("    assert match (try math__rect__Rect_test_in_bounds_of<Rgba<u8>, TestView>(Rect {{ x: {x}, y: {y}, width: {width}, height: {height} }}, TestView {{ w: 8, h: 8 }})) {{ .Ok(_) => {ok}, .Err(_) => {} }}", !ok);
        }
        println!("}}");
        for (i, (width, height, original)) in [
            (0, 100, ExtendedColorType::Rgb8),
            (2, 3, ExtendedColorType::Rgb8),
            (5, 7, ExtendedColorType::Cmyk8),
            (5, 7, ExtendedColorType::Cmyk16),
            (u32::MAX, u32::MAX, ExtendedColorType::Cmyk16),
        ]
        .into_iter()
        .enumerate()
        {
            let info = ImageInfo {
                dimensions: (width, height),
                color_type: ColorType::Rgb8,
                original_color_type: original,
                ycbcr_coefficients: [0.0; 3],
            };
            println!("test \"TIFF buffer {i}\" {{");
            println!(
                "    let info = ImageInfo {{ dimensions: ({width}, {height}), color_type: ColorType.Rgb8, original_color_type: ExtendedColorType.{original:?}, ycbcr_coefficients: [0.0f32, 0.0f32, 0.0f32] }}"
            );
            println!(
                "    assert codecs__tiff__ImageInfo_total_bytes_buffer(info) == {}",
                info.total_bytes_buffer()
            );
            println!("}}");
        }
        for (depth, width) in [(1, 8), (1, 5), (2, 4), (2, 3), (4, 2), (4, 1)] {
            let input = [0u8, 127, 170, 255];
            let bytes = expand_bits(depth, width, &input);
            println!("test \"Packed {depth} by {width}\" {{");
            println!("    let input: Vec<u8> = {input:?}");
            println!("    let bytes = expand_bits({depth}, {width}, input)");
            println!("    assert bytes.len() == {}", bytes.len());
            for (i, byte) in bytes.iter().enumerate() {
                println!("    assert bytes[{i}] == {byte}");
            }
            println!("}}");
        }
    }
}

fn colors() {
    pixels::compare();
    use ArbitraryTuplType::*;
    println!("test \"PNM tuple names\" {{");
    for (variant, value) in [
        ("BlackAndWhite", BlackAndWhite),
        ("BlackAndWhiteAlpha", BlackAndWhiteAlpha),
        ("Grayscale", Grayscale),
        ("GrayscaleAlpha", GrayscaleAlpha),
        ("RGB", RGB),
        ("RGBAlpha", RGBAlpha),
        ("Custom { field0: \"\" }", Custom(String::new())),
        ("Custom { field0: \"色é\" }", Custom("色é".into())),
    ] {
        println!(
            "    assert codecs__pnm__header__ArbitraryTuplType_name(ArbitraryTuplType.{variant}) == {:?}",
            value.name()
        );
    }
    println!("}}");
    use image::{ColorType::*, ExtendedColorType, metadata::Orientation};
    for color in [
        L8, La8, Rgb8, Rgba8, L16, La16, Rgb16, Rgba16, L32F, La32F, Rgb32F, Rgba32F,
    ] {
        println!("test \"Color {color:?}\" {{");
        println!(
            "    assert color__ColorType_bits_per_pixel(.{color:?}) == {}",
            color.bits_per_pixel()
        );
        println!(
            "    assert color__ColorType_bytes_per_pixel(.{color:?}) == {}",
            color.bytes_per_pixel()
        );
        println!(
            "    assert color__ColorType_has_alpha(.{color:?}) == {}",
            color.has_alpha()
        );
        println!(
            "    assert color__ColorType_has_color(.{color:?}) == {}",
            color.has_color()
        );
        println!(
            "    assert color__ExtendedColorType_channel_count(.{color:?}) == {}",
            ExtendedColorType::from(color).channel_count()
        );
        println!("}}");
    }
    println!("test \"Exif orientations\" {{");
    for code in 1..=8 {
        let orientation = Orientation::from_exif(code).unwrap();
        println!(
            "    assert metadata__Orientation_to_exif(.{orientation:?}) == {}",
            orientation.to_exif()
        );
    }
    println!("}}");
}

#[allow(dead_code)]
mod forest {
    include!("union_find.rs");

    pub fn constructors() {
        println!("test \"Singleton forests\" {{");
        for n in [0, 1, 2, 17] {
            let f = DisjointSetForest::new(n);
            println!("    let f{n} = union_find__DisjointSetForest_new({n})");
            println!("    assert f{n}.count == {}", f.count);
            println!("    assert f{n}.parent.len() == {}", f.parent.len());
            println!("    assert f{n}.tree_size.len() == {}", f.tree_size.len());
            for (i, (p, size)) in f.parent.iter().zip(f.tree_size).enumerate() {
                println!("    assert f{n}.parent[{i}] == {p} && f{n}.tree_size[{i}] == {size}");
            }
        }
        println!("}}");
    }

    fn emit_state(prefix: &str, f: &DisjointSetForest) {
        println!("    assert {prefix}.count == {}", f.count);
        println!("    assert {prefix}.parent.len() == {}", f.parent.len());
        println!("    assert {prefix}.tree_size.len() == {}", f.tree_size.len());
        for (i, (p, size)) in f.parent.iter().zip(&f.tree_size).enumerate() {
            println!("    assert {prefix}.parent[{i}] == {p} && {prefix}.tree_size[{i}] == {size}");
        }
    }

    pub fn operations() {
        println!("test \"Union find root compression\" {{");
        for (case, count, parent, tree_size, at) in [
            (0, 4, vec![1usize, 3, 2, 3], vec![1usize, 2, 1, 3], 0usize),
            (
                1,
                8,
                vec![1usize, 3, 1, 3, 4, 4, 5, 4],
                vec![1usize, 3, 1, 4, 4, 2, 1, 1],
                0,
            ),
            (
                2,
                8,
                vec![1usize, 3, 1, 3, 4, 4, 5, 4],
                vec![1usize, 3, 1, 4, 4, 2, 1, 1],
                6,
            ),
        ] {
            let mut f = DisjointSetForest { count, parent, tree_size };
            println!(
                "    let f{case} = DisjointSetForest {{ count: {count}, parent: {:?}, tree_size: {:?} }}",
                f.parent, f.tree_size
            );
            let root = f.root(at);
            println!(
                "    assert union_find__DisjointSetForest_root(mut f{case}, {at}) == {root}"
            );
            emit_state(&format!("f{case}"), &f);
        }
        println!("}}");

        println!("test \"Union find operation sequences\" {{");
        for case in 0usize..5 {
            let count = 6 + (case % 3);
            let mut f = DisjointSetForest::new(count);
            println!("    let s{case} = union_find__DisjointSetForest_new({count})");
            for step in 0usize..15 {
                let i = (step * 2 + case) % count;
                let j = (step * 3 + case * 2 + 1) % count;
                match step % 3 {
                    0 => {
                        f.union(i, j);
                        println!("    union_find__DisjointSetForest_union(mut s{case}, {i}, {j})");
                    }
                    1 => {
                        let expected = f.root(i);
                        println!(
                            "    assert union_find__DisjointSetForest_root(mut s{case}, {i}) == {expected}"
                        );
                    }
                    _ => {
                        let expected = f.find(i, j);
                        println!(
                            "    assert union_find__DisjointSetForest_find(mut s{case}, {i}, {j}) == {expected}"
                        );
                    }
                }
            }
            emit_state(&format!("s{case}"), &f);
        }
        println!("}}");
    }
}

#[allow(dead_code)]
mod sets {
    include!("disjoint_set_union.rs");

    pub fn constructors() {
        for n in [0, 1, 2, 17] {
            let sets = DisjointSetUnion::new(n);
            println!("test \"Disjoint sets {n}\" {{");
            println!("    let d = graph__disjoint_set_union__DisjointSetUnion_new({n})");
            println!("    assert d.nodes.len() == {}", sets.nodes.len());
            for (i, node) in sets.nodes.iter().enumerate() {
                println!("    assert d.nodes[{i}].parent == {}", node.parent);
                println!("    assert d.nodes[{i}].size == {}", node.size);
            }
            println!("}}");
        }
    }
}

fn text_and_bytes() {
    println!("test \"Character transformations\" {{");
    for (i, c) in ('a'..='z').chain('A'..='Z').enumerate() {
        let shift = (i % 26) as u8;
        let expected = shift_char(c, shift as isize);
        println!(
            "    assert shift_char({}, {shift}) == {}",
            c as u32, expected as u32
        );
        for forward in [false, true] {
            let expected = shift_char_2(c, shift, forward);
            println!(
                "    assert shift_char_2({}, {shift}, {forward}) == {}",
                c as u32, expected as u32
            );
        }
    }
    for s in ["", ".- -", " ", "a", "é", ".-𝕊"] {
        println!("    assert _check_part({s:?}) == {}", _check_part(s));
    }
    println!("}}");
    println!("test \"Collected scalar vectors\" {{");
    let codes: Vec<_> = blank_char_table().into_iter().map(u32::from).collect();
    println!("    let expected: Vec<u32> = {codes:?}");
    println!("    let table = blank_char_table()");
    println!("    assert table.len() == expected.len()");
    println!("    for i in 0u64..expected.len() {{ assert table[i] == expected[i] }}");
    for (i, input) in [b"".as_slice(), b"a", b"aa", &[0, 1, 127, 128, 255]]
        .iter()
        .enumerate()
    {
        let key = (i * 85) as u8;
        let bytes = xor_bytes(input, key);
        println!("    let text{i}: Vec<u8> = {input:?}");
        println!("    let bytes{i} = xor_bytes(text{i}, {key})");
        println!("    assert bytes{i}.len() == {}", bytes.len());
        for (j, byte) in bytes.iter().enumerate() {
            println!("    assert bytes{i}[{j}] == {byte}");
        }
    }
    println!("}}");
}

fn float_display_callers() {
    use the_algorithms_rust::conversions::ColorError;
    use the_algorithms_rust::financial::{
        diminishing_balance_depreciation, units_of_production_depreciation,
    };
    use the_algorithms_rust::signal_analysis::Yin;

    println!("test \"ColorError Display\" {{");
    for value in [
        -0.0,
        f64::from_bits(1),
        0.25,
        f64::MAX,
        f64::NEG_INFINITY,
        f64::NAN,
    ] {
        for (variant, error) in [
            ("InvalidHue", ColorError::InvalidHue(value)),
            ("InvalidSaturation", ColorError::InvalidSaturation(value)),
            ("InvalidValue", ColorError::InvalidValue(value)),
        ] {
            println!(
                "    assert conversions__rgb_hsv_conversion__ColorError_fmt(ColorError.{variant} {{ field0: f64.from_bits({}) }}) == {:?}",
                value.to_bits(),
                error.to_string()
            );
        }
    }
    println!("}}");

    println!("test \"Diminishing balance and DepreciationError Display\" {{");
    let mismatch = units_of_production_depreciation(120.0, 5.0, 10.25, &[1.25, 3.5]).unwrap_err();
    println!(
        "    assert financial__depreciation__DepreciationError_fmt(DepreciationError.UnitsMismatch {{ expected: 10.25, got: 4.75 }}) == {:?}",
        mismatch.to_string()
    );
    for (years, cost, residual, rate) in [
        (0, 120.0, 5.0, 0.2),
        (1, -1.0, 5.0, 0.2),
        (2, 4.0, 5.0, 0.2),
        (3, 120.0, 5.0, -0.0),
        (3, 120.0, 5.0, 1.0f64.next_up()),
        (4, 120.0, 5.0, 0.2),
        (4, 120.0, 5.0, 1.0),
        (1, 120.0, 5.0, 0.4),
    ] {
        println!(
            "    match (try diminishing_balance_depreciation({years}, {cost:?}, {residual:?}, f64.from_bits({}))) {{",
            rate.to_bits()
        );
        match diminishing_balance_depreciation(years, cost, residual, rate) {
            Ok(values) => {
                println!("        .Ok(v) => {{");
                println!("            assert v.len() == {}", values.len());
                for (i, value) in values.iter().enumerate() {
                    println!("            assert v[{i}].to_bits() == {}", value.to_bits());
                }
                println!("        }},");
            }
            Err(error) => println!(
                "        .Err(e) => {{ assert financial__depreciation__DepreciationError_fmt(e.value) == {:?} }},",
                error.to_string()
            ),
        }
        println!("        _ => {{ assert false }}\n    }}");
    }
    println!("}}");

    println!("test \"YIN frequency and threshold errors\" {{");
    let samples = [1.0, 0.0, -1.0, 0.0, 1.0, 0.0, -1.0, 0.0];
    for threshold in [0.1, -0.0, -1.0e-12, f64::NAN] {
        let yin = Yin::init(threshold, 1.0, 4.0, 8.0);
        println!(
            "    assert match (try signal_analysis__yin__Yin_yin(signal_analysis__yin__Yin_init(f64.from_bits({}), 1.0, 4.0, 8.0), {samples:?})) {{",
            threshold.to_bits()
        );
        match yin.yin(&samples) {
            Ok(result) => println!(
                "        .Ok(v) => signal_analysis__yin__YinResult_get_frequency(v).to_bits() == {},",
                result.get_frequency().to_bits()
            ),
            Err(error) => println!("        .Err(e) => e.value == {error:?},"),
        }
        println!("        _ => false\n    }}");
    }
    println!("}}");
}

fn schedules() {
    use the_algorithms_rust::financial::{
        straight_line_depreciation, sum_of_years_digits_depreciation,
    };
    for (i, (years, price, residual)) in [
        (1, 100.0, 0.0),
        (3, 999.0, 10.0),
        (10, 5.0, 5.0),
        (0, 10.0, 1.0),
        (2, -1.0, 0.0),
        (2, 1.0, 5.0),
    ]
    .into_iter()
    .enumerate()
    {
        println!("test \"Depreciation {i}\" {{");
        for (name, f) in [
            (
                "straight_line_depreciation",
                straight_line_depreciation as fn(_, _, _) -> _,
            ),
            (
                "sum_of_years_digits_depreciation",
                sum_of_years_digits_depreciation,
            ),
        ] {
            println!("    match (try {name}({years}, {price:?}, {residual:?})) {{");
            match f(years, price, residual) {
                Ok(values) => {
                    println!("        .Ok(v) => {{");
                    println!("            assert v.len() == {}", values.len());
                    for (j, v) in values.iter().enumerate() {
                        println!("            assert v[{j}].to_bits() == {}", v.to_bits());
                    }
                    println!("        }},");
                }
                Err(error) => println!(
                    "        .Err(e) => {{ match e.value {{ .{error:?} => {{}}, _ => {{ assert false }} }} }},"
                ),
            }
            println!("        _ => {{ assert false }}\n    }}");
        }
        println!("}}");
    }
}

mod haar {
    include!("haar.rs");

    pub fn compare() {
        use HaarFeatureType::*;
        for feature_type in [
            TwoRegionHorizontal,
            TwoRegionVertical,
            ThreeRegionHorizontal,
            ThreeRegionVertical,
            FourRegion,
        ] {
            let shape = feature_type.shape();
            let block_size = Size::<Pixels>::new(4, 7);
            let size = feature_size(feature_type, block_size);
            let feature = HaarFeature {
                sign: Sign::Positive,
                feature_type,
                block_size,
                left: 10,
                top: 20,
            };
            let (x, y) = feature.block_boundary(shape.width, shape.height);
            println!("test \"Haar geometry {feature_type:?}\" {{");
            println!("    let kind = HaarFeatureType.{feature_type:?}");
            println!("    let block = haar__Size_T__new<Pixels>(4, 7)");
            println!("    let shape = haar__HaarFeatureType_shape(kind)");
            println!("    let size = feature_size(kind, block)");
            for (name, w, h) in [
                ("block", block_size.width, block_size.height),
                ("shape", shape.width, shape.height),
                ("size", size.width, size.height),
            ] {
                println!("    assert {name}.width == {w} && {name}.height == {h}");
            }
            println!(
                "    let f = HaarFeature {{ sign: .Positive, feature_type: kind, block_size: block, left: 10, top: 20 }}"
            );
            for (method, expected) in [
                ("blocks_wide", feature.blocks_wide()),
                ("blocks_high", feature.blocks_high()),
                ("block_width", feature.block_width()),
                ("block_height", feature.block_height()),
            ] {
                println!("    assert haar__HaarFeature_{method}(f) == {expected}");
            }
            println!(
                "    let point = haar__HaarFeature_block_boundary(f, shape.width, shape.height)"
            );
            println!("    assert point.0 == {x} && point.1 == {y}");
            println!("}}");
        }
    }
}

fn points() {
    haar::compare();
    println!("test \"Orientation and approximate exponent\" {{");
    for y in [-1, 0, 1] {
        let expected = orientation(Point::new(0, 0), Point::new(1, 0), Point::new(2, y));
        println!("    let p = Point<i32> {{ x: 0, y: 0 }}");
        println!("    let q = Point<i32> {{ x: 1, y: 0 }}");
        println!("    let r = Point<i32> {{ x: 2, y: {y} }}");
        println!("    assert match orientation(p, q, r) {{ .{expected:?} => true, _ => false }}");
    }
    for x in [-1000.0, -88.0, -87.0, -1.0, -0.1, 0.0, f32::NEG_INFINITY] {
        let bits = x.to_bits();
        let expected = fast_exp_negative(x).to_bits();
        println!("    assert fast_exp_negative(f32.from_bits({bits})).to_bits() == {expected}");
    }
    println!("}}");
    use imageproc::local_binary_patterns::min_shift;
    use imageproc::union_find::DisjointSetForest;

    let rotated: Vec<_> = (0..=255).map(min_shift).collect();
    println!("test \"Minimum rotation of every byte\" {{");
    println!("    let expected: Vec<u8> = {rotated:?}");
    println!("    for i in 0u64..expected.len() {{");
    println!("        assert min_shift(i.to_u8()) == expected[i]");
    println!("    }}\n}}");

    let mut forest = DisjointSetForest::new(4);
    for i in 0..4 {
        forest.union(0, i);
        let parents = [0, 1, 2, 3].map(|n| if n <= i { 0 } else { n });
        let sizes = [i + 1, 1, 1, 1];
        println!("test \"Forest {i}\" {{");
        println!(
            "    let f = DisjointSetForest {{ count: 4, parent: {parents:?}, tree_size: {sizes:?} }}"
        );
        println!(
            "    assert union_find__DisjointSetForest_num_trees(f) == {}",
            forest.num_trees()
        );
        println!("}}");
    }
    for (x, y) in [(0, 1), (123, 456), (u32::MAX, 0)] {
        let p = Point::new(x, y);
        let q = Point::from(Corner::new(y, x, 0.5));
        println!("test \"Point {x}\" {{");
        println!("    let p: Point<u32> = point__Point_T__new({x}u32, {y}u32)");
        println!("    let q = point__Point_u32__from(corners__Corner_new({y}, {x}, 0.5f32))");
        println!("    assert p.x == {} && p.y == {}", p.x, p.y);
        println!("    assert q.x == {} && q.y == {}", q.x, q.y);
        println!("}}");
    }
}

fn assert_result(call: &str, expected: Result<impl std::fmt::Display, String>) {
    println!("    match (try {call}) {{");
    match expected {
        Ok(value) => println!("        .Ok(x) => {{ assert x == {value} }},"),
        Err(message) => println!("        .Err(e) => {{ assert e.value == {message:?} }},"),
    }
    println!("        _ => {{ assert false }}\n    }}");
}

fn bit_manipulation() {
    use the_algorithms_rust::bit_manipulation::{
        find_previous_power_of_two, find_unique_number, index_of_rightmost_set_bit, is_power_of_two,
    };
    println!("test \"Power and bit results including error text\" {{");
    for n in [i32::MIN, -1, 0, 1, 2, 3, 7, 8, 9, 1024, 1 << 30, i32::MAX] {
        assert_result(&format!("is_power_of_two({n})"), is_power_of_two(n));
        assert_result(
            &format!("find_previous_power_of_two({n})"),
            find_previous_power_of_two(n),
        );
        assert_result(
            &format!("index_of_rightmost_set_bit({n})"),
            index_of_rightmost_set_bit(n),
        );
    }
    for row in [&[][..], &[7], &[3, -1, 3], &[i32::MIN], &[0, 1, 2, 1, 2]] {
        assert_result(
            &format!("find_unique_number({row:?})"),
            find_unique_number(row),
        );
    }
    println!("}}");

    println!("test \"Every isolated bit\" {{");
    for n in [0, u64::MAX].into_iter().chain((0..64).map(|i| 1u64 << i)) {
        let expected = binary_count_trailing_zeros_bitwise(n);
        println!("    assert binary_count_trailing_zeros_bitwise({n}u64) == {expected}");
    }
    println!("}}");
}

fn matrix_and_strings() {
    use the_algorithms_rust::{dynamic_programming::maximal_square, string::Node};
    for (i, mut matrix) in [
        vec![],
        vec![vec![0]],
        vec![vec![1; 3]; 3],
        vec![vec![1, 0, 1], vec![1, 1, 1], vec![1, 1, 0]],
    ]
    .into_iter()
    .enumerate()
    {
        println!("test \"Maximal square {i}\" {{");
        println!("    let matrix: Vec<Vec<i32>> = {matrix:?}");
        let expected = maximal_square(&mut matrix);
        println!("    assert maximal_square(mut matrix) == {expected}");
        for (j, row) in matrix.iter().enumerate() {
            for (k, value) in row.iter().enumerate() {
                println!("    assert matrix[{j}][{k}] == {value}");
            }
        }
        println!("}}");
    }
    let node = Node::empty();
    println!("test \"Empty suffix node\" {{");
    println!("    let node = string__suffix_tree__Node_empty()");
    println!(
        "    assert node.sub == {:?} && node.ch.len() == {}",
        node.sub,
        node.ch.len()
    );
    println!("}}");
    let z = [0, 3, 1, 4];
    println!("test \"Previous Z match\" {{");
    println!("    let z: Vec<u64> = {z:?}");
    for i in 0..4 {
        for end in i..i + 4 {
            let expected = initialize_z_array_from_previous_match(&z, i, end, 0);
            println!(
                "    assert initialize_z_array_from_previous_match(z, {i}, {end}, 0) == {expected}"
            );
        }
    }
    println!("}}");
}

fn ordering() {
    for size in [0, 1, 16, 17, 32, 65] {
        for depth in [0, 1, 8] {
            let mut row: Vec<i32> = (0..size).map(|i| (i * 19) % 23 - 11).collect();
            println!("test \"Recursive intro sort {size} depth {depth}\" {{");
            println!("    let row: Vec<i32> = {row:?}");
            println!("    intro_sort_recursive(mut row, {depth})");
            intro_sort_recursive(&mut row, depth);
            println!("    assert row.len() == {}", row.len());
            for (i, value) in row.iter().enumerate() {
                println!("    assert row[{i}] == {value}");
            }
            println!("}}");
        }
    }
    use the_algorithms_rust::searching::jump_search;
    use the_algorithms_rust::sorting::{
        bitonic_sort, bubble_sort, cocktail_shaker_sort, comb_sort, exchange_sort, insertion_sort,
        odd_even_sort, selection_sort, shell_sort, stooge_sort,
    };
    let sorts: [(&str, fn(&mut [i32])); 11] = [
        ("cocktail_shaker_sort", cocktail_shaker_sort),
        ("odd_even_sort", odd_even_sort),
        ("shell_sort", shell_sort),
        ("heap_sort_2", heap_sort),
        ("bubble_sort", bubble_sort),
        ("comb_sort", comb_sort),
        ("exchange_sort", exchange_sort),
        ("insertion_sort", insertion_sort),
        ("selection_sort", selection_sort),
        ("stooge_sort", stooge_sort),
        ("insertion_sort_2", intro_insertion_sort),
    ];
    let cases = [
        vec![0],
        vec![3, -1],
        vec![1, 2, 3, 4],
        vec![4, 3, 2, 1],
        vec![0, 0, 0, 0],
        vec![i32::MAX, -1, i32::MIN, 5],
        vec![3, 1, 4, 1, 5, 9, 2, 6],
        vec![0, -2, 2, 0, -2, 2, -2, 0],
    ];
    for (i, input) in cases.iter().enumerate() {
        let n = input.len();
        println!("test \"Ordering {i}\" {{");
        println!("    let input: Vec<i32> = {input:?}");
        println!("    assert is_asc_arr(input) == {}", is_asc_arr(input));
        println!("    assert is_asc_arr_2(input) == {}", ternary_asc(input));
        println!(
            "    assert is_sorted(input, {n}) == {}",
            is_sorted(input, n)
        );
        for (name, sort) in sorts {
            let mut row = input.clone();
            sort(&mut row);
            check_row(name, "", &row, None);
        }
        let seed = i as u64;
        let gap = 1 + i % 3;
        let start = i % gap;
        let mut gapped = input.clone();
        insertion(&mut gapped, start, gap);
        check_row("insertion", &format!(", {start}, {gap}"), &gapped, None);
        let mut rng = PCG32::new_default(seed);
        let mut shuffled = input.clone();
        permute_randomly(&mut shuffled, n, &mut rng);
        println!("    let rng = math__random__PCG32_new_default({seed})");
        check_row(
            "permute_randomly",
            &format!(", {n}, mut rng"),
            &shuffled,
            None,
        );
        println!(
            "    assert math__random__PCG32_get_u64(mut rng) == {}u64",
            rng.get_u64()
        );
        let mut beads: Vec<_> = input
            .iter()
            .map(|x| (x.unsigned_abs() % 10) as usize)
            .collect();
        println!("    let beads: Vec<u64> = {beads:?}");
        the_algorithms_rust::sorting::bead_sort(&mut beads);
        println!("    bead_sort(mut beads)");
        for (i, value) in beads.iter().enumerate() {
            println!("    assert beads[{i}] == {value}");
        }
        let mut row = input.clone();
        let pivot = partition(&mut row, 0, n - 1, n / 2);
        check_row(
            "partition_2",
            &format!(", 0, {}, {}", n - 1, n / 2),
            &row,
            Some(pivot),
        );
        row.clone_from(input);
        let pivot = intro_partition(&mut row);
        check_row("partition_3", "", &row, Some(pivot));
        row.clone_from(input);
        heapify(&mut row, n, 0);
        check_row("heapify_2", &format!(", {n}, 0"), &row, None);
        for ascending in [false, true] {
            row.clone_from(input);
            bitonic_sort(&mut row, 0, n, ascending);
            check_row(
                "bitonic_sort",
                &format!(", 0, {n}, {ascending}"),
                &row,
                None,
            );
            row.clone_from(input);
            _comp_and_swap(&mut row, 0, n - 1, ascending);
            check_row(
                "_comp_and_swap",
                &format!(", 0, {}, {ascending}", n - 1),
                &row,
                None,
            );
            row.clone_from(input);
            _bitonic_merge(&mut row, 0, n, ascending);
            check_row(
                "_bitonic_merge",
                &format!(", 0, {n}, {ascending}"),
                &row,
                None,
            );
        }
        row.clone_from(input);
        _stooge_sort(&mut row, 0, n - 1);
        check_row("_stooge_sort", &format!(", 0, {}", n - 1), &row, None);
        row.sort();
        println!("    let sorted: Vec<i32> = {row:?}");
        for key in [-2, 0, 1, 9, input[0]] {
            let index = jump_search(&key, &row).unwrap_or(n);
            println!("    assert jump_search({key}i32, sorted).unwrap_or({n}) == {index}");
            println!(
                "    assert _binary_search(sorted, {key}i32) == {}",
                _binary_search(&row, &key)
            );
        }
        println!("}}");
    }
}

fn check_row(name: &str, args: &str, expected: &[i32], pivot: Option<usize>) {
    println!("    {{");
    println!("        let row = input.clone()");
    let call = format!("{name}(mut row{args})");
    if let Some(index) = pivot {
        println!("        assert {call} == {index}");
    } else {
        println!("        {call}");
    }
    for (i, value) in expected.iter().enumerate() {
        println!("        assert row[{i}] == {value}");
    }
    println!("    }}");
}


fn trial_division_wide() {
    let cases = [
        0i128,
        1,
        9,
        -9,
        10,
        11,
        33,
        2003,
        100001,
        (1i128 << 100) * 81 * 35,
        -((1i128 << 100) * 81 * 35),
        (1i128 << 96) * 17,
    ];
    println!("test \"trial division wide inputs\" {{");
    for (case_index, case) in cases.iter().enumerate() {
        let factors = the_algorithms_rust::math::trial_division(*case);
        println!(
            "    let r{case_index} = trial_division({})",
            words(*case as u128)
        );
        println!("    assert r{case_index}.len() == {}", factors.len());
        for (index, factor) in factors.iter().enumerate() {
            let bits = *factor as u128;
            println!(
                "    assert r{case_index}[{index}].0 == {}u64 && r{case_index}[{index}].1 == {}u64",
                bits as u64,
                bits >> 64
            );
        }
    }
    println!("}}");
}

fn signed_wide_recovered() {
    println!("test \"recovered signed wide bodies\" {{");
    // 1 is the smallest accepted input and 8 is the largest Sylvester
    // number still representable in i128; 9 overflows in Rust.
    for number in 1..=8 {
        check_words(
            &format!("sylvester({number})"),
            the_algorithms_rust::math::sylvester(number) as u128,
        );
    }
    // m = 1 is the non-panicking boundary of the helper. The public
    // Fibonacci wrapper needs m >= 2 because it reduces n by the period.
    for m in [1i64, 2, 3, 10] {
        let (length, sequence) = get_pisano_sequence_and_period(m);
        println!("    let pisano{m} = get_pisano_sequence_and_period({m})");
        check_words(&format!("pisano{m}.0"), length as u128);
        println!("    assert pisano{m}.1.len() == {}", sequence.len());
        for (index, value) in sequence.iter().enumerate() {
            println!("    let entry = pisano{m}.1[{index}]");
            check_words("entry", *value as u128);
        }
    }
    for m in [2i64, 3, 10] {
        for n in [0i64, 1, 2, 10, 100, i64::MAX] {
            check_words(
                &format!("nth_fibonacci_number_modulo_m({n}, {m})"),
                the_algorithms_rust::dynamic_programming::nth_fibonacci_number_modulo_m(n, m)
                    as u128,
            );
        }
    }
    println!("}}");
}

fn wide_fibonacci() {
    use the_algorithms_rust::dynamic_programming::{
        binary_lifting_fibonacci, classical_fibonacci, fibonacci, logarithmic_fibonacci, matrix_fibonacci,
        memoized_fibonacci, recursive_fibonacci,
    };
    println!("test \"integer partitions with wide indexed updates\" {{");
    for n in [1, 2, 5, 7, 100, 500] {
        let expected = the_algorithms_rust::dynamic_programming::partition(n);
        check_words(&format!("partition({n})"), expected);
    }
    println!("}}");
    for n in 0..=186 {
        if n % 10 == 0 {
            println!("test \"Fibonacci from {n}\" {{");
        }
        check_words(&format!("classical_fibonacci({n})"), classical_fibonacci(n));
        check_words(&format!("memoized_fibonacci({n})"), memoized_fibonacci(n));
        check_words(
            &format!("logarithmic_fibonacci({n})"),
            logarithmic_fibonacci(n),
        );
        // These functions also compute F(n + 1), which overflows at n = 186.
        if n < 186 {
            check_words(
                &format!("binary_lifting_fibonacci({n})"),
                binary_lifting_fibonacci(n as u32),
            );
            check_words(&format!("matrix_fibonacci({n})"), matrix_fibonacci(n));
            check_words(&format!("fibonacci({n})"), fibonacci(n));
            check_words(&format!("recursive_fibonacci({n})"), recursive_fibonacci(n));
            check_words(
                &format!("_recursive_fibonacci({n}, {}, {})", words(0), words(1)),
                _recursive_fibonacci(n, 0, 1),
            );
            let (first, second) = _logarithmic_fibonacci(n);
            println!("    let consecutive = _logarithmic_fibonacci({n})");
            check_words("consecutive.0", first);
            check_words("consecutive.1", second);
        }
        if n % 10 == 9 || n == 186 {
            println!("}}");
        }
    }
}

mod sudoku {
    include!("sudoku.rs");

    pub fn compare() {
        let full: [[u8; 9]; 9] =
            std::array::from_fn(|r| std::array::from_fn(|c| ((3 * r + r / 3 + c) % 9 + 1) as u8));
        let mut partial = full;
        for i in 0..9 {
            partial[i][i] = 0;
        }
        let mut impossible = full;
        impossible[0][0] = 0;
        impossible[0][1] = 1;
        for (i, input) in [full, partial, impossible].into_iter().enumerate() {
            println!("test \"Sudoku {i}\" {{");
            println!("    let board: [[u8; 9]; 9] = {input:?}");
            let mut solver = SudokuSolver::new(input);
            println!("    let solver = SudokuSolver {{ board: board }}");
            println!(
                "    assert backtracking__sudoku__SudokuSolver_solve(mut solver) == {}",
                solver.solve()
            );
            println!("    let expected: [[u8; 9]; 9] = {:?}", solver.board);
            println!(
                "    for r in 0..9 {{ for c in 0..9 {{ assert solver.board[r][c] == expected[r][c] }} }}"
            );
            if let Some(result) = sudoku_solver(&input) {
                assert_eq!(result, solver.board);
                println!(
                    "    match sudoku_solver(board) {{ .Some(out) => {{ for r in 0..9 {{ for c in 0..9 {{ assert out[r][c] == expected[r][c] }} }} }}, .None => {{ assert false }} }}"
                );
            } else {
                println!("    assert sudoku_solver(board).is_none()");
            }
            println!("}}");
        }
    }
}

fn mutable_owned_accumulator_results() {
    println!("test \"naive Levenshtein mutable matrix\" {{");
    for (left, right) in [
        ("", ""),
        ("", "abc"),
        ("kitten", "sitting"),
        ("café", "cafe"),
        ("東京", "京都"),
        ("e\u{301}", "é"),
    ] {
        let expected = the_algorithms_rust::string::naive_levenshtein_distance(left, right);
        println!("    assert naive_levenshtein_distance(\"{left}\", \"{right}\") == {expected}");
    }
    println!("}}");

    println!("test \"rod cutting mutable accumulator\" {{");
    for prices in [
        vec![],
        vec![1usize],
        vec![1, 5, 8, 9, 10],
        vec![3, 5, 8, 9, 10, 17, 17, 20],
        vec![2, 7, 3, 9, 4],
    ] {
        let expected = the_algorithms_rust::dynamic_programming::rod_cut(&prices);
        println!("    assert rod_cut({prices:?}) == {expected}");
    }
    println!("}}");

    for (case, (capacity, weights, values)) in [
        (5usize, vec![2usize, 3, 4], vec![3usize, 4, 5]),
        (7, vec![1, 3, 4, 5], vec![1, 4, 5, 7]),
        (4, vec![4, 2, 3], vec![5, 3, 4]),
    ]
    .into_iter()
    .enumerate()
    {
        let matrix = generate_knapsack_matrix(capacity, &weights, &values);
        println!("test \"knapsack matrix mutable accumulator {case}\" {{");
        println!("    let matrix = generate_knapsack_matrix({capacity}, {weights:?}, {values:?})");
        println!("    assert matrix.len() == {}", matrix.len());
        for (row, expected) in matrix.iter().enumerate() {
            println!("    assert matrix[{row}].len() == {}", expected.len());
            for (column, value) in expected.iter().enumerate() {
                println!("    assert matrix[{row}][{column}] == {value}");
            }
        }
        println!("}}");
    }

    for (case, (capacity, items)) in [
        (5usize, vec![(2usize, 3usize), (3, 4), (4, 5)]),
        (7, vec![(1, 1), (3, 4), (4, 5), (5, 7)]),
        (4, vec![(4, 5), (2, 3), (3, 4)]),
    ]
    .into_iter()
    .enumerate()
    {
        let rust_items: Vec<Item> = items
            .iter()
            .map(|&(weight, value)| Item { weight, value })
            .collect();
        let solution = knapsack(capacity, rust_items);
        println!("test \"knapsack mutable matrix {case}\" {{");
        let blood_items = items
            .iter()
            .map(|(weight, value)| format!("Item {{ weight: {weight}, value: {value} }}"))
            .collect::<Vec<_>>()
            .join(", ");
        println!("    let result = knapsack({capacity}, move [{blood_items}])");
        println!("    assert result.optimal_profit == {}", solution.optimal_profit);
        println!("    assert result.total_weight == {}", solution.total_weight);
        println!("    assert result.item_indices == {:?}", solution.item_indices);
        println!("}}");
    }

    for (case, (lag, cmndf, rate)) in [
        (1usize, vec![1.0f64, 0.25, 0.5], 1000.0f64),
        (2, vec![1.0, 0.8, 0.2, 0.4], 44100.0),
        (0, vec![0.5, 0.7], 8000.0),
        (1, vec![1.0, 1.0, 1.0], 16000.0),
    ]
    .into_iter()
    .enumerate()
    {
        let interpolation = parabolic_interpolation(lag, &cmndf).to_bits();
        let result = YinResult {
            sample_rate: rate,
            best_lag: lag,
            cmndf: cmndf.clone(),
        };
        let frequency = result.get_frequency_with_interpolation().to_bits();
        println!("test \"yin interpolation mutable ordering {case}\" {{");
        println!("    assert (parabolic_interpolation({lag}, {cmndf:?})).to_bits() == {interpolation}");
        println!("    let result = YinResult {{ sample_rate: {rate:?}, best_lag: {lag}, cmndf: {cmndf:?} }}");
        println!("    assert (signal_analysis__yin__YinResult_get_frequency_with_interpolation(result)).to_bits() == {frequency}");
        println!("}}");
    }
}

fn generic_slice_clones() {
    use the_algorithms_rust::{
        general::{heap_permute, permute, steinhaus_johnson_trotter_permute},
        sorting::gnome_sort,
    };

    #[derive(Debug)]
    struct Stamp(i32);
    impl Clone for Stamp {
        fn clone(&self) -> Self {
            Self(self.0 + 1)
        }
    }
    println!("struct CloneStamp {{ n: i32 }}");
    println!("impl BaTrait_std_clone_Clone for CloneStamp {{");
    println!("    fn clone_op(arg0: CloneStamp) -> CloneStamp {{ CloneStamp {{ n: arg0.n + 1 }} }}");
    println!("    fn clone_from(mut dst: Self, src: Self) -> () {{ dst = CloneStamp {{ n: src.n + 1 }} }}");
    println!("}}");
    for (case, input) in [vec![], vec![4], vec![3, -2, 3], vec![2, 1, 4, 3]].iter().enumerate() {
        let n = input.len();
        let sorted = gnome_sort(input);
        let stamps: Vec<_> = input.iter().copied().map(Stamp).collect();
        let values = input.iter().map(|x| format!("CloneStamp {{ n: {x} }}")).collect::<Vec<_>>();
        println!("test \"generic slice clones {case}\" {{");
        println!("    let numbers: Vec<i32> = {input:?}");
        println!("    let sorted = gnome_sort<i32>(numbers)");
        println!("    assert sorted.len() == {n}u64");
        println!("    let source: Vec<CloneStamp> = [{}]", values.join(", "));
        let mut direct = Vec::new();
        if n != 0 {
            let mut items: Vec<_> = input.iter().copied().map(Stamp).collect();
            typed_external::original_naive::permute_recurse(&mut items, n, &mut direct);
            println!("    let items = source.clone()");
            println!("    let direct: Vec<Vec<CloneStamp>> = []");
            println!("    permute_recurse<CloneStamp>(mut items, {n}, mut direct)");
            for (i, item) in items.iter().enumerate() {
                println!("    assert items[{i}].n == {}", item.0);
            }
        }
        for (label, function, rows) in [
            ("heap", "heap_permute", heap_permute(&stamps)),
            ("naive", "permute_2", permute(&stamps)),
            ("sjt", "steinhaus_johnson_trotter_permute", steinhaus_johnson_trotter_permute(&stamps)),
            ("direct", "", direct),
        ] {
            if !function.is_empty() {
                println!("    let {label} = {function}<CloneStamp>(source)");
            } else if n == 0 {
                continue;
            }
            println!("    assert {label}.len() == {}u64", rows.len());
            for (i, row) in rows.iter().enumerate() {
                println!("    assert {label}[{i}].len() == {n}u64");
                for (j, item) in row.iter().enumerate() {
                    println!("    assert {label}[{i}][{j}].n == {}", item.0);
                }
            }
        }
        for (i, item) in sorted.iter().enumerate() {
            println!("    assert sorted[{i}] == {item}");
            println!("    assert source[{i}].n == {}", input[i]);
        }
        println!("}}");
    }
}

fn generic_merge_sorts() {
    use the_algorithms_rust::sorting::{
        binary_insertion_sort, bottom_up_merge_sort, tim_sort, top_down_merge_sort,
    };
    let long = (0..73).map(|i| (i * 17) % 29 - 8).collect();
    for (case, input) in [vec![], vec![4], vec![2, 2, 5, -3, 1, 2], long].iter().enumerate() {
        println!("test \"owned copies of mutable subranges {case}\" {{");
        for (label, sort) in [
            ("tim_sort", tim_sort::<i32> as fn(&mut [i32])),
            ("binary_insertion_sort", binary_insertion_sort::<i32>),
            ("top_down_merge_sort", top_down_merge_sort::<i32>),
            ("bottom_up_merge_sort", bottom_up_merge_sort::<i32>),
        ] {
            let mut expected = input.clone();
            sort(&mut expected);
            println!("    let {label}_data: Vec<i32> = {input:?}");
            println!("    {label}<i32>(mut {label}_data)");
            for (i, value) in expected.iter().enumerate() {
                println!("    assert {label}_data[{i}] == {value}");
            }
        }
        println!("}}");
    }
    let values = [0, 2, 4, -2, 2, 7];
    let mut merged = values;
    let mut window = values;
    typed_external::original_merge::merge(&mut merged, 3);
    typed_external::original_tim::merge(&mut window, 1, 2, 4);
    println!("test \"merge helpers preserve outside values\" {{");
    println!("    let merged: Vec<i32> = {values:?}");
    println!("    let window: Vec<i32> = {values:?}");
    println!("    merge_2<i32>(mut merged, 3)");
    println!("    merge_3<i32>(mut window, 1, 2, 4)");
    for (i, value) in merged.iter().enumerate() {
        println!("    assert merged[{i}] == {value}");
        println!("    assert window[{i}] == {}", window[i]);
    }
    println!("}}");
}

fn integer_formats_and_powers() {
    use the_algorithms_rust::bit_manipulation::binary_coded_decimal;
    use the_algorithms_rust::ciphers::{base16_decode, base16_encode};
    use the_algorithms_rust::conversions::hexadecimal_to_decimal;
    use the_algorithms_rust::math::{
        generate_perfect_numbers, get_mersenne_primes, is_mersenne_prime,
    };

    println!("test \"integers written into String accumulators\" {{");
    for n in [-1, 0, 7, 10, 809, i32::MAX] {
        println!("    assert binary_coded_decimal({n}) == {:?}", binary_coded_decimal(n));
    }
    for bytes in [vec![], vec![0], vec![1, 15, 16, 255], (0..=255u8).collect()] {
        println!("    assert base16_encode({bytes:?}) == {:?}", base16_encode(&bytes));
    }
    println!("}}");
    println!("test \"hexadecimal text to decimal\" {{");
    for input in [
        "",
        "0",
        "45",
        "2b3",
        "ABCDEF",
        "abcdef",
        "7fffffff",
        "ffffffffffffffff",
        "fffffffffffffffff",
        "xyz",
        "0xabc",
    ] {
        println!("    match (try hexadecimal_to_decimal({input:?})) {{");
        match hexadecimal_to_decimal(input) {
            Ok(value) => println!("        .Ok(x) => {{ assert x == {value}u64 }},"),
            Err(error) => println!("        .Err(e) => {{ assert e.value == {error:?} }},"),
        }
        println!("        _ => {{ assert false }}\n    }}");
    }
    println!("}}");
    println!("test \"base16 text decode\" {{");
    for input in ["", "00", "0001FF", "48656C6C6F", "486", "abcdef", "GG"] {
        println!("    match (try base16_decode({input:?})) {{");
        match base16_decode(input) {
            Ok(bytes) => {
                println!("        .Ok(x) => {{");
                println!("            assert x.len() == {}u64", bytes.len());
                for (index, byte) in bytes.iter().enumerate() {
                    println!("            assert x[{index}] == {byte}u8");
                }
                println!("        }},");
            }
            Err(error) => println!("        .Err(e) => {{ assert e.value == {error:?} }},"),
        }
        println!("        _ => {{ assert false }}\n    }}");
    }
    println!("}}");
    println!("test \"checked integer powers and perfect numbers\" {{");
    for n in 2..=13 {
        println!("    assert is_mersenne_prime({n}) == {}", is_mersenne_prime(n));
    }
    // Every positive limit starts at n = 1 and underflows n - 2 in debug Rust.
    println!("    assert get_mersenne_primes(0).len() == {}", get_mersenne_primes(0).len());
    println!("    provide {{ BaFfi }} {{");
    for n in [0, 5, 6, 28, 495, 496, 8128] {
        let values = generate_perfect_numbers(n);
        println!("        let numbers{n} = generate_perfect_numbers({n})");
        println!("        assert numbers{n}.len() == {}", values.len());
        for (index, value) in values.iter().enumerate() {
            println!("        assert numbers{n}[{index}] == {value}");
        }
    }
    println!("    }}");
    println!("}}");
}

fn algorithm_constructors_and_slices() {
    use the_algorithms_rust::data_structures::{Heap, VebTree};
    for (kind, mut heap) in [("min", Heap::<i32>::new_min()), ("max", Heap::<i32>::new_max())] {
        println!("test \"{kind} heap comparator\" {{");
        println!("    let h = data_structures__heap__Heap_T__new_{kind}<i32>()");
        println!("    assert data_structures__heap__Heap_T__is_empty<i32>(h) == {}", heap.is_empty());
        println!("    let compare = h.comparator");
        for (a, b) in [(1, 2), (3, -5), (4, 4)] {
            heap.add(a);
            heap.add(b);
            let first = heap.pop().unwrap();
            heap.pop().unwrap();
            println!("    assert compare({a}, {b}) == {}", first == a && a != b);
        }
        println!("}}");
    }
    for n in [0, 1, 2, 3, 8, 9, 17] {
        let tree = VebTree::new(n);
        println!("test \"VebTree size {n}\" {{");
        let prefix = "data_structures__veb_tree__VebTree_";
        println!("    let tree = {prefix}new({n}u32)");
        println!("    assert {prefix}min(tree) == {}u32", tree.min());
        println!("    assert {prefix}max(tree) == {}u32", tree.max());
        println!("    assert {prefix}empty(tree) == {}", tree.empty());
        println!("    assert tree.size == {}u32", n.next_power_of_two());
        println!("}}");
    }
    for (i, mut data) in [vec![], vec![0], vec![9, 0, 9, 7, 16], vec![1024, 5, 256, 1]].into_iter().enumerate() {
        println!("test \"radix sort {i}\" {{");
        println!("    let values: Vec<u64> = {data:?}");
        the_algorithms_rust::sorting::radix_sort(&mut data);
        println!("    radix_sort(mut values)");
        println!("    assert values == {data:?}");
        println!("}}");
    }
    println!("test \"palindrome inclusive boundaries\" {{");
    for input in ["", "a", "abc", "abba", "aaaaa", "abacaba", "12344321x"] {
        let expected = the_algorithms_rust::string::manacher(input.to_owned());
        println!("    assert manacher({input:?}) == {expected:?}");
    }
    println!("}}");
    println!("test \"postfix numeric parsing and errors\" {{");
    for input in ["", "1", "+17 -5 +", "4 7 -", "6 2 / 5 *", "1\t2\n+", "1 0 /", "1 ?", "2 3 ?", "1 2", "9223372036854775808"] {
        let call = format!("try evaluate_postfix({input:?})");
        match the_algorithms_rust::math::evaluate_postfix(input) {
            Ok(n) => println!("    assert match ({call}) {{ .Ok(n) => n == {n}, _ => false }}"),
            Err(e) => println!("    assert match ({call}) {{ .Err(e) => e.value is .{e:?}, _ => false }}"),
        }
    }
    println!("}}");
}

fn algorithm_services() {
    let mut values = [3i32, 1, 2];
    the_algorithms_rust::sorting::bogo_sort(&mut values);
    let result = the_algorithms_rust::math::log(2u32, 8u32, 1e-8);
    println!(r#"layer SortTime: BaClock {{
    fn since_unix_epoch() -> std.Result<BaDuration, BaDurationError> {{
        .Ok(BaDuration {{ secs: 17u64, nanos: 451000000u32 }})
    }}
}}
test "generic sort with a supplied clock" {{
    provide {{ SortTime }} {{
        let values: [i32; 3] = [3, 1, 2]
        bogo_sort<i32>(mut values)
        assert values == {values:?}
    }}
}}
service InspectLog {{ fn verify(); }}
layer LogOutput: BaStdout, InspectLog {{
    let count: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn write(text: str) {{
        assert text == "Log does not support negative argument or negative base.\n"
        assert count.fetch_add(1u64, std.sync.Ordering.AcqRel) == 0
    }}
    fn verify() {{ assert count.load(std.sync.Ordering.Acquire) == 1 }}
}}
test "generic logarithm reports an invalid base" {{
    provide {{ BaFfi, LogOutput }} {{
        assert log<u32, u32>(2u32, 8u32, 0.00000001f64).to_bits() == {}u64
        let invalid = log<u32, u32>(0u32, 8u32, 0.00000001f64)
        assert invalid != invalid
        InspectLog.verify()
    }}
}}"#, result.to_bits());
}

fn algorithms() {
    algorithm_services();
    println!("test \"greedy change with descending scalar comparisons\" {{");
    for (coins, amount) in [
        (&[][..], 12),
        (&[1, 5, 2], 0),
        (&[5, 1, 5, 2], 17),
        (&[7, 4], 10),
        (&[2, 10, 5, 1, 50, 20, 100, 500], 987),
    ] {
        let change = the_algorithms_rust::greedy::find_minimum_change(coins, amount);
        println!("    assert find_minimum_change({coins:?}, {amount}) == {change:?}");
    }
    println!("}}");
    algorithm_constructors_and_slices();
    integer_formats_and_powers();
    generic_slice_clones();
    generic_merge_sorts();
    println!("test \"local tuple step\" {{");
    for x in (-16..=16).filter(|&x| x != 0) {
        println!(
            "    assert mod_inverse_2({x}, 17) == {}",
            mod_inverse(x, 17)
        );
    }
    println!("}}");
    sudoku::compare();
    wide_fibonacci();
    signed_wide_recovered();
    trial_division_wide();
    let words = [
        "", "a", "aa", "kitten", "sitting", "café", "東京", "e\u{301}",
    ];
    println!("test \"Optimized Levenshtein distance\" {{");
    for left in words {
        for right in words {
            let distance = the_algorithms_rust::string::optimized_levenshtein_distance(left, right);
            println!(
                "    assert optimized_levenshtein_distance(\"{left}\", \"{right}\") == {distance}"
            );
        }
    }
    println!("}}");
    use the_algorithms_rust::conversions::{
        EnergyUnit, VolumeUnit, convert_energy, convert_volume,
    };
    use the_algorithms_rust::dynamic_programming::snail;
    let energy = [
        EnergyUnit::WattSecond,
        EnergyUnit::NewtonMeter,
        EnergyUnit::KilowattHour,
        EnergyUnit::CalorieIT,
    ];
    let volume = [
        VolumeUnit::CubicMeter,
        VolumeUnit::Liter,
        VolumeUnit::Milliliter,
        VolumeUnit::CubicFoot,
    ];
    println!("test \"Unit conversions\" {{");
    for from in energy {
        for to in energy {
            let bits = convert_energy(2.5, from, to).to_bits();
            println!("    assert convert_energy(2.5, .{from:?}, .{to:?}).to_bits() == {bits}");
        }
    }
    for from in volume {
        for to in volume {
            let bits = convert_volume(2.5, from, to).to_bits();
            println!("    assert convert_volume(2.5, .{from:?}, .{to:?}).to_bits() == {bits}");
        }
    }
    println!("}}");
    // The pinned Rust implementation underflows max_col on a 4x1 matrix.
    for (rows, columns) in [(1, 4), (4, 2), (3, 3), (3, 5)] {
        let matrix: Vec<Vec<i32>> = (0..rows)
            .map(|r| (0..columns).map(|c| r * columns + c).collect())
            .collect();
        let expected = snail(&matrix);
        println!("test \"Spiral {rows} x {columns}\" {{");
        println!("    let matrix: Vec<Vec<i32>> = {matrix:?}");
        println!("    let actual = snail(matrix)");
        println!("    assert actual.len() == {}", expected.len());
        for (i, value) in expected.iter().enumerate() {
            println!("    assert actual[{i}] == {value}");
        }
        println!("}}");
    }
    use the_algorithms_rust::dynamic_programming::{
        catalan_numbers, last_digit_of_the_sum_of_nth_fibonacci_number as fibonacci_digit,
    };
    use the_algorithms_rust::{
        financial::payback,
        machine_learning::{classify, mae_loss, mse_loss},
        math::lagrange_polynomial_interpolation,
        sorting::counting_sort,
    };
    let points = vec![(0.0, 1.0), (1.0, 3.0), (2.0, 9.0)];
    for n in -8i32..=8 {
        let x = n as f64;
        let a = [-6.0, x, 2.0];
        let b = [1.0, -1.0, 3.0];
        println!("test \"Iterators {n}\" {{");
        println!("    let a: [f64; 3] = {a:?}");
        println!("    let b: [f64; 3] = {b:?}");
        println!(
            "    assert mae_loss(a, b).to_bits() == {}",
            mae_loss(&a, &b).to_bits()
        );
        println!(
            "    assert mse_loss(a, b).to_bits() == {}",
            mse_loss(&a, &b).to_bits()
        );
        let class = classify(&a, 0.0, &b).unwrap();
        println!("    assert classify(a, 0.0, b).unwrap_or(0.0f64) == {class:?}f64");
        match payback(&a) {
            Some(year) => println!("    assert payback(a).unwrap_or(99) == {year}"),
            None => println!("    assert payback(a).is_none()"),
        }
        let y = lagrange_polynomial_interpolation(x, &points);
        println!("    let points: Vec<(f64, f64)> = {points:?}");
        println!(
            "    assert lagrange_polynomial_interpolation({x:?}, points).to_bits() == {}",
            y.to_bits()
        );
        let mut data = [n.unsigned_abs(), 3, 1, 0, 3];
        println!("    let data: [u32; 5] = {data:?}");
        println!("    counting_sort(mut data, 8)");
        counting_sort(&mut data, 8);
        for (index, expected) in data.iter().enumerate() {
            println!("    assert data[{index}] == {expected}");
        }
        println!("}}");
    }
    for n in [0, 1, 2, 5, 12, 20] {
        let expected = catalan_numbers(n);
        println!("test \"Sequences {n}\" {{");
        println!("    let values = catalan_numbers({n})");
        println!("    assert values.len() == {}", expected.len());
        for (i, value) in expected.iter().enumerate() {
            println!("    assert values[{i}] == {value}");
        }
        let digit = fibonacci_digit(n as i64);
        println!("    assert last_digit_of_the_sum_of_nth_fibonacci_number({n}) == {digit}");
        println!("}}");
    }
}

fn integer_cases<T: libm::support::Int>(name: &str, max: T, min: T, width: u32)
where
    T::Unsigned: std::fmt::Display,
{
    let zero = T::from_bool(false);
    let one = T::from_bool(true);
    let two = one.wrapping_add(one);
    let cases = [
        (max, one, width, max),
        (min, one, width + 1, one),
        (zero, max, u32::MAX, two),
        (max, min, width - 1, max.wrapping_sub(one)),
    ];
    for (i, (x, y, shift, positive)) in cases.into_iter().enumerate() {
        println!("test \"{name} case {i}\" {{");
        let flag = i % 2 == 0;
        println!("    assert {name}_is_zero({x}) == {}", x.is_zero());
        println!(
            "    assert {name}_from_bool({flag}) == {}",
            T::from_bool(flag)
        );
        println!("    assert {name}_abs_diff({x}, {y}) == {}", x.abs_diff(y));
        println!(
            "    assert {name}_wrapping_neg({x}) == {}",
            x.wrapping_neg()
        );
        println!(
            "    assert {name}_leading_zeros({x}) == {}",
            x.leading_zeros()
        );
        println!(
            "    assert {name}_ilog2({positive}) == {}",
            positive.ilog2()
        );
        for (op, result) in [
            ("logical_shr", x.logical_shr(shift)),
            ("wrapping_shr", x.wrapping_shr(shift)),
            ("wrapping_shl", x.wrapping_shl(shift)),
            ("rotate_left", x.rotate_left(shift)),
        ] {
            println!("    assert {name}_{op}({x}, {shift}) == {result}");
        }
        for (op, result) in [
            ("wrapping_add", x.wrapping_add(y)),
            ("wrapping_sub", x.wrapping_sub(y)),
            ("wrapping_mul", x.wrapping_mul(y)),
        ] {
            println!("    assert {name}_{op}({x}, {y}) == {result}");
        }
        for (op, result) in [
            ("checked_add", x.checked_add(y)),
            ("checked_sub", x.checked_sub(y)),
        ] {
            println!("    let {op} = {name}_{op}({x}, {y})");
            match result {
                Some(v) => println!("    assert {op}.is_some() && {op}.unwrap_or(0) == {v}"),
                None => println!("    assert {op}.is_none()"),
            }
        }
        for (op, (value, overflow)) in [
            ("overflowing_add", x.overflowing_add(y)),
            ("overflowing_sub", x.overflowing_sub(y)),
        ] {
            println!("    let {op} = {name}_{op}({x}, {y})");
            println!("    assert {op}.0 == {value} && {op}.1 == {overflow}");
        }
        println!("}}");
    }
}

fn halves<H: libm::support::HInt>(small: &str, large: &str, inputs: [H; 4], wide: [H::D; 4])
where
    H::D: std::fmt::Display,
{
    use libm::support::DInt;
    println!("test \"{small} and {large} conversions\" {{");
    for (i, (x, full)) in inputs.into_iter().zip(wide).enumerate() {
        let y = inputs[3 - i];
        println!("    assert {large}_lo({full}) == {}", full.lo());
        println!("    assert {large}_hi({full}) == {}", full.hi());
        println!("    assert {small}_widen({x}) == {}", x.widen());
        println!("    assert {small}_widen_hi({x}) == {}", x.widen_hi());
        println!("    assert {small}_zero_widen({x}) == {}", x.zero_widen());
        println!(
            "    assert {small}_widen_mul({x}, {y}) == {}",
            x.widen_mul(y)
        );
        println!(
            "    assert {small}_zero_widen_mul({x}, {y}) == {}",
            x.zero_widen_mul(y)
        );
    }
    println!("}}");
}

fn rounding() {
    use libm::support::{Float, FpResult, Status};
    macro_rules! check {
        ($ty:ident, $suffix:literal, $sign:ident, $even:ident, $wrapper:ident, $($name:ident => $entry:ident),+) => {{
            let ty = stringify!($ty);
            let half = 0.5 as $ty;
            for (i, x) in [
                0.0, -0.0, half, -half, half.next_down(), half.next_up(),
                1.0, -1.0, 1.25, -1.25, 2.5, -2.5, $ty::from_bits(1),
                -$ty::from_bits(1), $ty::MIN_POSITIVE, $ty::MAX,
                $ty::NEG_INFINITY, $ty::INFINITY, $ty::NAN, -$ty::NAN,
            ].into_iter().enumerate() {
                println!("test \"{ty} rounding {i}\" {{");
                let arg = format!("{ty}.from_bits({})", x.to_bits());
                let even = libm::$even(x).to_bits();
                let wrapper = libm::Libm::<$ty>::$wrapper(x).to_bits();
                println!("    assert {}({arg}).to_bits() == {even}", stringify!($even));
                println!("    assert libm_helper__Libm_{ty}__{}({arg}).to_bits() == {wrapper}", stringify!($wrapper));
                $(
                    let op = stringify!($name);
                    let result = libm::$entry(x).to_bits();
                    let wrapper = libm::Libm::<$ty>::$name(x).to_bits();
                    println!("    assert {op}{}({arg}).to_bits() == {result}", $suffix);
                    println!("    assert libm_helper__Libm_{ty}__{op}({arg}).to_bits() == {wrapper}");
                )+
                for (op, result) in [
                    ("ceil", ceil_status(x)), ("floor", floor_status(x)), ("trunc", trunc_status(x)),
                ] {
                    let bits = result.val.to_bits();
                    let flag = if result.status == Status::OK { 0 } else {
                        assert_eq!(result.status, Status::INEXACT);
                        32
                    };
                    println!("    let {op}Result = {op}_status__{ty}({arg})");
                    println!("    assert {op}Result.val.to_bits() == {bits}");
                    println!("    assert {op}Result.status.field0 == {flag}");
                }
                for y in [0.0, -0.0, $ty::NAN, -$ty::NAN] {
                    let args = format!("{arg}, {ty}.from_bits({})", y.to_bits());
                    for (name, result) in [
                        (format!("copysign{}", $suffix), libm::$sign(x, y)),
                        (format!("libm_helper__Libm_{ty}__copysign"), libm::Libm::<$ty>::copysign(x, y)),
                        (format!("{ty}_copysign"), Float::copysign(x, y)),
                    ] {
                        println!("    assert {name}({args}).to_bits() == {}", result.to_bits());
                    }
                }
                println!("}}");
            }
        }};
    }
    check!(f32, "f", copysignf, roundevenf, roundeven, ceil => ceilf, floor => floorf, round => roundf, trunc => truncf);
    // The pinned f64 wrapper is spelled roundevem upstream.
    check!(f64, "_2", copysign, roundeven, roundevem, ceil => ceil, floor => floor, round => round, trunc => trunc);

    println!("test \"gamma argument reduction\" {{");
    for i in 0..64 {
        let x = i as f64 / 16.0;
        for (name, value) in [("sinpi", sinpi(x)), ("sin_pi", sin_pi(x))] {
            println!("    assert {name}({x}f64).to_bits() == {}", value.to_bits());
        }
        println!(
            "    assert sin_pi_2({x}f32).to_bits() == {}",
            sin_pi_2(x as f32).to_bits()
        );
    }
    println!("}}");

    let prefix = "math__support__env";
    let status_bits = |flags: Status| {
        u8::from(flags.overflow()) * 8
            + u8::from(flags.underflow()) * 16
            + u8::from(flags.inexact()) * 32
    };
    for (bits, mut flags) in [
        (0, Status::OK),
        (8, Status::OVERFLOW),
        (16, Status::UNDERFLOW),
        (32, Status::INEXACT),
    ] {
        println!("test \"status flags {bits}\" {{");
        println!("    let flags = Status {{ field0: {bits} }}");
        for (method, result) in [
            ("overflow", flags.overflow()),
            ("underflow", flags.underflow()),
            ("inexact", flags.inexact()),
        ] {
            println!("    assert {prefix}__Status_{method}(flags) == {result}");
        }
        for enabled in [true, false] {
            flags.set_underflow(enabled);
            println!("    {prefix}__Status_set_underflow(mut flags, {enabled})");
            println!("    assert flags.field0 == {}", status_bits(flags));
            flags.set_inexact(enabled);
            println!("    {prefix}__Status_set_inexact(mut flags, {enabled})");
            println!("    assert flags.field0 == {}", status_bits(flags));
        }
        let ok = FpResult::ok(bits);
        assert_eq!(ok.status, Status::OK);
        println!("    let res = {prefix}__FpResult_T__ok({bits}i32)");
        println!("    assert res.val == {} && res.status.field0 == 0", ok.val);
        println!("}}");
    }
}

fn floats() {
    rounding();
    macro_rules! compare_binary {
        ($ty:ident, $suffix:literal, $helper:ident, $($op:ident => $entry:ident => $wrapper:ident),+) => {{
            let values = [
                0.0, -0.0, -2.5, 1.25, $ty::from_bits(1), $ty::MAX,
                $ty::NEG_INFINITY, $ty::INFINITY, $ty::NAN,
            ];
            let ty = stringify!($ty);
            $(
                let op = stringify!($op);
                println!("test \"{ty} {op}\" {{");
                for x in values {
                    for y in values {
                        let args = format!("{ty}.from_bits({}), {ty}.from_bits({})", x.to_bits(), y.to_bits());
                        let expected = libm::$entry(x, y).to_bits();
                        let wrapper = libm::Libm::<$helper>::$wrapper(x, y).to_bits();
                        let helper = stringify!($helper);
                        let method = stringify!($wrapper);
                        println!("    assert {op}{}({args}).to_bits() == {expected}", $suffix);
                        println!("    assert libm_helper__Libm_{helper}__{method}({args}).to_bits() == {wrapper}");
                    }
                }
                println!("}}");
            )+
        }};
    }
    compare_binary!(f32, "f", f32,
        fdim => fdimf => fdim, fmin => fminf => fmin, fmax => fmaxf => fmax,
        fmod => fmodf => fmod);
    // libm declares both widths of these four operations on Libm<f64>.
    compare_binary!(f32, "f", f64,
        fminimum => fminimumf => fminimumf, fmaximum => fmaximumf => fmaximumf,
        fminimum_num => fminimum_numf => fminimum_numf,
        fmaximum_num => fmaximum_numf => fmaximum_numf);
    compare_binary!(f64, "_2", f64,
        fdim => fdim => fdim, fmin => fmin => fmin, fmax => fmax => fmax,
        fmod => fmod => fmod,
        fminimum => fminimum => fminimum, fmaximum => fmaximum => fmaximum,
        fminimum_num => fminimum_num => fminimum_num,
        fmaximum_num => fmaximum_num => fmaximum_num);

    macro_rules! scale {
        ($ty:ident, $scalbn:ident, $ldexp:ident, $entry:literal) => {{
            let ty = stringify!($ty);
            for x in [
                0.0,
                -0.0,
                1.0,
                -1.5,
                $ty::from_bits(1),
                $ty::MIN_POSITIVE,
                $ty::MAX,
                $ty::NEG_INFINITY,
                $ty::INFINITY,
                $ty::NAN,
            ] {
                let bits = x.to_bits();
                println!("test \"{ty} scale bits {bits}\" {{");
                for n in [-2000, -1022, -126, -1, 0, 1, 127, 1023, 2000] {
                    let args = format!("{ty}.from_bits({bits}), {n}");
                    for (op, expected) in [
                        ($entry, libm::$scalbn(x, n)),
                        (stringify!($ldexp), libm::$ldexp(x, n)),
                    ] {
                        println!(
                            "    assert {op}({args}).to_bits() == {}",
                            expected.to_bits()
                        );
                    }
                    for (op, expected) in [
                        ("scalbn", libm::Libm::<$ty>::scalbn(x, n)),
                        ("ldexp", libm::Libm::<$ty>::ldexp(x, n)),
                    ] {
                        println!(
                            "    assert libm_helper__Libm_{ty}__{op}({args}).to_bits() == {}",
                            expected.to_bits()
                        );
                    }
                }
                println!("}}");
            }
        }};
    }
    scale!(f32, scalbnf, ldexpf, "scalbnf");
    scale!(f64, scalbn, ldexp, "scalbn_2");

    macro_rules! signs {
        ($ty:ident, $abs:ident, $entry:literal, $erfc:ident, $inner:literal) => {{
            let ty = stringify!($ty);
            println!("test \"{ty} signs and absolute values\" {{");
            for x in [
                0.0,
                -0.0,
                -2.5,
                1.25,
                $ty::from_bits(1),
                -$ty::MAX,
                $ty::NEG_INFINITY,
                $ty::INFINITY,
                $ty::NAN,
                -$ty::NAN,
            ] {
                let arg = format!("{ty}.from_bits({})", x.to_bits());
                let negative = Float::is_sign_negative(x);
                println!("    assert {ty}_is_sign_negative({arg}) == {negative}");
                for (function, result) in [
                    ($entry.to_string(), libm::$abs(x)),
                    (format!("{ty}_abs"), Float::abs(x)),
                    (
                        format!("libm_helper__Libm_{ty}__fabs"),
                        libm::Libm::<$ty>::fabs(x),
                    ),
                ] {
                    println!(
                        "    assert {function}({arg}).to_bits() == {}",
                        result.to_bits()
                    );
                }
            }
            // In this interval erfc delegates directly to the private erfc1.
            for i in 54..80 {
                let x = i as $ty / 64.0;
                let expected = libm::$erfc(x).to_bits();
                println!(
                    "    assert {}({ty}.from_bits({})).to_bits() == {expected}",
                    $inner,
                    x.to_bits()
                );
            }
            println!("}}");
        }};
    }
    signs!(f32, fabsf, "fabsf", erfcf, "erfc1_2");
    signs!(f64, fabs, "fabs_2", erfc, "erfc1");
    println!("test \"Binary logarithm\" {{");
    for x in [
        0.0f64,
        -0.0,
        f64::from_bits(1),
        f64::MIN_POSITIVE,
        0.5,
        1.0,
        1.5,
        2.0,
        3.0,
        10.0,
        f64::MAX,
        f64::INFINITY,
    ] {
        let bits = x.to_bits();
        for (name, result) in [
            ("log2", libm::log2(x)),
            ("libm_helper__Libm_f64__log2", libm::Libm::<f64>::log2(x)),
        ] {
            println!(
                "    assert {name}(f64.from_bits({bits})).to_bits() == {}",
                result.to_bits()
            );
        }
    }
    println!("}}");
    use libm::support::{DFloat, Float, HFloat};
    println!("test \"float bit conversions\" {{");
    for bits32 in [
        0u32,
        1,
        0x007f_ffff,
        0x0080_0000,
        0x3f80_0000,
        0x7f7f_ffff,
        0x7f80_0000,
        0xff80_0000,
        0x7fc0_0001,
        0x7f80_0001,
        0x8000_0000,
        0xffff_ffff,
    ] {
        let x = f32_from_bits(bits32);
        let roundtrip = f32_to_bits(x);
        println!(
            "    assert f32_from_bits_2({bits32}).to_bits() == {}",
            x.to_bits()
        );
        println!("    assert f32_to_bits_2(f32.from_bits({bits32})) == {roundtrip}");
    }
    for bits64 in [
        0u64,
        1,
        0x000f_ffff_ffff_ffff,
        0x0010_0000_0000_0000,
        0x3ff0_0000_0000_0000,
        0x7fef_ffff_ffff_ffff,
        0x7ff0_0000_0000_0000,
        0xfff0_0000_0000_0000,
        0x7ff8_0000_0000_0001,
        0x7ff0_0000_0000_0001,
        0x8000_0000_0000_0000,
        0xffff_ffff_ffff_ffff,
    ] {
        let x = f64_from_bits(bits64);
        let roundtrip = f64_to_bits(x);
        println!(
            "    assert f64_from_bits_2({bits64}).to_bits() == {}",
            x.to_bits()
        );
        println!("    assert f64_to_bits_2(f64.from_bits({bits64})) == {roundtrip}");
    }
    println!("}}");
    println!("test \"gamma rational function\" {{");
    for x in [
        0.0,
        f64::from_bits(1),
        0.25,
        1.0,
        3.75,
        7.999,
        8.0,
        8.001,
        64.0,
        1024.0,
    ] {
        println!(
            "    assert s(f64.from_bits({})).to_bits() == {}",
            x.to_bits(),
            s(x).to_bits()
        );
    }
    println!("}}");
    println!("test \"float trait bit conversions\" {{");
    for x in [-0.0f32, f32::from_bits(1), f32::MAX, f32::INFINITY] {
        let bits = Float::to_bits(x);
        let roundtrip = <f32 as Float>::from_bits(bits).to_bits();
        let wide = HFloat::widen(x).to_bits();
        println!("    assert f32_to_bits(f32.from_bits({bits})) == {bits}");
        println!("    assert f32_from_bits({bits}).to_bits() == {roundtrip}");
        println!("    assert f32_widen(f32.from_bits({bits})).to_bits() == {wide}");
    }
    for x in [-0.0f64, f64::from_bits(1), f64::MAX, f64::INFINITY] {
        let bits = Float::to_bits(x);
        let roundtrip = <f64 as Float>::from_bits(bits).to_bits();
        let narrow = DFloat::narrow(x).to_bits();
        println!("    assert f64_to_bits(f64.from_bits({bits})) == {bits}");
        println!("    assert f64_from_bits({bits}).to_bits() == {roundtrip}");
        println!("    assert f64_narrow(f64.from_bits({bits})).to_bits() == {narrow}");
    }
    println!("}}");
    println!("test \"expm1 edge bits\" {{");
    for bits in [
        0u64,
        0x8000_0000_0000_0000,
        1,
        0x000f_ffff_ffff_ffff,
        0x0010_0000_0000_0000,
        0x3c90_0000_0000_0000,
        0x3ff0_0000_0000_0000,
        0xbff0_0000_0000_0000,
        0x4050_0000_0000_0000,
        0xc050_0000_0000_0000,
        0x7fef_ffff_ffff_ffff,
        0xffef_ffff_ffff_ffff,
        0x7ff0_0000_0000_0000,
        0xfff0_0000_0000_0000,
        0x7ff8_0000_0000_0001,
        0x7ff0_0000_0000_0001,
    ] {
        let x = f64::from_bits(bits);
        for (name, result) in [
            ("expm1", libm::expm1(x)),
            (
                "libm_helper__Libm_f64__expm1",
                libm::Libm::<f64>::expm1(x),
            ),
        ] {
            println!(
                "    assert {name}(f64.from_bits({bits})).to_bits() == {}",
                result.to_bits()
            );
        }
    }
    println!("}}");
    sqrt_chain();
}


fn sqrt_chain() {
    let mut bits32 = vec![
        0x0000_0000,
        0x8000_0000,
        0x0000_0001,
        0x007f_ffff,
        0x0080_0000,
        0x3f00_0000,
        0x3f80_0000,
        0x4000_0000,
        0x4080_0000,
        0xbf80_0000,
        0x7f7f_ffff,
        0x7f80_0000,
        0xff80_0000,
        0x7fc0_0001,
        0x7f80_0001,
        0xffc0_0001,
    ];
    let mut state32 = 0x1234_5671u32;
    for _ in 0..24 {
        state32 = state32.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        bits32.push(state32);
    }
    let mut bits64 = vec![
        0x0000_0000_0000_0000,
        0x8000_0000_0000_0000,
        0x0000_0000_0000_0001,
        0x000f_ffff_ffff_ffff,
        0x0010_0000_0000_0000,
        0x3fe0_0000_0000_0000,
        0x3ff0_0000_0000_0000,
        0x4000_0000_0000_0000,
        0x4010_0000_0000_0000,
        0xbff0_0000_0000_0000,
        0x7fef_ffff_ffff_ffff,
        0x7ff0_0000_0000_0000,
        0xfff0_0000_0000_0000,
        0x7ff8_0000_0000_0001,
        0x7ff0_0000_0000_0001,
        0xfff8_0000_0000_0001,
    ];
    let mut state64 = 0x1234_5678_9abc_def1u64;
    for _ in 0..24 {
        state64 = state64
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        bits64.push(state64);
    }

    macro_rules! unary {
        ($ty:ident, $bits:expr, $arch:literal, $public:literal, $sqrt:ident, $acos:ident, $asin:ident) => {{
            let ty = stringify!($ty);
            println!("test \"{ty} square root and inverse trig chain\" {{");
            for bits in $bits {
                let x = <$ty>::from_bits(bits);
                let arg = format!("{ty}.from_bits({bits})");
                for (name, result) in [
                    ($arch.to_string(), libm::$sqrt(x)),
                    ($public.to_string(), libm::$sqrt(x)),
                    (
                        format!("libm_helper__Libm_{ty}__sqrt"),
                        libm::Libm::<$ty>::sqrt(x),
                    ),
                    (stringify!($acos).to_string(), libm::$acos(x)),
                    (
                        format!("libm_helper__Libm_{ty}__acos"),
                        libm::Libm::<$ty>::acos(x),
                    ),
                    (stringify!($asin).to_string(), libm::$asin(x)),
                    (
                        format!("libm_helper__Libm_{ty}__asin"),
                        libm::Libm::<$ty>::asin(x),
                    ),
                ] {
                    println!(
                        "    assert {name}({arg}).to_bits() == {}",
                        result.to_bits()
                    );
                }
            }
            println!("}}");
        }};
    }
    unary!(f32, bits32.clone(), "sqrtf", "sqrtf_2", sqrtf, acosf, asinf);
    unary!(f64, bits64.clone(), "sqrt_2", "sqrt_3", sqrt, acos, asin);

    macro_rules! binary {
        ($ty:ident, $xs:expr, $ys:expr, $hypot:ident, $pow:ident) => {{
            let ty = stringify!($ty);
            println!("test \"{ty} hypot and pow chain\" {{");
            for xbits in $xs {
                let x = <$ty>::from_bits(xbits);
                for ybits in $ys.clone() {
                    let y = <$ty>::from_bits(ybits);
                    let args = format!("{ty}.from_bits({xbits}), {ty}.from_bits({ybits})");
                    for (name, result) in [
                        (stringify!($hypot).to_string(), libm::$hypot(x, y)),
                        (
                            format!("libm_helper__Libm_{ty}__hypot"),
                            libm::Libm::<$ty>::hypot(x, y),
                        ),
                        (stringify!($pow).to_string(), libm::$pow(x, y)),
                        (
                            format!("libm_helper__Libm_{ty}__pow"),
                            libm::Libm::<$ty>::pow(x, y),
                        ),
                    ] {
                        println!(
                            "    assert {name}({args}).to_bits() == {}",
                            result.to_bits()
                        );
                    }
                }
            }
            println!("}}");
        }};
    }
    let x32 = &bits32[..12];
    let y32 = bits32[4..16].to_vec();
    binary!(f32, x32.to_vec(), y32, hypotf, powf);
    let x64 = &bits64[..12];
    let y64 = bits64[4..16].to_vec();
    binary!(f64, x64.to_vec(), y64, hypot, pow);
}

fn words(bits: u128) -> String {
    format!("({}u64, {}u64)", bits as u64, bits >> 64)
}

fn check_words(call: &str, expected: u128) {
    let lo = expected as u64;
    let hi = expected >> 64;
    println!("    let pair = {call}");
    println!("    assert pair.0 == {lo}u64 && pair.1 == {hi}u64");
}

fn wide_arithmetic<T: libm::support::Int + Copy>(
    name: &str,
    inputs: &[u128],
    from_bits: fn(u128) -> T,
    bits: fn(T) -> u128,
    unsigned_bits: fn(T::Unsigned) -> u128,
) {
    for (i, &x) in inputs.iter().enumerate() {
        let a = from_bits(x);
        let left = words(x);
        println!("test \"{name} arithmetic {i}\" {{");
        println!("    assert {name}_is_zero({left}) == {}", a.is_zero());
        check_words(
            &format!("{name}_wrapping_neg({left})"),
            bits(a.wrapping_neg()),
        );
        for &y in inputs {
            let b = from_bits(y);
            let args = format!("({left}, {})", words(y));
            for (op, value) in [
                ("add", a.wrapping_add(b)),
                ("sub", a.wrapping_sub(b)),
                ("mul", a.wrapping_mul(b)),
            ] {
                check_words(&format!("{name}_wrapping_{op}{args}"), bits(value));
            }
            for (op, (value, flag)) in
                [("add", a.overflowing_add(b)), ("sub", a.overflowing_sub(b))]
            {
                println!("    let result = {name}_overflowing_{op}{args}");
                check_words("result.0", bits(value));
                println!("    assert result.1 == {flag}");
            }
            check_words(
                &format!("{name}_abs_diff{args}"),
                unsigned_bits(a.abs_diff(b)),
            );
            for (op, value) in [
                ("checked_add", a.checked_add(b)),
                ("checked_sub", a.checked_sub(b)),
            ] {
                println!("    let checked = {name}_{op}{args}");
                match value {
                    Some(value) => {
                        println!("    assert checked.is_some() == true");
                        check_words("checked.unwrap_or((0u64, 0u64))", bits(value));
                    }
                    None => println!("    assert checked.is_none()"),
                }
            }
        }
        println!("}}");
    }
}

fn literal256(name: &str, lo: u128, hi: u128) -> String {
    format!("{name} {{ lo: {}, hi: {} }}", words(lo), words(hi))
}

fn check256(call: &str, lo: u128, hi: u128) {
    println!("    let wide = {call}");
    for (field, value) in [("lo", lo), ("hi", hi)] {
        println!(
            "    assert wide.{field}.0 == {}u64 && wide.{field}.1 == {}u64",
            value as u64,
            value >> 64
        );
    }
}

fn wide256() {
    use libm::support::{DInt, HInt, i256, u256};
    let limbs = [
        (0u128, 0u128),
        (1, 0),
        (u64::MAX as u128, 0),
        (1 << 64, 0),
        (u128::MAX, 0),
        (
            0x0123_4567_89ab_cdef_fedc_ba98_7654_3210,
            0xdead_beef_cafe_babe_0123_4567_89ab_cdef,
        ),
        (u128::MAX, u128::MAX),
    ];
    for (case, &(lo, hi)) in limbs.iter().enumerate() {
        let x = u256 { lo, hi };
        let input = literal256("u256", lo, hi);
        println!("test \"u256 field operations {case}\" {{");
        println!("    let x = {input}");
        check_words(&format!("math__support__big__u256_lo(x)"), DInt::lo(x));
        check_words(&format!("math__support__big__u256_hi(x)"), DInt::hi(x));
        let inverse = !x;
        check256("math__support__big__u256_not(x)", inverse.lo, inverse.hi);
        let signed = x.signed();
        check256("math__support__big__u256_signed(x)", signed.lo, signed.hi);
        for shift in [0, 1, 31, 63, 64, 65, 127, 128, 129, 191, 255] {
            let shifted = x >> shift;
            check256(
                &format!("math__support__big__u256_shr(x, {shift}u32)"),
                shifted.lo,
                shifted.hi,
            );
        }
        println!("}}");
        for (other_case, &(other_lo, other_hi)) in limbs.iter().enumerate() {
            let y = u256 {
                lo: other_lo,
                hi: other_hi,
            };
            let other = literal256("u256", other_lo, other_hi);
            println!("test \"u256 arithmetic {case}/{other_case}\" {{");
            println!("    let x = {input}");
            println!("    let y = {other}");
            let sum = x + y;
            check256("math__support__big__u256_add(x, y)", sum.lo, sum.hi);
            let either = x | y;
            check256("math__support__big__u256_bitor(x, y)", either.lo, either.hi);
            println!("}}");
        }
    }
    let signed_limbs = [
        0u128,
        1,
        (1 << 64) + 17,
        1 << 127,
        0x8123_4567_89ab_cdef_fedc_ba98_7654_3210,
        u128::MAX,
    ];
    for (case, &bits) in signed_limbs.iter().enumerate() {
        let signed = bits as i128;
        let input = words(bits);
        println!("test \"i128 widening {case}\" {{");
        let zero = signed.zero_widen();
        check256(&format!("i128_zero_widen({input})"), zero.lo, zero.hi);
        let wide = signed.widen();
        check256(&format!("i128_widen({input})"), wide.lo, wide.hi);
        for &other in &signed_limbs {
            let rhs = other as i128;
            let product = signed.zero_widen_mul(rhs);
            check256(
                &format!("i128_zero_widen_mul({input}, {})", words(other)),
                product.lo,
                product.hi,
            );
        }
        println!("}}");
        let unsigned_input = words(bits);
        println!("test \"u128 widening {case}\" {{");
        let zero = bits.zero_widen();
        check256(
            &format!("u128_zero_widen({unsigned_input})"),
            zero.lo,
            zero.hi,
        );
        let wide = bits.widen();
        check256(&format!("u128_widen({unsigned_input})"), wide.lo, wide.hi);
        for &other in &signed_limbs {
            let product = bits.zero_widen_mul(other);
            check256(
                &format!("u128_zero_widen_mul({unsigned_input}, {})", words(other)),
                product.lo,
                product.hi,
            );
            let product = bits.widen_mul(other);
            check256(
                &format!("u128_widen_mul({unsigned_input}, {})", words(other)),
                product.lo,
                product.hi,
            );
        }
        println!("}}");
    }
    for (case, &(lo, hi)) in limbs.iter().enumerate() {
        let x = i256 { lo, hi };
        let input = literal256("i256", lo, hi);
        println!("test \"i256 field operations {case}\" {{");
        println!("    let x = {input}");
        check_words(
            &format!("math__support__big__i256_lo(x)"),
            DInt::lo(x) as u128,
        );
        check_words(
            &format!("math__support__big__i256_hi(x)"),
            DInt::hi(x) as u128,
        );
        let inverse = !x;
        check256("math__support__big__i256_not(x)", inverse.lo, inverse.hi);
        for &(other_lo, other_hi) in &limbs {
            let y = i256 {
                lo: other_lo,
                hi: other_hi,
            };
            println!("    let y = {}", literal256("i256", other_lo, other_hi));
            let either = x | y;
            check256("math__support__big__i256_bitor(x, y)", either.lo, either.hi);
        }
        println!("}}");
    }
}

fn wide_shifts() {
    use libm::support::{DInt, HInt, Int};
    let inputs = [
        0u128,
        1,
        (1 << 64) - 1,
        1 << 64,
        (1 << 127) - 1,
        1 << 127,
        0x8123_4567_89ab_cdef_fedc_ba98_7654_3210,
        u128::MAX,
    ];
    wide_arithmetic("i128", &inputs, |x| x as i128, |x| x as u128, |x| x);
    wide_arithmetic("u128", &inputs, |x| x, |x| x, |x| x);
    for (i, bits) in inputs.into_iter().enumerate() {
        println!("test \"Wide shifts {i}\" {{");
        let signed = bits as i128;
        let input = words(bits);
        println!("    assert u128_hi({input}) == {}", bits.hi());
        println!("    assert i128_hi({input}) == {}", signed.hi());
        if signed != i128::MIN {
            check_words(&format!("i128_abs({input})"), signed.abs() as u128);
        }
        println!(
            "    assert u128_leading_zeros({input}) == {}",
            Int::leading_zeros(bits)
        );
        println!(
            "    assert i128_leading_zeros({input}) == {}",
            Int::leading_zeros(signed)
        );
        if bits > 0 {
            println!("    assert u128_ilog2_2({input}) == {}", Int::ilog2(bits));
            println!("    assert u128_ilog2({input}) == {}", u128_ilog2(bits));
        }
        if signed > 0 {
            println!("    assert i128_ilog2({input}) == {}", Int::ilog2(signed));
        }
        let low = bits as u64;
        let neg = low as i64;
        check_words(&format!("u64_widen_hi({low})"), low.widen_hi());
        check_words(&format!("i64_widen_hi({neg})"), neg.widen_hi() as u128);
        for n in [0, 1, 31, 63, 64, 65, 95, 127, 128, 129, u32::MAX] {
            for (method, expected) in [
                ("u128_wrapping_shl", Int::wrapping_shl(bits, n)),
                ("u128_wrapping_shr", Int::wrapping_shr(bits, n)),
                ("u128_rotate_left", Int::rotate_left(bits, n)),
                ("i128_wrapping_shl", Int::wrapping_shl(signed, n) as u128),
                ("i128_wrapping_shr", Int::wrapping_shr(signed, n) as u128),
                ("i128_rotate_left", Int::rotate_left(signed, n) as u128),
            ] {
                check_words(&format!("{method}({input}, {n})"), expected);
            }
        }
        println!("}}");
    }
}

fn wide_integers() {
    use libm::support::{CastInto, DInt, HInt, Int};
    println!("test \"Wide boolean conversions\" {{");
    for flag in [false, true] {
        check_words(&format!("u128_from_bool({flag})"), u128::from_bool(flag));
        check_words(
            &format!("i128_from_bool({flag})"),
            i128::from_bool(flag) as u128,
        );
    }
    println!("}}");
    for (i, bits) in [0u128, (1 << 64) + 17, 1 << 127, u128::MAX]
        .into_iter()
        .enumerate()
    {
        println!("test \"Wide signs and halves {i}\" {{");
        let input = words(bits);
        let signed = bits as i128;
        check_words(&format!("u128_signed({input})"), bits.signed() as u128);
        check_words(&format!("u128_unsigned({input})"), bits.unsigned());
        check_words(&format!("i128_signed({input})"), signed.signed() as u128);
        check_words(&format!("i128_unsigned({input})"), signed.unsigned());
        check_words(
            &format!("u128_from_unsigned({input})"),
            u128::from_unsigned(bits),
        );
        check_words(
            &format!("i128_from_unsigned({input})"),
            i128::from_unsigned(bits) as u128,
        );
        println!("    assert u128_lo({input}) == {}", bits.lo());
        println!("    assert i128_lo({input}) == {}", signed.lo());
        println!("}}");
    }
    for (i, n) in [0u64, 1, 1 << 63, u64::MAX].into_iter().enumerate() {
        println!("test \"Widen sixty four bits {i}\" {{");
        let signed = n as i64;
        check_words(&format!("u64_widen({n})"), n.widen());
        check_words(&format!("u64_zero_widen({n})"), n.zero_widen());
        check_words(&format!("i64_widen({signed})"), signed.widen() as u128);
        check_words(
            &format!("i64_zero_widen({signed})"),
            signed.zero_widen() as u128,
        );
        println!("}}");
    }
    macro_rules! conversions {
        ($src:ty, $($dest:ty => $suffix:literal),*) => {$(
            println!("test \"Wide casts {} to {}\" {{", stringify!($src), stringify!($dest));
            // The lower bound always fits i128 and the upper bound always fits u128.
            let lo = (<$src>::MIN as i128).max(<$dest>::MIN as i128);
            let hi = (<$src>::MAX as u128).min(<$dest>::MAX as u128);
            let valid = [lo as $src, (lo + 1) as $src, (hi - 1) as $src, hi as $src];
            let lossy = [<$src>::MIN, <$src>::MIN + 1, <$src>::MAX - 1, <$src>::MAX];
            for (name, values) in [("cast", valid), ("cast_lossy", lossy)] {
                for x in values {
                    let y: $dest = if name == "cast" { x.cast() } else { x.cast_lossy() };
                    let arg = if <$src>::BITS == 128 { words(x as u128) } else { x.to_string() };
                    let call = format!("{}_{name}{}({arg})", stringify!($src), $suffix);
                    if <$dest>::BITS == 128 {
                        check_words(&call, y as u128);
                    } else {
                        println!("    assert {call} == {y}");
                    }
                }
            }
            println!("}}");
        )*};
    }
    macro_rules! wide_destinations {
        ($($src:ty),*) => {
            $(conversions!($src, u128 => "_11", i128 => "_12");)*
        };
    }
    wide_destinations!(
        usize, isize, u8, i8, u16, i16, u32, i32, u64, i64, u128, i128
    );
    macro_rules! narrow_destinations {
        ($src:ty) => {
            conversions!($src, usize => "", isize => "_2", u8 => "_3", i8 => "_4",
                u16 => "_5", i16 => "_6", u32 => "_7", i32 => "_8", u64 => "_9", i64 => "_10");
        };
    }
    narrow_destinations!(u128);
    narrow_destinations!(i128);
    println!("test \"Exact float casts\" {{");
    for (name, inputs) in [
        ("i8", &[-128i64, 127][..]),
        ("i16", &[-32768, 32767][..]),
        ("i32", &[-16_777_216, 16_777_216][..]),
        ("i64", &[-9_007_199_254_740_992, 9_007_199_254_740_992][..]),
    ] {
        for &input in inputs {
            let f32_value = (input as f32).to_bits();
            let f64_value = (input as f64).to_bits();
            println!("    assert {name}_cast_13({input}).to_bits() == {f32_value}");
            println!("    assert {name}_cast_14({input}).to_bits() == {f64_value}");
        }
    }
    for input in [
        0i128,
        1,
        -1,
        1i128 << 53,
        -(1i128 << 53),
        1i128 << 100,
        -(1i128 << 100),
        i128::MIN,
    ] {
        let arg = words(input as u128);
        println!(
            "    assert i128_cast_13({arg}).to_bits() == {}",
            (input as f32).to_bits()
        );
        println!(
            "    assert i128_cast_14({arg}).to_bits() == {}",
            (input as f64).to_bits()
        );
    }
    println!("}}");
    println!("test \"Lossy wide float casts\" {{");
    for input in [
        i128::MAX,
        i128::MIN + 1,
        (1i128 << 100) + 1,
        (1i128 << 100) - 1,
        -((1i128 << 100) + 1),
        0x8123456789abcdefedcba98765432110u128 as i128,
    ] {
        let arg = words(input as u128);
        println!(
            "    assert i128_cast_lossy_13({arg}).to_bits() == {}",
            CastInto::<f32>::cast_lossy(input).to_bits()
        );
        println!(
            "    assert i128_cast_lossy_14({arg}).to_bits() == {}",
            CastInto::<f64>::cast_lossy(input).to_bits()
        );
    }
    println!("}}");
}

fn wide_rounding_shifts() {
    for (case, x) in [
        0u128,
        1,
        2,
        3,
        1 << 63,
        1 << 64,
        u128::MAX,
        0x8123456789abcdefedcba98765432110u128,
    ]
    .into_iter()
    .enumerate()
    {
        println!("test \"Wide odd rounding shifts {case}\" {{");
        for k in [0u32, 1, 2, 63, 64, 65, 127, 128, 129] {
            let arg = words(x);
            check_words(
                &format!("shr_odd_rounding({arg}, {k}u32)"),
                shr_odd_rounding(x, k),
            );
        }
        for (round, name) in [
            (Round::Nearest, "Nearest"),
            (Round::Negative, "Negative"),
            (Round::Positive, "Positive"),
            (Round::Zero, "Zero"),
        ] {
            let arg = words(x);
            check_words(
                &format!("shr2_round({arg}, Round.{name})"),
                shr2_round(x, round),
            );
        }
        println!("}}");
    }
}

fn checked_casts() {
    wide_rounding_shifts();
    wide_integers();
    wide256();
    wide_shifts();
    use libm::support::CastInto;
    // The suffixes follow CastInto's destination order in the pinned crate.
    macro_rules! cases {
        ($src:ty, $($dest:ty => $suffix:literal),*) => {
            println!("test \"{} checked casts\" {{", stringify!($src));
            $(
                let lo = (<$src>::MIN as i128).max(<$dest>::MIN as i128);
                let hi = (<$src>::MAX as i128).min(<$dest>::MAX as i128);
                for input in [lo, lo + 1, hi - 1, hi] {
                    let expected: $dest = (input as $src).cast();
                    println!("    assert {}_cast{}({input}) == {expected}", stringify!($src), $suffix);
                }
            )*
            println!("}}");
        };
    }
    macro_rules! sources {
        ($($src:ty),*) => {
            $(cases!($src, usize => "", isize => "_2", u8 => "_3", i8 => "_4",
                u16 => "_5", i16 => "_6", u32 => "_7", i32 => "_8", u64 => "_9", i64 => "_10");)*
        };
    }
    sources!(usize, isize, u8, i8, u16, i16, u32, i32, u64, i64);
}

fn digits(name: &str, decode: fn(u8) -> Option<u8>) {
    let expected: Vec<_> = (0..=255).map(|c| decode(c).unwrap_or(255)).collect();
    println!("test \"{name} byte domain\" {{");
    println!("    let expected: Vec<u8> = {expected:?}");
    println!("    for i in 0u64..expected.len() {{");
    println!("        let value = {name}(i.to_u8())");
    println!("        if expected[i] == 255 {{");
    println!("            assert value.is_none()");
    println!("        }} else {{");
    println!("            assert value.unwrap_or(255) == expected[i]");
    println!("        }}");
    println!("    }}\n}}");
}

fn tuple_math() {
    macro_rules! cases {
        ($ty:ident, $split:ident, $rem:ident) => {{
            let ty = stringify!($ty);
            let helper = format!("libm_helper__Libm_{ty}__");
            println!("test \"{ty} decomposition and remainder\" {{");
            for x in [
                0.0,
                -0.0,
                1.0,
                -1.5,
                5.0,
                7.0,
                $ty::from_bits(1),
                $ty::MIN_POSITIVE,
            ] {
                let input = format!("{ty}.from_bits({})", x.to_bits());
                let (fraction, exponent) = libm::$split(x);
                for name in [stringify!($split), &format!("{helper}frexp")] {
                    println!("    {{");
                    println!("        let parts = {name}({input})");
                    println!("        assert parts.0.to_bits() == {}", fraction.to_bits());
                    println!("        assert parts.1 == {exponent}");
                    println!("    }}");
                }
                let expected = libm::$rem(x, 2.0).to_bits();
                for name in [stringify!($rem), &format!("{helper}remainder")] {
                    println!("    assert {name}({input}, 2.0).to_bits() == {expected}");
                }
            }
            println!("}}");
        }};
    }
    cases!(f32, frexpf, remainderf);
    cases!(f64, frexp, remainder);
}

fn hex_float_parser() {
    println!("test \"Hex float parser\" {{");
    let any_cases = [
        ("0x1p0", 32, 23),
        ("-0x1.8p+1", 32, 23),
        ("0x1.fffffep127", 32, 23),
        ("0x1p-149", 32, 23),
        ("inf", 32, 23),
        ("nan", 64, 52),
        ("0x123456789abcdefp-20", 64, 52),
        ("bad", 32, 23),
        ("0x", 32, 23),
        ("0x1p", 32, 23),
        ("0x1..0p0", 32, 23),
    ];
    for (text, bits, sig_bits) in any_cases {
        let call = format!("parse_hex_exact({text:?}, {bits}, {sig_bits})");
        match hexparse::parse_hex_exact(text, bits, sig_bits) {
            Ok(expected) => {
                let lo = expected as u64;
                let hi = (expected >> 64) as u64;
                println!(
                    "    assert match (try {call}) {{ .Ok(v) => v.0 == {lo}u64 && v.1 == {hi}u64, .Err(e) => false }}"
                );
            }
            Err(error) => {
                let message = hexparse::error_text(&error);
                println!(
                    "    assert match (try {call}) {{ .Err(e) => e.value.field0 == {message:?}, .Ok(v) => false }}"
                );
            }
        }

        let call = format!("parse_any({text:?}, {bits}, {sig_bits}, Round.Nearest)");
        match hexparse::parse_any(text, bits, sig_bits, hexparse::Round::Nearest) {
            Ok((expected, status)) => {
                let lo = expected as u64;
                let hi = (expected >> 64) as u64;
                let flags = hexparse::status_bits(status);
                println!(
                    "    assert match (try {call}) {{ .Ok(v) => v.0.0 == {lo}u64 && v.0.1 == {hi}u64 && v.1.field0 == {flags}u8, .Err(e) => false }}"
                );
            }
            Err(error) => {
                let message = hexparse::error_text(&error);
                println!(
                    "    assert match (try {call}) {{ .Err(e) => e.value.field0 == {message:?}, .Ok(v) => false }}"
                );
            }
        }
    }

    for (round, name) in [
        (hexparse::Round::Nearest, "Nearest"),
        (hexparse::Round::Negative, "Negative"),
        (hexparse::Round::Positive, "Positive"),
        (hexparse::Round::Zero, "Zero"),
    ] {
        let text = "0x1.23456789abcdefp-20";
        let call = format!("parse_any({text:?}, 64, 52, Round.{name})");
        match hexparse::parse_any(text, 64, 52, round) {
            Ok((expected, status)) => {
                let lo = expected as u64;
                let hi = (expected >> 64) as u64;
                let flags = hexparse::status_bits(status);
                println!(
                    "    assert match (try {call}) {{ .Ok(v) => v.0.0 == {lo}u64 && v.0.1 == {hi}u64 && v.1.field0 == {flags}u8, .Err(e) => false }}"
                );
            }
            Err(error) => {
                let message = hexparse::error_text(&error);
                println!(
                    "    assert match (try {call}) {{ .Err(e) => e.value.field0 == {message:?}, .Ok(v) => false }}"
                );
            }
        }
    }

    for text in ["1p0", "1.8p+1", "abcdefp-20", "1p"] {
        let call = format!("parse_hex({text:?})");
        match hexparse::parse_hex(text.as_bytes()) {
            Ok(parsed) => {
                let lo = parsed.sig as u64;
                let hi = (parsed.sig >> 64) as u64;
                let exp = parsed.exp;
                println!(
                    "    assert match (try {call}) {{ .Ok(v) => v.sig.0 == {lo}u64 && v.sig.1 == {hi}u64 && v.exp == {exp}, .Err(e) => false }}"
                );
            }
            Err(error) => {
                let message = hexparse::error_text(&error);
                println!(
                    "    assert match (try {call}) {{ .Err(e) => e.value.field0 == {message:?}, .Ok(v) => false }}"
                );
            }
        }

        let call = format!("parse_finite({text:?}, 64, 52, Round.Nearest)");
        match hexparse::parse_finite(text.as_bytes(), 64, 52, hexparse::Round::Nearest) {
            Ok((expected, status)) => {
                let lo = expected as u64;
                let hi = (expected >> 64) as u64;
                let flags = hexparse::status_bits(status);
                println!(
                    "    assert match (try {call}) {{ .Ok(v) => v.0.0 == {lo}u64 && v.0.1 == {hi}u64 && v.1.field0 == {flags}u8, .Err(e) => false }}"
                );
            }
            Err(error) => {
                let message = hexparse::error_text(&error);
                println!(
                    "    assert match (try {call}) {{ .Err(e) => e.value.field0 == {message:?}, .Ok(v) => false }}"
                );
            }
        }
    }
    println!("}}");
}

fn integers() {
    digits("dec_digit", dec_digit);
    digits("hex_digit", hex_digit);
    tuple_math();
    checked_casts();
    macro_rules! check {
        ($($ty:ty),*) => {
            $(integer_cases(stringify!($ty), <$ty>::MAX, <$ty>::MIN, <$ty>::BITS);)*
        };
    }
    check!(i8, u8, i16, u16, i32, u32, i64, u64, isize, usize);
    macro_rules! pair {
        ($small:ty, $large:ty) => {
            halves::<$small>(
                stringify!($small),
                stringify!($large),
                [<$small>::MIN, 1, 7, <$small>::MAX],
                [<$large>::MIN, 1, 1234, <$large>::MAX],
            );
        };
    }
    pair!(i8, i16);
    pair!(u8, u16);
    pair!(i16, i32);
    pair!(u16, u32);
    pair!(i32, i64);
    pair!(u32, u64);
    floats();
}

fn json_unit_constant_oracles() {
    println!("test \"json shared default unit constant\" {{");
    let default = <&serde_json::Value as Default>::default();
    println!(
        "    assert match _value__Value_default() {{ .Null => {}, _ => false }}",
        default.is_null()
    );
    println!("}}");

    println!("test \"json value from unit\" {{");
    let converted = serde_json::Value::from(());
    println!(
        "    assert match value__Value_from_22(()) {{ .Null => {}, _ => false }}",
        converted.is_null()
    );
    println!("}}");

    println!("test \"json indexing missing unit static\" {{");
    let array = serde_json::Value::Array(vec![serde_json::Value::Bool(true)]);
    println!("    let index_arr = Value.Array {{ field0: [Value.Bool {{ field0: true }}] }}");
    println!(
        "    assert match value__Value_index<u64>(index_arr, 0) {{ .Bool {{ field0: b }} => b == {}, _ => false }}",
        array[0].as_bool().unwrap()
    );
    println!(
        "    assert match value__Value_index<u64>(index_arr, 4) {{ .Null => {}, _ => false }}",
        array[4].is_null()
    );
    println!("}}");
}

fn json_string_writes() {
    use serde_core::ser::Serializer;
    use serde_json::ser::{Formatter, PrettyFormatter};
    use std::io::{self, Write};

    #[derive(Default)]
    struct StringSink {
        bytes: Vec<u8>,
        calls: usize,
        fail_at: usize,
    }

    impl Write for StringSink {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.calls += 1;
            if self.calls == self.fail_at {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "stop"));
            }
            self.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    println!("{}", r#"
struct StringSink { bytes: Vec<u8>, calls: u64, fail_at: u64 }
impl BaTrait_core_io_Write for StringSink {
    fn write_all(mut s: Self, bytes: [u8]) -> std.Result<(), BaIoError> {
        s.calls += 1
        if s.calls == s.fail_at {
            return .Err(BaIoError { kind: .BrokenPipe, message: "stop" })
        }
        for b in bytes { s.bytes.push(b) }
        .Ok(())
    }
}
"#);
    // Interrupt the same nested sequence at every write, including each
    // indentation step. Keep the state immediately after the failed call.
    let mut last_write = 0;
    for fail_at in 0.. {
        let mut fmt = PrettyFormatter::new();
        let mut sink = StringSink { fail_at, ..StringSink::default() };
        println!("test \"pretty formatter failure index {fail_at}\" {{");
        println!("    let fmt = ser__PrettyFormatter__a__new()");
        println!("    let w = StringSink {{ bytes: [], calls: 0, fail_at: {fail_at} }}");
        macro_rules! step {
            ($method:ident, $depth:literal, $has_value:literal $(, $first:literal)?) => {{
                let result = fmt.$method(&mut sink $(, $first)?);
                let args = concat!("mut fmt, mut w" $(, ", ", stringify!($first))?);
                println!("    assert (try ser__PrettyFormatter__a__{}<StringSink>({args})).ok().is_some() == {}", stringify!($method), result.is_ok());
                assert_eq!(format!("{fmt:?}"), format!("PrettyFormatter {{ current_indent: {}, has_value: {}, indent: [32, 32] }}", $depth, $has_value));
                println!("    assert fmt.current_indent == {} && fmt.has_value == {}", $depth, $has_value);
                println!("    assert w.calls == {} && w.bytes == {}", sink.calls, byte_vec(&sink.bytes));
                result?;
            }};
        }
        let result = (|| -> io::Result<()> {
            step!(begin_array, 1, false);
            step!(begin_array_value, 1, false, true);
            step!(begin_object, 2, false);
            step!(begin_object_key, 2, false, true);
            step!(begin_object_value, 2, false);
            step!(end_object_value, 2, true);
            step!(end_object, 1, true);
            step!(end_array_value, 1, true);
            step!(begin_array_value, 1, true, false);
            step!(end_array_value, 1, true);
            step!(end_array, 0, true);
            Ok(())
        })();
        println!("}}");
        if fail_at == 0 {
            result.unwrap();
            last_write = sink.calls;
        } else {
            assert!(result.is_err());
        }
        if fail_at == last_write {
            break;
        }
    }
    fn check_writer(
        case: &str,
        method: &str,
        argument: &str,
        fail_each_write: bool,
        serialize: impl Fn(&mut serde_json::Serializer<StringSink>) -> serde_json::Result<()>,
    ) {
        let mut serializer = serde_json::Serializer::new(StringSink::default());
        serialize(&mut serializer).unwrap();
        let last_failure = if fail_each_write { serializer.into_inner().calls } else { 0 };
        for fail_at in 0..=last_failure {
            let mut serializer = serde_json::Serializer::new(StringSink {
                fail_at,
                ..StringSink::default()
            });
            let result = serialize(&mut serializer);
            let sink = serializer.into_inner();
            println!("test \"JSON {case} failure index {fail_at}\" {{");
            println!("    let s = Serializer<StringSink, CompactFormatter> {{ writer: StringSink {{ bytes: [], calls: 0, fail_at: {fail_at} }}, formatter: CompactFormatter {{}} }}");
            let call = format!("{method}<StringSink, CompactFormatter>(mut s, {argument})");
            match result {
                Ok(()) => println!("    assert (try {call}).ok().is_some()"),
                Err(error) => {
                    println!("    match (try {call}) {{");
                    println!("        .Ok(_) => assert false");
                    println!("        .Err(e) => assert match e.value.err.code {{ .Io {{ field0: io }} => io.message == {:?}, _ => false }}", error.to_string());
                    println!("    }}");
                }
            }
            println!("    assert s.writer.calls == {}u64", sink.calls);
            println!("    assert s.writer.bytes == {}", byte_vec(&sink.bytes));
            println!("}}");
        }
    }
    for (case, input) in ["", "plain", "a\"b\\c\n\t\u{8}\u{c}\r\u{1f}α😀/", "ab\ncd"].iter().copied().enumerate() {
        check_writer(
            &format!("string {case}"),
            "__a_mut_ser__Serializer_W__F__serialize_str",
            &format!("{input:?}"),
            input == "ab\ncd",
            |s| s.serialize_str(input),
        );
    }
    for c in ['a', '\n', 'α', '€', '😀'] {
        check_writer(
            &format!("char {}", c as u32),
            "__a_mut_ser__Serializer_W__F__serialize_char",
            &format!("{}u32", c as u32),
            true,
            |s| s.serialize_char(c),
        );
    }
    let variant = "x\ny";
    let mut serializer = serde_json::Serializer::new(Vec::new());
    serializer.serialize_unit_variant("E", 0, variant).unwrap();
    let expected = byte_vec(&serializer.into_inner());
    for prefix in ["__a_mut_ser__Serializer_W__F", "ser__MapKeySerializer__a__W__F"] {
        println!("test \"JSON string and unit variant via {prefix}\" {{");
        println!("    let s = Serializer<StringSink, CompactFormatter> {{ writer: StringSink {{ bytes: [], calls: 0, fail_at: 0 }}, formatter: CompactFormatter {{}} }}");
        println!("    assert (try {prefix}__serialize_unit_variant<StringSink, CompactFormatter>(mut s, \"E\", 0u32, {variant:?})).ok().is_some()");
        println!("    assert s.writer.bytes == {expected}");
        println!("    s.writer.bytes.clear()");
        println!("    assert (try {prefix}__serialize_str<StringSink, CompactFormatter>(mut s, {variant:?})).ok().is_some()");
        println!("    assert s.writer.bytes == {expected}");
        println!("    s.writer.bytes.clear()");
        println!("    assert (try {prefix}__serialize_char<StringSink, CompactFormatter>(mut s, 10u32)).ok().is_some()");
        println!("    assert s.writer.bytes == {}", byte_vec(&serde_json::to_vec(&'\n').unwrap()));
        println!("}}");
    }
}

fn json_error_text() {
    use std::io::{Error, ErrorKind};
    let custom = serde_json::Error::io(Error::new(ErrorKind::InvalidData, "bad payload"));
    let kind = serde_json::Error::io(Error::from(ErrorKind::NotFound));
    println!("test \"JSON I/O error text\" {{");
    println!("    let custom = BaIoError {{ kind: .InvalidData, message: \"bad payload\" }}");
    println!("    let error = error__Error_io(move custom)");
    println!("    assert error__Error_fmt(error) == {:?}", custom.to_string());
    println!("    assert error__Error_fmt_debug(error) == {:?}", format!("{custom:?}"));
    println!("    let kind = BaIoError {{ kind: .NotFound, message: baIoErrorKindMessage(BaIoErrorKind.NotFound) }}");
    println!("    assert error__Error_fmt(error__Error_io(move kind)) == {:?}", kind.to_string());
    println!("}}");
    for (input, code) in [("[", "EofWhileParsingList"), ("\"\\q\"", "InvalidEscape"), ("{", "EofWhileParsingObject")] {
        let error = serde_json::from_str::<serde_json::Value>(input).unwrap_err();
        println!("test \"JSON syntax error {code}\" {{");
        println!("    let e = ErrorImpl {{ code: .{code}, line: {}, column: {} }}", error.line(), error.column());
        println!("    assert error__ErrorImpl_fmt(e) == {:?}", error.to_string());
        println!("}}");
    }
}

fn json_cursors() {
    use serde_json::{Map, Value};
    const MAP: &str = "map__Map_alloc__string__String__value__Value__";

    fn check<T>(
        mut iter: impl DoubleEndedIterator<Item = T> + ExactSizeIterator,
        prefix: &str,
        constructor: &str,
        expected: impl Fn(T) -> String,
    ) {
        println!("    let it = {constructor}");
        for step in 0..iter.len() + 2 {
            let (lo, hi) = iter.size_hint();
            println!("    assert {prefix}len(it) == {}u64", iter.len());
            println!("    let hint{step} = {prefix}size_hint(it)");
            println!("    assert hint{step}.0 == {lo}u64 && hint{step}.1.unwrap_or(99) == {}u64", hi.unwrap());
            let (method, next) = if step % 2 == 0 {
                ("next", iter.next())
            } else {
                ("next_back", iter.next_back())
            };
            let call = format!("{prefix}{method}(mut it)");
            match next {
                Some(item) => println!("    assert match {call} {{ .Some(v) => {}, .None => false }}", expected(item)),
                None => println!("    assert {call}.is_none()"),
            }
        }
        println!("}}");
    }

    let mut map = Map::new();
    let mut setup = format!("    let m = {MAP}new()\n");
    for (k, v) in [("z", "last"), ("a", "old"), ("é", "accent"), ("a", "new"), ("", "empty")] {
        map.insert(k.into(), Value::String(v.into()));
        setup.push_str(&format!("    let _ = {MAP}insert(mut m, {k:?}, Value.String {{ field0: {v:?} }})\n"));
    }
    let string = |place: &str, value: &Value| {
        format!("(match {place} {{ .String {{ field0: s }} => s == {:?}, _ => false }})", value.as_str().unwrap())
    };
    let pair = |(k, v): (&String, &Value)| format!("v.0 == {k:?} && {}", string("v.1", v));
    let start = |name: &str| println!("test \"JSON cursor {name}\" {{\n{setup}");
    start("pairs");
    check(map.iter(), "map__Iter__a__", &format!("{MAP}iter(m)"), pair);
    start("borrowed");
    check((&map).into_iter(), "map__Iter__a__", &format!("__a_{MAP}into_iter(m)"), pair);
    start("keys");
    check(map.keys(), "map__Keys__a__", &format!("{MAP}keys(m)"), |k| format!("v == {k:?}"));
    start("values");
    check(map.values(), "map__Values__a__", &format!("{MAP}values(m)"), |v| string("v", v));
    start("owned values");
    check(map.clone().into_values(), "map__IntoValues_", &format!("{MAP}into_values(move m)"), |v| string("v", &v));
    start("append and index");
    let mut merged = map.clone();
    let mut other = Map::new();
    println!("    let other = {MAP}new()");
    for (k, v) in [("a", "replacement"), ("中", "last"), ("b", "middle"), ("", "first")] {
        other.insert(k.into(), Value::String(v.into()));
        println!("    let _ = {MAP}insert(mut other, {k:?}, Value.String {{ field0: {v:?} }})");
    }
    merged.append(&mut other);
    println!("    {MAP}append(mut m, mut other)");
    println!("    assert {MAP}len(other) == {}u64", other.len());
    println!("    assert {MAP}len(m) == {}u64", merged.len());
    for (i, k) in merged.keys().enumerate() {
        println!("    assert m.map[{i}].0 == {k:?}");
        println!("    assert {}", string(&format!("{MAP}index(m, {k:?})"), &merged[k]));
    }
    println!("}}");
    start("clone_from and reuse");
    let mut copy = Map::new();
    copy.insert("stale".into(), Value::Null);
    copy.clone_from(&map);
    println!("    let copy = {MAP}new()");
    println!("    let _ = {MAP}insert(mut copy, \"stale\", Value.Null)");
    println!("    {MAP}clone_from(mut copy, m)");
    copy.remove("é");
    println!("    let _ = {MAP}remove(mut copy, \"é\")");
    for (label, values) in [("m", &map), ("copy", &copy)] {
        println!("    assert {MAP}len({label}) == {}u64", values.len());
        for (k, v) in values {
            println!("    assert {}", string(&format!("{MAP}index({label}, {k:?})"), v));
        }
    }
    println!("}}");
    start("remove entry");
    let mut remaining = map.clone();
    for key in ["é", "é", "a", "missing", "", "z"] {
        let call = format!("{MAP}remove_entry(mut m, {key:?})");
        match remaining.remove_entry(key) {
            Some((k, value)) => println!(
                "    assert match {call} {{ .Some(v) => {}, .None => false }}",
                pair((&k, &value))
            ),
            None => println!("    assert {call}.is_none()"),
        }
        println!("    assert {MAP}len(m) == {}u64", remaining.len());
    }
    println!("}}");
    start("owned pairs");
    check(map.into_iter(), "map__IntoIter_", &format!("{MAP}into_iter(move m)"), |(k, v)| pair((&k, &v)));
}

fn json_numbers() {
    digits("decode_hex_val_slow", decode_hex_val_slow);
    use serde_json::Number;
    for (i, n) in [0, 1, i64::MAX as u64, 1 << 63, u64::MAX]
        .into_iter()
        .enumerate()
    {
        let number = Number::from(n);
        println!("test \"JSON unsigned {i}\" {{");
        println!("    let v = number__Number_from_5({n})");
        let expected = number.as_u64().unwrap();
        println!("    assert number__Number_is_u64(v) == {}", number.is_u64());
        println!("    assert number__Number_is_f64(v) == {}", number.is_f64());
        println!("    assert number__Number_as_u64(v).unwrap_or(42) == {expected}");
        println!("    assert match v.n {{ .PosInt(u) => u == {expected}, _ => false }}");
        println!("    assert number__Number_is_i64(v) == {}", number.is_i64());
        match number.as_i64() {
            Some(expected) => {
                println!("    assert number__Number_as_i64(v).unwrap_or(-1) == {expected}")
            }
            None => println!("    assert number__Number_as_i64(v).is_none()"),
        }
        let bits = number.as_f64().unwrap().to_bits();
        println!("    assert number__Number_as_f64(v).unwrap_or(-1.0f64).to_bits() == {bits}");
        if let Some(expected) = number.as_i128() {
            check_words(
                "number__Number_as_i128(v).unwrap_or((0u64, 0u64))",
                expected as u128,
            );
        } else {
            println!("    assert number__Number_as_i128(v).is_none()");
        }
        if let Some(expected) = number.as_u128() {
            check_words(
                "number__Number_as_u128(v).unwrap_or((0u64, 0u64))",
                expected,
            );
        } else {
            println!("    assert number__Number_as_u128(v).is_none()");
        }
        println!("}}");
    }
    for (i, n) in [-1i64, i64::MIN].into_iter().enumerate() {
        let number = Number::from(n);
        println!("test \"JSON signed wide {i}\" {{");
        let input = if n == i64::MIN {
            "(-9223372036854775807 - 1)".to_owned()
        } else {
            n.to_string()
        };
        println!("    let v = number__Number_from_10({input})");
        check_words(
            "number__Number_as_i128(v).unwrap_or((0u64, 0u64))",
            number.as_i128().unwrap() as u128,
        );
        println!("    assert number__Number_as_u128(v).is_none()");
        println!("}}");
    }
    for (i, f) in [
        -0.0,
        1.5,
        f64::MAX,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
    ]
    .into_iter()
    .enumerate()
    {
        println!("test \"JSON float {i}\" {{");
        println!(
            "    let v = number__Number_from_f64(f64.from_bits({}))",
            f.to_bits()
        );
        if let Some(number) = Number::from_f64(f) {
            println!("    let parsed = v.unwrap_or(number__Number_from_5(0))");
            println!(
                "    assert number__Number_is_u64(parsed) == {}",
                number.is_u64()
            );
            println!(
                "    assert number__Number_is_f64(parsed) == {}",
                number.is_f64()
            );
            assert_eq!(number.as_u64(), None);
            println!("    assert number__Number_as_u64(parsed).is_none()");
            println!("    assert number__Number_as_i128(parsed).is_none()");
            println!("    assert number__Number_as_u128(parsed).is_none()");
            let bits = number.as_f64().unwrap().to_bits();
            println!(
                "    assert number__Number_as_f64(parsed).unwrap_or(-1.0f64).to_bits() == {bits}"
            );
        } else {
            println!("    assert v.is_none()");
        }
        println!("}}");
    }
}

mod typed_asserts;
mod fmt_sources;
mod typed_fmt;
mod typed_errors;
mod typed_floats;
mod typed_kernels;
mod libm_private;
mod typed_libm;
mod typed_patterns;
mod typed_searches;
mod typed_texts;
mod typed_traits;
mod typed_values;
mod typed_vectors;

fn json_identity_constructor_oracles() {
    fn float_or_null(value: &serde_json::Value) -> u64 {
        match value {
            serde_json::Value::Number(number) => number.as_f64().unwrap().to_bits(),
            serde_json::Value::Null => 9000,
            _ => 8000,
        }
    }
    println!("priv fn jsonFloatOrNull(v: Value) -> u64 {{");
    println!("    match v {{");
    println!("        .Number {{ field0: n }} => match n.n {{ .Float {{ field0: f }} => f.to_bits(), _ => 0u64 }},");
    println!("        .Null => 9000u64,");
    println!("        _ => 8000u64,");
    println!("    }}");
    println!("}}");

    println!("test \"json bool equality impls\" {{");
    for (case, (value, other)) in [
        (serde_json::Value::Bool(true), true),
        (serde_json::Value::Bool(true), false),
        (serde_json::Value::Bool(false), false),
        (serde_json::Value::Null, true),
    ]
    .into_iter()
    .enumerate()
    {
        let input = if matches!(value, serde_json::Value::Null) {
            "Value.Null".to_owned()
        } else {
            format!("Value.Bool {{ field0: {} }}", value.as_bool().unwrap())
        };
        let direct = value == other;
        let reverse = other == value;
        let shared = (&value) == other;
        let mut mutable = value.clone();
        let mutable_ref = (&mut mutable) == other;
        println!("    let eq{case} = {input}");
        println!("    assert value__Value_eq_16(eq{case}, {other}) == {direct}");
        println!("    assert bool_eq({other}, eq{case}) == {reverse}");
        println!("    assert __a_value__Value_eq_13(eq{case}, {other}) == {shared}");
        println!("    assert __a_mut_value__Value_eq_13(eq{case}, {other}) == {mutable_ref}");
    }
    println!("}}");

    for (name, function, values) in [
        ("from f32", "value__Value_from_11", vec![1.5f64, -0.0, f64::INFINITY, f64::NAN]),
        ("from f64", "value__Value_from_12", vec![1.5, -0.0, f64::INFINITY, f64::NAN]),
    ] {
        println!("test \"json value {name} constructor callback\" {{");
        for (case, value) in values.into_iter().enumerate() {
            let (input, expected) = if name == "from f32" {
                let value = value as f32;
                (
                    format!("f32.from_bits({})", value.to_bits()),
                    float_or_null(&serde_json::Value::from(value)),
                )
            } else {
                (
                    format!("f64.from_bits({})", value.to_bits()),
                    float_or_null(&serde_json::Value::from(value)),
                )
            };
            println!("    assert jsonFloatOrNull({function}({input})) == {expected}");
            let _ = case;
        }
        println!("}}");
    }

    println!("test \"json visitor visit_f64 constructor callback\" {{");
    for value in [1.5f64, -0.0, f64::INFINITY, f64::NAN] {
        use serde_core::de::value::{Error as ValueError, F64Deserializer};
        type Vd<E> = Result<serde_json::Value, E>;
        let deserialized: Vd<_> = serde_core::de::Deserialize::deserialize(F64Deserializer::<ValueError>::new(value));
        let expected = float_or_null(&deserialized.unwrap());
        println!(
            "    assert match value__de___impl_serde__Deserialize__de__for_value__Value___deserialize__ValueVisitor_visit_f64<Error>(ValueVisitor {{ }}, f64.from_bits({})) {{ .Ok(v) => jsonFloatOrNull(v) == {}, .Err(_) => false }}",
            value.to_bits(),
            expected
        );
    }
    println!("}}");

    for (name, function, values) in [
        ("f32", "value__ser__Serializer_serialize_f32", vec![1.5f64, f64::NEG_INFINITY]),
        ("f64", "value__ser__Serializer_serialize_f64", vec![2.5, f64::NAN]),
    ] {
        println!("test \"json value serializer {name} constructor callback\" {{");
        for value in values {
            let (input, expected) = if name == "f32" {
                let value = value as f32;
                (
                    format!("f32.from_bits({})", value.to_bits()),
                    float_or_null(&serde_json::to_value(value).unwrap()),
                )
            } else {
                (
                    format!("f64.from_bits({})", value.to_bits()),
                    float_or_null(&serde_json::to_value(value).unwrap()),
                )
            };
            println!(
                "    assert match (try {function}(move Serializer_2 {{}}, {input})) {{ .Ok(v) => jsonFloatOrNull(v) == {}, .Err(_) => false }}",
                expected
            );
        }
        println!("}}");
    }
}

fn json_reader_snapshots() {
    use serde_json::de::Read as _;

    println!("test \"json reader line and byte column at every offset\" {{");
    for (case, input) in ["", "abc", "\n\n", "α\n水\r\n42\n"].into_iter().enumerate() {
        let mut slice = serde_json::de::SliceRead::new(input.as_bytes());
        let mut text = serde_json::de::StrRead::new(input);
        println!("    let bytes{case}: Vec<u8> = {:?}", input.as_bytes());
        println!("    let sr{case} = read__SliceRead__a__new(bytes{case})");
        println!("    let tr{case} = read__StrRead__a__new({input:?})");
        for offset in 0..=input.len() {
            for (kind, method, pos) in [
                ("Slice", "position", slice.position()),
                ("Slice", "peek_position", slice.peek_position()),
                ("Str", "position", text.position()),
                ("Str", "peek_position", text.peek_position()),
            ] {
                let reader = if kind == "Slice" { "sr" } else { "tr" };
                let local = format!("{reader}{case}_{method}_{offset}");
                println!("    let {local} = read__{kind}Read__a__{method}({reader}{case})");
                println!("    assert {local}.line == {} && {local}.column == {}", pos.line, pos.column);
            }
            if offset < input.len() {
                slice.discard();
                text.discard();
                println!("    read__SliceRead__a__discard(mut sr{case})");
                println!("    read__StrRead__a__discard(mut tr{case})");
            }
        }
    }
    println!("}}");
    println!("test \"json slice reader immutable offsets\" {{");
    for (case, input) in [
        &b""[..],
        &b"abc\""[..],
        &b"xx\\yy"[..],
        &[1u8, 2, 3, 0x1f, 9][..],
    ]
    .into_iter()
    .enumerate()
    {
        let initial = SliceRead::new(input);
        println!("    let bytes{case}: Vec<u8> = {input:?}");
        println!("    let sr{case} = read__SliceRead__a__new(bytes{case})");
        println!(
            "    assert read__SliceRead__a__byte_offset(sr{case}) == {}",
            initial.byte_offset()
        );
        let mut discarded = SliceRead::new(input);
        discarded.discard();
        println!("    read__SliceRead__a__discard(mut sr{case})");
        println!(
            "    assert read__SliceRead__a__byte_offset(sr{case}) == {}",
            discarded.byte_offset()
        );
        let mut escaped = SliceRead::new(input);
        escaped.skip_to_escape_slow();
        println!("    let se{case} = read__SliceRead__a__new(bytes{case})");
        println!("    read__SliceRead__a__skip_to_escape_slow(mut se{case})");
        println!(
            "    assert read__SliceRead__a__byte_offset(se{case}) == {}",
            escaped.byte_offset()
        );
        let mut reader = SliceRead::new(input);
        println!("    let read{case} = read__SliceRead__a__new(bytes{case})");
        for _ in 0..input.len() + 2 {
            for (name, value) in [("peek", reader.peek()), ("next", reader.next())] {
                let value = value
                    .unwrap()
                    .map_or(".None".into(), |x| format!(".Some({x})"));
                println!(
                    "    assert match (try read__SliceRead__a__{name}(mut read{case})) {{ .Ok(byte) => byte == {value}, .Err(_) => false }}"
                );
            }
        }
    }
    println!("}}");
    println!("test \"json string reader immutable offsets\" {{");
    for (case, input) in ["", "abc\"", "αβ\\水"].into_iter().enumerate() {
        let initial = StrRead::new(input);
        println!("    let tr{case} = read__StrRead__a__new({input:?})");
        println!(
            "    assert read__StrRead__a__byte_offset(tr{case}) == {}",
            initial.byte_offset()
        );
        let mut reader = StrRead::new(input);
        println!("    let text{case} = read__StrRead__a__new({input:?})");
        for _ in 0..input.len() + 2 {
            for (name, value) in [("peek", reader.peek()), ("next", reader.next())] {
                let value = value
                    .unwrap()
                    .map_or(".None".into(), |x| format!(".Some({x})"));
                println!(
                    "    assert match (try read__StrRead__a__{name}(mut text{case})) {{ .Ok(byte) => byte == {value}, .Err(_) => false }}"
                );
            }
        }
        let mut discarded = StrRead::new(input);
        discarded.discard();
        println!("    read__StrRead__a__discard(mut tr{case})");
        println!(
            "    assert read__StrRead__a__byte_offset(tr{case}) == {}",
            discarded.byte_offset()
        );
    }
    println!("}}");
    println!("test \"json pretty formatter indent snapshot\" {{");
    for (case, indent) in [&b"  "[..], &b"\t"[..], "α".as_bytes()]
        .into_iter()
        .enumerate()
    {
        let formatter = serde_json::ser::PrettyFormatter::with_indent(indent);
        let _ = format!("{formatter:?}");
        println!("    let indent{case}: Vec<u8> = {indent:?}");
        println!("    let pf{case} = ser__PrettyFormatter__a__with_indent(indent{case})");
        println!("    assert pf{case}.current_indent == 0 && !pf{case}.has_value");
        println!("    assert pf{case}.indent.len() == {}", indent.len());
        for (i, byte) in indent.iter().enumerate() {
            println!("    assert pf{case}.indent[{i}] == {byte}");
        }
    }
    println!("}}");
}

fn log_kvs_forwarding() {
    let input: &[(&str, &str)] = &[("alpha", "a"), ("water", "水")];
    let forwarded = <&[(&str, &str)] as KVs>::into_kvs(input).unwrap();
    let rendered = input
        .iter()
        .map(|(key, value)| format!("({key:?}, {value:?})"))
        .collect::<Vec<_>>()
        .join(", ");
    println!("test \"log key-value slice forwarding\" {{");
    println!(
        "    let pairs: [(str, str); {}] = [{}]",
        input.len(),
        rendered
    );
    println!("    let got = __a_____a_str____a_str___into_kvs(pairs)");
    println!(
        "    assert match got {{ .Some(out) => out.len() == {}u64",
        forwarded.len()
    );
    for (index, (key, value)) in forwarded.iter().enumerate() {
        println!("        && out[{index}].0 == {key:?} && out[{index}].1 == {value:?}");
    }
    println!("        , .None => false }}");
    println!("    assert ___into_kvs(()) == .None");
    println!("}}");
}

fn levels() {
    let caller = log::__private_api::loc();
    println!("test \"log forwards the caller location\" {{");
    println!(
        "    let site = BaLocation {{ file: {:?}, line: {}u32, column: {}u32 }}",
        caller.file(), caller.line(), caller.column()
    );
    println!("    let got = loc(site)");
    println!("    assert got.file == site.file && got.line == site.line && got.column == site.column");
    println!("}}");

    println!("test \"level iterator initial ranges\" {{");
    for (constructor, range) in [
        ("Level_iter", log::Level::iter().map(|level| level as usize).collect::<Vec<_>>()),
        ("LevelFilter_iter", log::LevelFilter::iter().map(|level| level as usize).collect()),
    ] {
        let start = range[0];
        let end = start + range.len();
        assert!(range.into_iter().eq(start..end));
        println!("    assert {constructor}().iter == ({start}u64, {end}u64)");
    }
    println!("}}");
    for (i, (constructor, builder)) in [
        ("Metadata__a__builder", log::Metadata::builder()),
        ("MetadataBuilder__a__new", log::MetadataBuilder::new()),
        (
            "MetadataBuilder_____default",
            log::MetadataBuilder::default(),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let metadata = builder.build();
        println!("test \"Metadata defaults {i}\" {{");
        println!("    let builder = {constructor}()");
        println!(
            "    assert builder.metadata.target == {:?}",
            metadata.target()
        );
        println!(
            "    assert match builder.metadata.level {{ .{:?} => true, _ => false }}",
            metadata.level()
        );
        println!("}}");
    }
    for (i, level) in log::Level::iter().enumerate() {
        let target = ["", "core", "é", "水", "a::b"][i];
        let meta = log::Metadata::builder().level(level).target(target).build();
        println!("test \"Metadata fields {i}\" {{");
        println!("    let meta = Metadata {{ level: Level.{level:?}, target: {target:?} }}");
        println!(
            "    assert match Metadata__a__level(meta) {{ .{:?} => true, _ => false }}",
            meta.level()
        );
        println!(
            "    assert Metadata__a__target(meta) == {:?}",
            meta.target()
        );
        // No logger is installed in this probe, so log::logger returns NopLogger.
        println!(
            "    assert NopLogger_enabled(NopLogger {{}}, meta) == {}",
            log::logger().enabled(&meta)
        );
        println!("}}");
    }
    let level = log::Level::max();
    let filter = log::LevelFilter::max();
    println!("test \"Maximum logging levels\" {{");
    println!("    assert match Level_max() {{ .{level:?} => true, _ => false }}");
    println!("    assert match LevelFilter_max() {{ .{filter:?} => true, _ => false }}");
    println!("}}");
    println!("test \"Severity steps and cross-type comparisons\" {{");
    for level in log::Level::iter() {
        println!(
            "    assert Level_as_str(Level.{level:?}) == {:?}",
            level.as_str()
        );
        let converted = level.to_level_filter();
        println!(
            "    assert match Level_to_level_filter(Level.{level:?}) {{ .{converted:?} => true, _ => false }}"
        );
        let up = level.increment_severity();
        let down = level.decrement_severity();
        println!(
            "    assert match Level_increment_severity(Level.{level:?}) {{ .{up:?} => true, _ => false }}"
        );
        println!(
            "    assert match Level_decrement_severity(Level.{level:?}) {{ .{down:?} => true, _ => false }}"
        );
        for filter in log::LevelFilter::iter() {
            let forward = level.partial_cmp(&filter).unwrap();
            let backward = filter.partial_cmp(&level).unwrap();
            let left = format!("Level.{level:?}");
            let right = format!("LevelFilter.{filter:?}");
            println!(
                "    assert match Level_partial_cmp({left}, {right}) {{ .Some(.{forward:?}) => true, _ => false }}"
            );
            println!(
                "    assert match LevelFilter_partial_cmp({right}, {left}) {{ .Some(.{backward:?}) => true, _ => false }}"
            );
            println!(
                "    assert Level_eq(Level.{level:?}, LevelFilter.{filter:?}) == {}",
                level == filter
            );
            println!(
                "    assert LevelFilter_eq(LevelFilter.{filter:?}, Level.{level:?}) == {}",
                filter == level
            );
        }
    }
    for filter in log::LevelFilter::iter() {
        println!(
            "    assert LevelFilter_as_str(LevelFilter.{filter:?}) == {:?}",
            filter.as_str()
        );
        let up = filter.increment_severity();
        let down = filter.decrement_severity();
        println!(
            "    assert match LevelFilter_increment_severity(LevelFilter.{filter:?}) {{ .{up:?} => true, _ => false }}"
        );
        println!(
            "    assert match LevelFilter_decrement_severity(LevelFilter.{filter:?}) {{ .{down:?} => true, _ => false }}"
        );
        let call = format!("LevelFilter_to_level(LevelFilter.{filter:?})");
        if let Some(level) = filter.to_level() {
            println!(
                "    assert match {call} {{ .Some(x) => match x {{ .{level:?} => true, _ => false }}, .None => false }}"
            );
        } else {
            println!("    assert {call}.is_none()");
        }
    }
    println!("}}");
    println!("test \"Parse levels and filters\" {{");
    for input in [
        "OFF", "ERROR", "WARN", "INFO", "DEBUG", "TRACE", "off", "error", "warn", "info", "debug",
        "trace", "oFf", "eRrOr", "wArN", "inFo", "DeBuG", "tRacE", "", "inf", " INFO", "WARN ",
        "ERRÖR", "İnfo",
    ] {
        let parsed = input.parse::<log::Level>().map(|x| format!("{x:?}"));
        let filtered = input.parse::<log::LevelFilter>().map(|x| format!("{x:?}"));
        for (name, result) in [("Level", parsed), ("LevelFilter", filtered)] {
            let pattern = match result {
                Ok(value) => format!(".Ok(.{value})"),
                Err(_) => ".Err(_)".into(),
            };
            println!(
                "    assert match (try {name}_from_str({input:?})) {{ {pattern} => true, _ => false }}"
            );
        }
    }
    println!("}}");
}

fn itertools_repeatn_owned_take() {
    println!("test \"itertools RepeatN owned take\" {{");
    for (case, n) in [(0usize, 0usize), (1, 3)] {
        let element = 7u8;
        let mut it = itertools::repeat_n(element, n);
        println!(
            "    let it{case}: RepeatN<u8> = repeat_n<u8>({element}u8, {n})"
        );
        for _ in 0..=n {
            match it.next() {
                Some(value) => println!(
                    "    assert match repeatn__RepeatN_A__next<u8>(mut it{case}) {{ .Some(v) => v == {value}u8, .None => false }}"
                ),
                None => println!(
                    "    assert match repeatn__RepeatN_A__next<u8>(mut it{case}) {{ .None => true, .Some(_) => false }}"
                ),
            }
        }
    }
    println!("}}");
}

fn itertools_key_refs() {
    println!("test \"itertools key reference snapshots\" {{");
    for (case, (key, value)) in [(7i32, 11i32), (-3, 40), (0, i32::MAX)]
        .into_iter()
        .enumerate()
    {
        let pair = KeyValue(key, value);
        println!(
            "    let kv{case}: KeyValue<i32, i32> = KeyValue<i32, i32> {{ field0: {key}, field1: {value} }}"
        );
        println!(
            "    assert duplicates_impl__private__KeyValue_K__V__key_ref(kv{case}) == {}",
            *pair.key_ref()
        );
    }
    for (case, value) in [-8i32, 0, 19].into_iter().enumerate() {
        let just = JustValue(value);
        println!("    let jv{case}: JustValue<i32> = JustValue<i32> {{ field0: {value} }}");
        println!(
            "    assert duplicates_impl__private__JustValue_V__key_ref(jv{case}) == {}",
            *just.key_ref()
        );
    }
    println!("}}");
}

fn itertools_projection_snapshots() {
    type Ordered = MergeFuncLR<fn(&i32, &i32) -> Ordering, Ordering>;
    type BoolFn = fn(&i32, &i32) -> bool;
    println!("test \"itertools projection snapshots\" {{");
    for (case, (left, right)) in [(-4i32, 9i32), (0, -1), (i32::MAX, i32::MIN)]
        .into_iter()
        .enumerate()
    {
        let ordered_left = <Ordered as OrderingOrBool<i32, i32>>::left(left);
        let ordered_right = <Ordered as OrderingOrBool<i32, i32>>::right(right);
        assert!(matches!(ordered_left, EitherOrBoth::Left(x) if x == left));
        assert!(matches!(ordered_right, EitherOrBoth::Right(y) if y == right));
        println!(
            "    assert match merge_join__MergeFuncLR_F__std__cmp__Ordering__left<i32, i32, i32>({left}) {{ .Left {{ field0: v }} => v == {left}, _ => false }}"
        );
        println!(
            "    assert match merge_join__MergeFuncLR_F__std__cmp__Ordering__right<i32, i32, i32>({right}) {{ .Right {{ field0: v }} => v == {right}, _ => false }}"
        );
        for (name, expected) in [
            ("F_left", <BoolFn as OrderingOrBool<i32, i32>>::left(left)),
            (
                "merge_join__MergeLte_left",
                <MergeLte as OrderingOrBool<i32, i32>>::left(left),
            ),
        ] {
            let generic = if name.starts_with('F') {
                "<i32, i32>"
            } else {
                "<i32>"
            };
            println!("    assert {name}{generic}({left}) == {expected}");
        }
        for (name, expected) in [
            (
                "F_right",
                <BoolFn as OrderingOrBool<i32, i32>>::right(right),
            ),
            (
                "merge_join__MergeLte_right",
                <MergeLte as OrderingOrBool<i32, i32>>::right(right),
            ),
        ] {
            let generic = if name.starts_with('F') {
                "<i32, i32>"
            } else {
                "<i32>"
            };
            println!("    assert {name}{generic}({right}) == {expected}");
        }
        let mut by = ById;
        let made = by.make(left);
        println!("    let by{case} = ById {{ }}");
        println!(
            "    assert duplicates_impl__private__ById_make<i32>(mut by{case}, {left}).field0 == {}",
            made.0
        );
    }
    println!("}}");
    let mut state = 0u32;
    let mut key = |value: u32| { state += value; state };
    println!("test \"mutable key callback retains its accumulator\" {{");
    println!("    let state: u32 = 0");
    let key_callback = r#"{ (move value: u32) -> u32 => { state += value; state } }"#;
    for value in [3, 0, 5, 1] {
        let expected = KeyFunction::call_mut(&mut key, value);
        println!("    assert F_call_mut<u32, u32>({key_callback}, {value}u32) == {expected}u32");
    }
    println!("    assert state == {state}u32");
    println!("}}");
    for (case, size) in [1usize, 2, 4].into_iter().enumerate() {
        let mut index = ChunkIndex::new(size);
        println!("test \"chunk index projection {case}\" {{");
        println!("    let c = groupbylazy__ChunkIndex_new({size})");
        for step in 0..5u32 {
            let expected = <ChunkIndex as KeyFunction<u32>>::call_mut(&mut index, step);
            println!(
                "    assert groupbylazy__ChunkIndex_call_mut<u32>(mut c, {step}) == {expected}"
            );
            println!(
                "    assert c.index == {} && c.key == {}",
                index.index, index.key
            );
        }
        println!("}}");
    }
}

fn matrix_generic_operations() {
    use the_algorithms_rust::math::Matrix;

    let a = Matrix::new(vec![1i32, 2, 3, 4, 5, 6], 2, 3);
    let b = Matrix::new(vec![1i32, 4, 2, 5, 3, 6], 3, 2);
    let product = &a * &b;
    let identity = Matrix::identity(2);
    let square = Matrix::new(vec![1i32, 2, 3, 4], 2, 2);
    println!(r#"test "direct generic matrix operations and scalar caller" {{
    let a = math__matrix_ops__Matrix_T__new<i32>(move [1i32, 2, 3, 4, 5, 6], 2, 3)
    let b = math__matrix_ops__Matrix_T__new<i32>(move [1i32, 4, 2, 5, 3, 6], 3, 2)
    let square = math__matrix_ops__Matrix_T__new<i32>(move [1i32, 2, 3, 4], 2, 2)
    let product = _math__matrix_ops__Matrix_T__mul<i32>(a, b)
    let identity = math__matrix_ops__Matrix_T__identity<i32>(2)
    let transposed = math__matrix_ops__Matrix_T__transpose<i32>(square)
    let sum = _math__matrix_ops__Matrix_T__add<i32>(product, identity)
    let difference = _math__matrix_ops__Matrix_T__sub<i32>(product, identity)
    let generic = _math__matrix_ops__Matrix_T__mul_2<i32>(square, move 3)
    let specialized = _math__matrix_ops__Matrix_T__mul_2__i32(square, 3)
    let caller = i32_mul(3, square)
    let zero = math__matrix_ops__Matrix_T__zero<i32>(2, 2)
    let concrete = math__matrix_ops__Matrix_T__zero__i32(2, 2)
    let empty = math__matrix_ops__Matrix_T__zero<i32>(0, 3)
    assert empty.rows == 0 && empty.cols == 3 && empty.data.len() == 0"#);
    for (name, expected) in [
        ("sum", &product + &identity),
        ("difference", &product - &identity),
        ("product", product),
        ("identity", identity),
        ("transposed", square.transpose()),
        ("generic", &square * 3),
        ("specialized", &square * 3),
        ("caller", 3 * &square),
        ("zero", Matrix::zero(2, 2)),
        ("concrete", Matrix::zero(2, 2)),
    ] {
        println!("    assert {name}.rows == 2 && {name}.cols == 2 && {name}.data.len() == 4");
        for i in 0..4 {
            println!("    assert {name}.data[{i}] == {}", expected[[i / 2, i % 2]]);
        }
    }
    println!("}}");
}

fn matrix_projection_snapshots() {
    for (case, (data, rows, cols, at)) in [
        (vec![1i32, 2, 3, 4, 5, 6], 2usize, 3usize, [1usize, 2usize]),
        (vec![-7i32, 0, 9], 3, 1, [2, 0]),
        (vec![i32::MIN, 8, i32::MAX, -4], 2, 2, [0, 1]),
    ]
    .into_iter()
    .enumerate()
    {
        let matrix = the_algorithms_rust::math::Matrix::new(data.clone(), rows, cols);
        let expected = matrix[at];
        println!("test \"matrix index projection {case}\" {{");
        println!("    let data: Vec<i32> = {data:?}");
        println!("    let m = math__matrix_ops__Matrix_T__new<i32>(move data, {rows}, {cols})");
        println!(
            "    assert math__matrix_ops__Matrix_T__index<i32>(m, [{}u64, {}u64]) == {expected}",
            at[0], at[1]
        );
        println!("}}");
    }
}

fn subimage_projection_snapshots() {
    println!("@derive(Copy)\npub struct ViewPayload {{ field0: u32 }}");
    for (case, (payload, x, y, width, height)) in
        [(11u32, 2u32, 3u32, 5u32, 7u32), (u32::MAX, 0, 1, 1, 1)]
            .into_iter()
            .enumerate()
    {
        let rect = Rect {
            x,
            y,
            width,
            height,
        };
        let sub = SubImage::new(ViewPayload(payload), rect);
        let inner = std::ops::Deref::deref(&sub);
        println!("test \"subimage deref projection {case}\" {{");
        println!("    let payload = ViewPayload {{ field0: {payload} }}");
        println!(
            "    let s = images__sub_image__SubImage_I__new<ViewPayload>(payload, Rect {{ x: {x}, y: {y}, width: {width}, height: {height} }})"
        );
        println!("    let inner = images__sub_image__SubImage_I__deref<ViewPayload>(s)");
        println!(
            "    assert inner.image.field0 == {payload} && inner.xoffset == {} && inner.yoffset == {} && inner.xstride == {} && inner.ystride == {}",
            inner.xoffset, inner.yoffset, inner.xstride, inner.ystride
        );
        println!("}}");
    }
}

fn imageproc_borrow_snapshots() {
    println!("test \"column lengths use height on non-square images\" {{");
    println!("    let color = Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}");
    for (case, (width, height)) in [(3, 0), (1, 7), (4, 2)].into_iter().enumerate() {
        let image = image::GrayImage::new(width, height);
        println!("    let image{case} = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{ width: {width}, height: {height}, color: color.clone(), data: {:?}, _phantom: () }}", image.as_raw());
        println!("    let column{case} = Column {{ image: image{case}, column: {} }}", width - 1);
        println!("    assert distance_transform__Column_____len(column{case}) == {}", image.height());
    }
    println!("}}");
    println!("test \"imageproc kernel slice snapshot\" {{");
    for (case, (data, width, height)) in [
        (vec![1i32, 0, -1, 2, 0, -2], 3u32, 2u32),
        (vec![4i32, 9, 7, 11], 2, 2),
    ]
    .into_iter()
    .enumerate()
    {
        let kernel = imageproc::kernel::Kernel::new(&data, width, height);
        println!("    let data{case}: Vec<i32> = {data:?}");
        println!(
            "    let k{case}: Kernel<i32> = kernel__Kernel__a__K__new(data{case}, {width}, {height})"
        );
        println!("    assert k{case}.width == {width} && k{case}.height == {height}");
        for x in 0..width {
            for y in 0..height {
                println!(
                    "    assert k{case}.data[{}] == {}",
                    (y * width + x) as usize,
                    kernel.get(x, y)
                );
            }
        }
    }
    println!("}}");
    println!("test \"vertical seam energy snapshot\" {{");
    for (case, (width, height, pixels)) in [
        (2u32, 2u32, vec![1u8, 100, 100, 1]),
        (3u32, 2u32, vec![1u8, 100, 10, 100, 1, 10]),
    ]
    .into_iter()
    .enumerate()
    {
        let image = imageproc::image::GrayImage::from_raw(width, height, pixels).unwrap();
        let seams = imageproc::seam_carving::find_vertical_seams(&image);
        let energies = seams.seam_energies();
        println!(
            "    let vs{case} = VerticalSeams {{ deltas: [], seam_energies: {energies:?}, width: {width}, height: {height} }}"
        );
        println!("    let out{case} = seam_carving__VerticalSeams_seam_energies(vs{case})");
        println!("    assert out{case}.len() == {}", energies.len());
        for (i, energy) in energies.iter().enumerate() {
            println!("    assert out{case}[{i}] == {energy}");
        }
    }
    println!("}}");
}

fn image_dimensions() {
    use typed_external::dimensions_original::{Encoder, check_for_overflow};

    println!("test \"bitmap dimension errors\" {{");
    for (w, h, channels) in [(2, 3, 4), (0, 1, 4), (-1, 2, 1), (2, 2, usize::MAX)] {
        let call = format!("try check_for_overflow({w}i32, {h}i32, {channels}u64)");
        match check_for_overflow(w, h, channels) {
            Ok(()) => println!("    assert match ({call}) {{ .Ok(_) => true, _ => false }}"),
            Err(image::ImageError::Unsupported(err)) => {
                let image::error::UnsupportedErrorKind::GenericFeature(reason) = err.kind() else {
                    panic!("unexpected bitmap error")
                };
                println!("    assert match ({call}) {{ .Err(e) => match e.value {{ .Unsupported {{ field0: u }} => match u.kind {{ .GenericFeature {{ field0: s }} => s == {reason:?}, _ => false }}, _ => false }}, _ => false }}");
            }
            Err(e) => panic!("{e}"),
        }
    }
    println!("}}");
    println!("test \"gif dimension errors\" {{");
    println!("    let g = GifEncoderView<u8> {{ w: .None, speed: 1, repeat: .None }}");
    for (w, h) in [(0, 0), (65535, 65534), (65536, 8), (1, u32::MAX)] {
        let call = format!("try codecs__gif__GifEncoder_W__gif_dimensions<u8>(g, {w}, {h})");
        match Encoder.gif_dimensions(w, h) {
            Ok((x, y)) => println!("    assert match ({call}) {{ .Ok(p) => p.0 == {x} && p.1 == {y}, _ => false }}"),
            Err(image::ImageError::Parameter(err)) => {
                assert!(matches!(err.kind(), image::error::ParameterErrorKind::DimensionMismatch));
                println!("    assert match ({call}) {{ .Err(e) => match e.value {{ .Parameter {{ field0: p }} => p.kind is .DimensionMismatch, _ => false }}, _ => false }}");
            }
            Err(e) => panic!("{e}"),
        }
    }
    println!("}}");
}

fn image_private_borrow_snapshots() {
    println!("test \"HDR iterator byte view constructors\" {{");
    for (case, input) in [&b""[..], &b"abcabc"[..], &[0u8, 255, 255, 255, 9][..]]
        .into_iter()
        .enumerate()
    {
        let run = RunIterator::new(input);
        println!("    let bytes{case}: Vec<u8> = {input:?}");
        println!("    let run{case} = codecs__hdr__encoder__RunIterator__a__new(bytes{case})");
        println!("    assert run{case}.curidx == {}", run.curidx);
        println!("    assert run{case}.data.len() == {}", run.data.len());
        for (i, byte) in run.data.iter().enumerate() {
            println!("    assert run{case}.data[{i}] == {byte}");
        }
        let combined = NorunCombineIterator::new(input);
        println!(
            "    let combine{case} = codecs__hdr__encoder__NorunCombineIterator__a__new(bytes{case})"
        );
        println!(
            "    assert combine{case}.runiter.curidx == {}",
            combined.runiter.curidx
        );
        println!(
            "    assert combine{case}.runiter.data.len() == {}",
            combined.runiter.data.len()
        );
        println!("    assert combine{case}.prev.is_none()");
    }
    println!("}}");
    println!("test \"PNM flat sample views\" {{");
    for (case, input) in [&b""[..], &b"abc"[..], &[0u8, 128, 255][..]]
        .into_iter()
        .enumerate()
    {
        let samples = FlatSamples::from(input);
        println!("    let bytes{case}: Vec<u8> = {input:?}");
        println!("    let fs{case} = codecs__pnm__encoder__FlatSamples__a__from(bytes{case})");
        println!(
            "    assert codecs__pnm__encoder__FlatSamples__a__len(fs{case}) == {}",
            samples.len()
        );
        for max in [0u32, 127, 255] {
            println!(
                "    assert codecs__pnm__encoder__FlatSamples__a__all_smaller(fs{case}, {max}) == {}",
                samples.all_smaller(max)
            );
        }
    }
    for (case, input) in [&[][..] as &[u16], &[1u16, 255, 256, u16::MAX][..]]
        .into_iter()
        .enumerate()
    {
        let samples = FlatSamples::from(input);
        println!("    let words{case}: Vec<u16> = {input:?}");
        println!("    let fw{case} = codecs__pnm__encoder__FlatSamples__a__from_2(words{case})");
        println!(
            "    assert codecs__pnm__encoder__FlatSamples__a__len(fw{case}) == {}",
            samples.len()
        );
        for max in [0u32, 255, 256, 65535] {
            println!(
                "    assert codecs__pnm__encoder__FlatSamples__a__all_smaller(fw{case}, {max}) == {}",
                samples.all_smaller(max)
            );
        }
    }
    println!("}}");
}

fn pixel_borrows() {
    use image::{Luma, LumaA, Pixel, Rgb, Rgba};
    use std::ops::Index;
    for (case, pixel) in [Rgb([3u8, 9, 255]), Rgb([0, 128, 7])]
        .into_iter()
        .enumerate()
    {
        println!("test \"Rgb shared channels {case}\" {{");
        println!("    let p: Rgb<u8> = Rgb<u8> {{ field0: {:?} }}", pixel.0);
        println!("    let c = color__Rgb_T__channels(p)");
        println!("    assert c.len() == {}", pixel.channels().len());
        for (i, expected) in pixel.channels().iter().enumerate() {
            println!("    assert c[{i}] == {expected}u8");
        }
        for (i, expected) in pixel.channels().iter().enumerate() {
            println!(
                "    assert color__Rgb_T__index(p, {i}) == {}",
                pixel.index(i)
            );
            assert_eq!(*expected, *pixel.index(i));
        }
        println!("}}");
    }
    for (case, pixel) in [Luma([17u8]), Luma([255])].into_iter().enumerate() {
        println!("test \"Luma shared channels {case}\" {{");
        println!("    let p: Luma<u8> = Luma<u8> {{ field0: {:?} }}", pixel.0);
        println!(
            "    assert color__Luma_T__channels(p)[0] == {}",
            pixel.channels()[0]
        );
        println!(
            "    assert color__Luma_T__index(p, 0) == {}",
            pixel.index(0)
        );
        println!("}}");
    }
    for (case, pixel) in [Rgba([1u8, 2, 3, 4]), Rgba([9, 8, 7, 6])]
        .into_iter()
        .enumerate()
    {
        println!("test \"Rgba shared channels {case}\" {{");
        println!("    let p: Rgba<u8> = Rgba<u8> {{ field0: {:?} }}", pixel.0);
        println!(
            "    assert color__Rgba_T__channels(p)[3] == {}",
            pixel.channels()[3]
        );
        println!(
            "    assert color__Rgba_T__index(p, 2) == {}",
            pixel.index(2)
        );
        println!(
            "    assert color__Rgba_T__alpha__u8(p) == {}",
            pixel.alpha()
        );
        println!("}}");
    }
    for (case, pixel) in [Rgba([300u16, 400, 500, 600]), Rgba([9, 8, 7, u16::MAX])]
        .into_iter()
        .enumerate()
    {
        println!("test \"Rgba u16 alpha {case}\" {{");
        println!(
            "    let p: Rgba<u16> = Rgba<u16> {{ field0: {:?} }}",
            pixel.0
        );
        println!(
            "    assert color__Rgba_T__alpha__u16(p) == {}",
            pixel.alpha()
        );
        println!("}}");
    }
    for (case, pixel) in [LumaA([8u8, 9]), LumaA([200, 255])].into_iter().enumerate() {
        println!("test \"LumaA shared channels {case}\" {{");
        println!(
            "    let p: LumaA<u8> = LumaA<u8> {{ field0: {:?} }}",
            pixel.0
        );
        println!(
            "    assert color__LumaA_T__channels(p)[1] == {}",
            pixel.channels()[1]
        );
        println!(
            "    assert color__LumaA_T__index(p, 0) == {}",
            pixel.index(0)
        );
        println!(
            "    assert color__LumaA_T__alpha__u8(p) == {}",
            pixel.alpha()
        );
        println!("}}");
    }
    for (case, pixel) in [LumaA([300u16, 400]), LumaA([200, u16::MAX])]
        .into_iter()
        .enumerate()
    {
        println!("test \"LumaA u16 alpha {case}\" {{");
        println!(
            "    let p: LumaA<u16> = LumaA<u16> {{ field0: {:?} }}",
            pixel.0
        );
        println!(
            "    assert color__LumaA_T__alpha__u16(p) == {}",
            pixel.alpha()
        );
        println!("}}");
    }
}

fn kth_factor_slice_get() {
    println!("test \"kth factor checked slice access\" {{");
    for (n, k) in [(1, 1), (4, 4), (7, 2), (12, 3), (950, 5), (12, 7)] {
        println!(
            "    assert kth_factor({n}, {k}) == {}",
            the_algorithms_rust::number_theory::kth_factor(n, k)
        );
    }
    println!("}}");
}

fn json_digit_first() {
    println!("test \"json first digit byte\" {{");
    for input in ["", "0", "9abc", "x9", "é9"] {
        println!(
            "    assert starts_with_digit({input:?}) == {}",
            starts_with_digit(input)
        );
    }
    println!("}}");
}

fn pnm_optional_snapshots() {
    use image::codecs::pnm::{
        ArbitraryHeader, ArbitraryTuplType, BitmapHeader, GraymapHeader, PixmapHeader, PnmDecoder,
        PnmHeader, SampleEncoding,
    };
    println!("test \"PNM optional bitmap snapshot\" {{");
    let bitmap = BitmapHeader {
        encoding: SampleEncoding::Binary,
        height: 3,
        width: 5,
    };
    let header = PnmHeader::from(bitmap);
    println!("    let bitmap = BitmapHeader {{ encoding: .Binary, height: 3, width: 5 }}");
    println!("    let header = codecs__pnm__header__PnmHeader_from(bitmap)");
    println!(
        "    assert match codecs__pnm__header__PnmHeader_as_bitmap(header) {{ .Some(h) => h.width == {} && h.height == {}, _ => false }}",
        header.as_bitmap().unwrap().width,
        header.as_bitmap().unwrap().height
    );
    println!("    assert codecs__pnm__header__PnmHeader_as_graymap(header).is_none()");
    println!("    assert codecs__pnm__header__PnmHeader_as_pixmap(header).is_none()");
    println!("    assert codecs__pnm__header__PnmHeader_as_arbitrary(header).is_none()");
    println!("}}");

    println!("test \"PNM optional graymap snapshot\" {{");
    let graymap = GraymapHeader {
        encoding: SampleEncoding::Ascii,
        height: 4,
        width: 6,
        maxwhite: 255,
    };
    let header = PnmHeader::from(graymap);
    println!(
        "    let graymap = GraymapHeader {{ encoding: .Ascii, height: 4, width: 6, maxwhite: 255 }}"
    );
    println!("    let header = codecs__pnm__header__PnmHeader_from_2(graymap)");
    println!(
        "    assert match codecs__pnm__header__PnmHeader_as_graymap(header) {{ .Some(h) => h.width == {} && h.height == {} && h.maxwhite == {}, _ => false }}",
        header.as_graymap().unwrap().width,
        header.as_graymap().unwrap().height,
        header.as_graymap().unwrap().maxwhite
    );
    println!("    assert codecs__pnm__header__PnmHeader_as_bitmap(header).is_none()");
    println!("}}");

    println!("test \"PNM optional pixmap snapshot\" {{");
    let pixmap = PixmapHeader {
        encoding: SampleEncoding::Binary,
        height: 2,
        width: 7,
        maxval: 1023,
    };
    let header = PnmHeader::from(pixmap);
    println!(
        "    let pixmap = PixmapHeader {{ encoding: .Binary, height: 2, width: 7, maxval: 1023 }}"
    );
    println!("    let header = codecs__pnm__header__PnmHeader_from_3(pixmap)");
    println!(
        "    assert match codecs__pnm__header__PnmHeader_as_pixmap(header) {{ .Some(h) => h.width == {} && h.height == {} && h.maxval == {}, _ => false }}",
        header.as_pixmap().unwrap().width,
        header.as_pixmap().unwrap().height,
        header.as_pixmap().unwrap().maxval
    );
    println!("    assert codecs__pnm__header__PnmHeader_as_graymap(header).is_none()");
    println!("}}");

    println!("test \"PNM optional arbitrary snapshot\" {{");
    let arbitrary = ArbitraryHeader {
        height: 8,
        width: 9,
        depth: 1,
        maxval: 4095,
        tupltype: Some(ArbitraryTuplType::Grayscale),
    };
    let header = PnmHeader::from(arbitrary);
    println!(
        "    let arbitrary = ArbitraryHeader {{ height: 8, width: 9, depth: 1, maxval: 4095, tupltype: Option<ArbitraryTuplType>.Some(ArbitraryTuplType.Grayscale) }}"
    );
    println!("    let header = codecs__pnm__header__PnmHeader_from_4(move arbitrary)");
    println!(
        "    assert match codecs__pnm__header__PnmHeader_as_arbitrary(header) {{ .Some(h) => h.width == {} && h.height == {} && h.depth == {} && h.maxval == {} && h.tupltype.is_some(), _ => false }}",
        header.as_arbitrary().unwrap().width,
        header.as_arbitrary().unwrap().height,
        header.as_arbitrary().unwrap().depth,
        header.as_arbitrary().unwrap().maxval
    );
    println!("    assert codecs__pnm__header__PnmHeader_as_pixmap(header).is_none()");
    println!("}}");

    println!("test \"PNM decoder header snapshot\" {{");
    let encoded = b"P5\n4 3\n255\n";
    let decoder = PnmDecoder::new(&encoded[..]).unwrap();
    let expected = decoder.header();
    println!("    let bytes: Vec<u8> = {:?}", encoded.to_vec());
    println!(
        "    let graymap = GraymapHeader {{ encoding: .Binary, height: 3, width: 4, maxwhite: 255 }}"
    );
    println!("    let header = codecs__pnm__header__PnmHeader_from_2(graymap)");
    println!(
        "    let decoder = PnmDecoder<[u8]> {{ reader: bytes, header: header, tuple: .GrayU8 }}"
    );
    println!("    let got = codecs__pnm__decoder__PnmDecoder_R__header(decoder)");
    println!(
        "    assert match got.decoded {{ .Graymap {{ field0: h }} => h.width == {} && h.height == {} && h.maxwhite == {}, _ => false }}",
        expected.width(),
        expected.height(),
        expected.maximal_sample()
    );
    println!("}}");
}

fn pnm_reference_snapshots() {
    use image::ExtendedColorType;
    use image::codecs::pnm::{BitmapHeader, PnmHeader, SampleEncoding};
    use pnm_snapshot_original::{
        CheckedDimensions, CheckedHeader, CheckedHeaderColor, CheckedImageBuffer, FlatSamples,
        TupleEncoding, TupltypeWriter, UncheckedHeader,
    };

    println!("test \"PNM tuple type display snapshot\" {{");
    for (value, input) in [
        (
            Some(ArbitraryTuplType::BlackAndWhite),
            "Option<ArbitraryTuplType>.Some(ArbitraryTuplType.BlackAndWhite)",
        ),
        (
            Some(ArbitraryTuplType::GrayscaleAlpha),
            "Option<ArbitraryTuplType>.Some(ArbitraryTuplType.GrayscaleAlpha)",
        ),
        (
            Some(ArbitraryTuplType::Custom("custom space".to_owned())),
            "Option<ArbitraryTuplType>.Some(ArbitraryTuplType.Custom { field0: \"custom space\" })",
        ),
        (None, "Option<ArbitraryTuplType>.None"),
    ] {
        let expected = format!("{}", TupltypeWriter(&value));
        println!(
            "    assert codecs__pnm__header__PnmHeader__write__TupltypeWriter_____fmt(TupltypeWriter {{ field0: {input} }}) == {expected:?}"
        );
    }
    println!("}}");

    println!("test \"PNM checked header reference snapshot\" {{");
    let bitmap = BitmapHeader {
        encoding: SampleEncoding::Binary,
        height: 3,
        width: 5,
    };
    let header = PnmHeader::from(bitmap);
    let samples = [7u8, 8, 9];
    let flat = FlatSamples::U8(&samples);
    let unchecked = UncheckedHeader { header: &header };
    let dimensions = CheckedDimensions {
        unchecked,
        width: 5,
        height: 3,
    };
    let color = CheckedHeaderColor {
        dimensions,
        color: ExtendedColorType::L1,
    };
    let checked = CheckedHeader {
        color,
        encoding: TupleEncoding::Bytes { samples: flat },
        _image: CheckedImageBuffer {
            _image: flat,
            _width: 5,
            _height: 3,
            _color: ExtendedColorType::L1,
        },
    };
    let expected = checked.header();
    println!("    let header = PnmHeader {{ decoded: HeaderRecord.Bitmap {{ field0: BitmapHeader {{ encoding: .Binary, height: 3, width: 5 }} }}, encoded: Option<Vec<u8>>.None }}");
    println!("    let unchecked = UncheckedHeader {{ header: move header }}");
    println!("    let dimensions = CheckedDimensions {{ unchecked: move unchecked, width: 5, height: 3 }}");
    println!("    let color = CheckedHeaderColor {{ dimensions: move dimensions, color: .L1 }}");
    println!("    let imagebuf = CheckedImageBuffer {{ _image: FlatSamples.U8 {{ field0: [7u8, 8u8, 9u8] }}, _width: 5, _height: 3, _color: .L1 }}");
    println!("    let checked = CheckedHeader {{ color: move color, encoding: TupleEncoding.Bytes {{ samples: FlatSamples.U8 {{ field0: [7u8, 8u8, 9u8] }} }}, _image: move imagebuf }}");
    println!("    let got = codecs__pnm__encoder__CheckedHeader__a__header(checked)");
    println!(
        "    assert match got.decoded {{ .Bitmap {{ field0: h }} => h.width == {} && h.height == {} && match h.encoding {{ .Binary => true, _ => false }}, _ => false }}",
        expected.width(),
        expected.height()
    );
    println!("}}");
}

fn animation_nonzero_snapshots() {
    use animation_original::Ratio;
    use image::{Delay, Frame, RgbaImage};
    use std::num::NonZeroU32;

    println!("test \"animation nonzero ratios\" {{");
    for (case, numerator, denominator) in [
        (0, 0u32, 1u32),
        (1, 3, 1),
        (2, 6, 4),
        (3, 5, 7),
        (4, u32::MAX, u32::MAX),
    ] {
        let nz = NonZeroU32::new(denominator).unwrap();
        let reduced = Ratio::new(numerator, nz);
        let whole = Ratio::from_whole(numerator);
        println!(
            "    let r{case} = animation__Ratio_new({numerator}u32, {denominator}u32)"
        );
        println!(
            "    assert r{case}.numer == {}u32 && r{case}.denom == {}u32",
            reduced.parts().0,
            reduced.parts().1
        );
        println!(
            "    let w{case} = animation__Ratio_from_whole({numerator}u32)"
        );
        println!(
            "    assert w{case}.numer == {}u32 && w{case}.denom == {}u32",
            whole.parts().0,
            whole.parts().1
        );
    }
    let left = Ratio::new(3, NonZeroU32::new(7).unwrap());
    let right = Ratio::new(5, NonZeroU32::new(8).unwrap());
    for (case, a, b) in [(0, left, right), (1, right, left), (2, left, left)] {
        let ordering = match a.cmp(&b) {
            std::cmp::Ordering::Less => ".Less",
            std::cmp::Ordering::Equal => ".Equal",
            std::cmp::Ordering::Greater => ".Greater",
        };
        println!(
            "    assert match animation__Ratio_cmp(animation__Ratio_new({}u32, {}u32), animation__Ratio_new({}u32, {}u32)) {{ {ordering} => true, _ => false }}",
            a.parts().0,
            a.parts().1,
            b.parts().0,
            b.parts().1
        );
        let some = a.partial_cmp(&b).is_some();
        println!(
            "    assert match animation__Ratio_partial_cmp(animation__Ratio_new({}u32, {}u32), animation__Ratio_new({}u32, {}u32)) {{ .Some(o) => match o {{ {ordering} => true, _ => false }}, .None => false }}",
            a.parts().0,
            a.parts().1,
            b.parts().0,
            b.parts().1
        );
        assert!(some);
    }
    println!("}}");

    println!("test \"animation delays\" {{");
    for (case, numerator, denominator) in [
        (0, 0u32, 1u32),
        (1, 10, 1),
        (2, 100, 10),
        (3, 30, 3),
        (4, 5, 7),
    ] {
        let delay = Delay::from_numer_denom_ms(numerator, denominator);
        let (numer, denom) = delay.numer_denom_ms();
        println!(
            "    let d{case} = animation__Delay_from_numer_denom_ms({numerator}u32, {denominator}u32)"
        );
        println!(
            "    assert animation__Delay_numer_denom_ms(d{case}) == ({numer}u32, {denom}u32)"
        );
        println!(
            "    assert animation__Delay_as_millis(d{case}) == {}u32",
            delay.as_millis()
        );
        println!(
            "    assert animation__Delay_fmt_debug(d{case}) == {:?}",
            format!("{delay:?}")
        );
    }
    for (case, millis) in [(5, 0u32), (6, 20), (7, u32::MAX)] {
        let delay = Delay::from_millis(millis);
        let (numer, denom) = delay.numer_denom_ms();
        println!(
            "    assert animation__Delay_numer_denom_ms(animation__Delay_from_millis({millis}u32)) == ({numer}u32, {denom}u32)"
        );
    }
    println!("}}");

    println!("test \"animation closest bounded fractions\" {{");
    for (denom_bound, nom, denom) in [
        (100u32, 1u32, 3u32),
        (10, 22, 100),
        (1000, 355, 1000),
        (8, 5, 7),
        (20, 1, 2),
    ] {
        let (out_numer, out_denom) =
            animation_original::closest_bounded_fraction(denom_bound, nom, denom);
        println!(
            "    assert animation__Delay_closest_bounded_fraction({denom_bound}u32, {nom}u32, {denom}u32) == ({out_numer}u32, {out_denom}u32)"
        );
    }
    println!("}}");

    println!("test \"animation frames\" {{");
    let buffer = RgbaImage::from_raw(2, 1, vec![1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
    let delay = Delay::from_numer_denom_ms(100, 10);
    let frame = Frame::from_parts(buffer.clone(), 11, 13, delay);
    println!("    let color = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}");
    println!("    let buf = ImageBuffer<Rgba<u8>, Vec<u8>> {{ width: 2, height: 1, _phantom: (), color: color, data: [1u8, 2u8, 3u8, 4u8, 5u8, 6u8, 7u8, 8u8] }}");
    println!("    let fdelay = animation__Delay_from_numer_denom_ms(100u32, 10u32)");
    println!("    let frame = animation__Frame_from_parts(move buf, 11u32, 13u32, fdelay)");
    println!("    assert animation__Frame_left(frame) == {}u32 && animation__Frame_top(frame) == {}u32", frame.left(), frame.top());
    let (numer, denom) = frame.delay().numer_denom_ms();
    println!("    assert animation__Delay_numer_denom_ms(animation__Frame_delay(frame)) == ({numer}u32, {denom}u32)");
    let borrowed = frame.buffer();
    println!("    let copied = animation__Frame_buffer(frame)");
    println!("    assert copied.width == {} && copied.height == {} && copied.data == [1u8, 2u8, 3u8, 4u8, 5u8, 6u8, 7u8, 8u8]", borrowed.width(), borrowed.height());
    let into = frame.clone().into_buffer();
    println!("    let owned = animation__Frame_into_buffer(move frame)");
    println!("    assert owned.width == {} && owned.height == {} && owned.data == copied.data", into.width(), into.height());
    println!("}}");

    println!("test \"jpeg color spaces\" {{");
    use zune_core::colorspace::ColorSpace as ZuneColorSpace;
    let spaces = [
        (ZuneColorSpace::RGB, "Ext_zune_core__colorspace__ColorSpace.RGB"),
        (ZuneColorSpace::RGBA, "Ext_zune_core__colorspace__ColorSpace.RGBA"),
        (ZuneColorSpace::Luma, "Ext_zune_core__colorspace__ColorSpace.Luma"),
        (ZuneColorSpace::LumaA, "Ext_zune_core__colorspace__ColorSpace.LumaA"),
        (ZuneColorSpace::YCbCr, "Ext_zune_core__colorspace__ColorSpace.YCbCr"),
        (ZuneColorSpace::CMYK, "Ext_zune_core__colorspace__ColorSpace.CMYK"),
        (ZuneColorSpace::MultiBand(NonZeroU32::new(5).unwrap()), "Ext_zune_core__colorspace__ColorSpace.MultiBand { field0: 5u32 }"),
    ];
    for (case, (space, input)) in spaces.iter().enumerate() {
        let supported = jpeg_color_original::to_supported_color_space(*space);
        let converted = jpeg_color_original::color_type_from_jpeg(*space);
        let supported_variant = format!("{supported:?}");
        let color_variant = match converted {
            image::ColorType::Rgb8 => ".Rgb8",
            image::ColorType::Rgba8 => ".Rgba8",
            image::ColorType::L8 => ".L8",
            image::ColorType::La8 => ".La8",
            other => panic!("unexpected jpeg color {other:?}"),
        };
        println!(
            "    assert match to_supported_color_space({input}) {{ .{supported_variant} => true, _ => false }}"
        );
        println!(
            "    assert match color__ColorType_from_jpeg({input}) {{ {color_variant} => true, _ => false }}"
        );
        let _ = case;
    }
    println!("}}");

    println!("test \"animation decoder defaults\" {{");
    let default = image::io::DecodedAnimationAttributes::default();
    assert!(matches!(default.loop_count, image::metadata::LoopCount::Infinite));
    println!("    assert match io__decoder__DecodedAnimationAttributes_default().loop_count {{ .Infinite => true, _ => false }}");
    println!("}}");
}

#[derive(Default)]
struct HashWrites {
    bytes: Vec<u8>,
    unsigned: u64,
    signed: i64,
    calls: usize,
}

impl std::hash::Hasher for HashWrites {
    fn finish(&self) -> u64 {
        unreachable!()
    }

    fn write(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    fn write_u64(&mut self, n: u64) {
        self.calls += 1;
        self.unsigned = n;
    }

    fn write_i64(&mut self, n: i64) {
        self.calls += 1;
        self.signed = n;
    }
}

fn number_hash_writes() {
    use std::hash::Hash;
    println!("{}", r#"
struct NumberWrites { calls: u64, unsigned: u64, signed: i64 }
impl BaTrait_core_hash_Hasher for NumberWrites {
    fn write_u64(mut h: Self, n: u64) { h.calls += 1u64
        h.unsigned = n }
    fn write_i64(mut h: Self, n: i64) { h.calls += 1u64
        h.signed = n }
}
test "generic number hash preserves signed writes and normalizes zero" {
    let h = NumberWrites { calls: 0u64, unsigned: 0u64, signed: 0i64 }"#);
    let mut writes = HashWrites::default();
    for input in ["18446744073709551615", "-18", "0.0", "-0.0", "3.25", "-1.5"] {
        let number: serde_json::Number = input.parse().unwrap();
        let arg = if let Some(n) = number.as_u64() {
            format!("PosInt {{ field0: {n}u64 }}")
        } else if let Some(n) = number.as_i64() {
            format!("NegInt {{ field0: {n}i64 }}")
        } else {
            format!("Float {{ field0: {input}f64 }}")
        };
        number.hash(&mut writes);
        assert!(writes.bytes.is_empty());
        println!("    number__N_hash<NumberWrites>(N.{arg}, mut h)");
        println!("    assert h.calls == {}u64 && h.unsigned == {}u64 && h.signed == {}i64",
            writes.calls, writes.unsigned, writes.signed);
    }
    println!("}}");
}

fn maybe_static_str_snapshots() {
    use maybe_static_original::MaybeStaticStr;
    use std::hash::Hash;
    let owned = String::from("borrowed text");
    let cases = [
        (
            MaybeStaticStr::Static(""),
            "MaybeStaticStr.Static { field0: \"\" }",
        ),
        (
            MaybeStaticStr::Borrowed("é"),
            "MaybeStaticStr.Borrowed { field0: \"é\" }",
        ),
        (
            MaybeStaticStr::Static("é"),
            "MaybeStaticStr.Static { field0: \"é\" }",
        ),
        (
            MaybeStaticStr::Static("é水"),
            "MaybeStaticStr.Static { field0: \"é水\" }",
        ),
        (
            MaybeStaticStr::Static("static text"),
            "MaybeStaticStr.Static { field0: \"static text\" }",
        ),
        (
            MaybeStaticStr::Borrowed(&owned),
            "MaybeStaticStr.Borrowed { field0: \"borrowed text\" }",
        ),
    ];
    println!("{}", r#"
struct TextWrites { bytes: Vec<u8> }
impl BaTrait_core_hash_Hasher for TextWrites {
    fn write_str(mut h: Self, s: str) {
        let bytes: [u8] = s
        for b in bytes { h.bytes.push(b) }
        h.bytes.push(255u8)
    }
}
test "MaybeStaticStr reference snapshots" {
    let h = TextWrites { bytes: Vec<u8>.new() }"#);
    let mut writes = HashWrites::default();
    for (left, left_input) in &cases {
        left.hash(&mut writes);
        println!("    MaybeStaticStr_____hash<TextWrites>({left_input}, mut h)");
        println!("    assert h.bytes.len() == {}u64", writes.bytes.len());
        for (i, byte) in writes.bytes.iter().enumerate() {
            println!("    assert h.bytes[{i}] == {byte}u8");
        }
        println!(
            "    assert MaybeStaticStr__a__get({left_input}) == {:?}",
            left.get()
        );
        for (right, right_input) in &cases {
            println!(
                "    assert MaybeStaticStr_____eq({left_input}, {right_input}) == {}",
                left == right
            );
            let order = left.cmp(right);
            println!(
                "    assert match MaybeStaticStr_____cmp({left_input}, {right_input}) {{ .{order:?} => true, _ => false }}"
            );
            let partial = left.partial_cmp(right).unwrap();
            println!(
                "    assert match MaybeStaticStr_____partial_cmp({left_input}, {right_input}) {{ .Some(.{partial:?}) => true, _ => false }}"
            );
        }
    }
    println!("}}");
}

fn record_snapshots() {
    let mut builder = log::Record::builder();
    let default = builder.build();
    assert_eq!(default.args().to_string(), "");
    println!("test \"record setters return the updated view\" {{");
    println!("    let b = Record__a__builder()");
    println!("    let initial = RecordBuilder__a__build(b)");
    for ctor in ["RecordBuilder__a__new", "RecordBuilder_____default"] {
        println!("    let fresh = RecordBuilder__a__build({ctor}())");
        println!("    assert Record__a__target(fresh) == {:?}", default.target());
        println!("    assert match Record__a__level(fresh) {{ .{:?} => true, _ => false }}", default.level());
        println!("    assert Record__a__line(fresh) == Option<u32>.{:?}", default.line());
    }
    macro_rules! update {
        ($field:ident, $value:expr, $input:expr) => {{
            let snapshot = builder.$field($value).build();
            let field = stringify!($field);
            println!(
                "    let updated_{field} = RecordBuilder__a__{field}(mut b, {})",
                $input
            );
            println!("    assert updated_{field}.len() == 1");
            println!("    let built_{field} = RecordBuilder__a__build(b)");
            for source in ["b.record".to_string(), format!("updated_{field}[0].record"), format!("built_{field}")] {
                println!(
                    "    assert match Record__a__level({source}) {{ .{:?} => true, _ => false }}",
                    snapshot.level()
                );
                println!(
                    "    assert Record__a__target({source}) == {:?}",
                    snapshot.target()
                );
                println!(
                    "    assert Record__a__line({source}) == Option<u32>.{:?}",
                    snapshot.line()
                );
                for (name, expected) in [
                    ("module_path", snapshot.module_path()),
                    ("module_path_static", snapshot.module_path_static()),
                    ("file", snapshot.file()),
                    ("file_static", snapshot.file_static()),
                ] {
                    println!("    assert Record__a__{name}({source}) == Option<str>.{expected:?}");
                }
            }
        }};
    }
    let meta = log::Metadata::builder()
        .level(log::Level::Error)
        .target("α")
        .build();
    update!(metadata, meta.clone(), r#"Metadata { level: .Error, target: "α" }"#);
    update!(level, log::Level::Trace, ".Trace");
    update!(target, "é", r#""é""#);
    update!(module_path_static, Some("core"), r#".Some("core")"#);
    update!(module_path, Some("水"), r#".Some("水")"#);
    update!(file, Some("test.rs"), r#".Some("test.rs")"#);
    update!(file_static, None, ".None");
    update!(line, Some(37), ".Some(37)");
    println!("    assert Record__a__target(initial) == {:?}", default.target());
    println!("    assert Record__a__line(initial) == Option<u32>.{:?}", default.line());
    println!("    assert Record__a__target(built_metadata) == {:?}", meta.target());
    println!("}}");
    for (i, line) in [None, Some(0), Some(u32::MAX)].into_iter().enumerate() {
        let mut builder = log::Record::builder();
        builder.level(log::Level::Warn).target("é").line(line);
        let (module, file) = match i {
            0 => (".None", ".None"),
            1 => {
                builder.module_path_static(Some("core")).file(Some("水"));
                (
                    ".Some(.Static { field0: \"core\" })",
                    ".Some(.Borrowed { field0: \"水\" })",
                )
            }
            _ => {
                builder
                    .module_path(Some(""))
                    .file_static(Some("src/lib.rs"));
                (
                    ".Some(.Borrowed { field0: \"\" })",
                    ".Some(.Static { field0: \"src/lib.rs\" })",
                )
            }
        };
        let record = builder.build();
        log::logger().log(&record);
        println!("test \"borrowed record {i}\" {{");
        println!("    let meta = Metadata {{ level: .Warn, target: \"é\" }}");
        println!(
            "    let r = Record {{ metadata: meta, args: BaFmtArguments {{ text: \"\", literal: Option<str>.Some(\"\") }}, module_path: {module}, file: {file}, line: .{line:?} }}"
        );
        println!("    NopLogger_log(NopLogger {{}}, r)");
        println!(
            "    assert Record__a__metadata(r).target == {:?}",
            record.metadata().target()
        );
        println!(
            "    assert match Record__a__level(r) {{ .{:?} => true, _ => false }}",
            record.level()
        );
        println!("    assert Record__a__target(r) == {:?}", record.target());
        println!("    assert (Record__a__args(r).literal) == Option<str>.Some(\"\")");
        println!("    assert (Record__a__args(r).text) == \"\"");
        println!(
            "    assert Record__a__line(r) == Option<u32>.{:?}",
            record.line()
        );
        for (field, expected) in [
            ("module_path", record.module_path()),
            ("module_path_static", record.module_path_static()),
            ("file", record.file()),
            ("file_static", record.file_static()),
        ] {
            println!("    assert Record__a__{field}(r) == Option<str>.{expected:?}");
        }
        println!("}}");
    }
}

fn view_flat_snapshots() {
    use image::{FlatSamples, Rgb};
    let data = [1u8, 2, 3, 4, 5, 6];
    let layout = image::flat::SampleLayout::row_major_packed(3, 2, 1);
    let mut flat = FlatSamples {
        samples: data,
        layout,
        color_hint: None,
    };
    println!("test \"View flat descriptor snapshots\" {{");
    println!(
        "    let layout = SampleLayout {{ channels: 3, channel_stride: 1, width: 2, width_stride: 3, height: 1, height_stride: {} }}",
        layout.height_stride
    );
    println!(
        "    let flat = FlatSamples_2<[u8; 6]> {{ samples: {data:?}, layout: layout, color_hint: .None }}"
    );
    for name in ["View", "ViewMut"] {
        let descriptor = if name == "View" {
            let view = flat.as_view::<Rgb<u8>>().unwrap();
            (view.flat().layout, view.flat().samples.as_ref().to_vec())
        } else {
            let view = flat.as_view_mut::<Rgb<u8>>().unwrap();
            (view.flat().layout, view.flat().samples.as_ref().to_vec())
        };
        println!(
            "    let v{name} = {name}<[u8; 6], Rgb<u8>> {{ inner: flat.clone(), phantom: () }}"
        );
        println!("    let got{name} = images__flat__{name}_Buffer__P__flat(v{name})");
        let l = descriptor.0;
        println!(
            "    assert got{name}.layout.width == {} && got{name}.layout.height == {} && got{name}.layout.channels == {}",
            l.width, l.height, l.channels
        );
        for (i, value) in descriptor.1.iter().enumerate() {
            println!("    assert got{name}.samples[{i}] == {value}");
        }
    }
    println!("}}");
}

fn dynamic_flat_snapshots() {
    use image::{DynamicImage, ImageBuffer, Luma, LumaA, Rgb, Rgba};

    fn print_u8(case: usize, width: u32, height: u32, data: Vec<u8>, positive: bool) {
        let image = if positive {
            DynamicImage::ImageRgba8(ImageBuffer::<Rgba<u8>, _>::from_vec(width, height, data.clone()).unwrap())
        } else {
            DynamicImage::ImageLuma16(ImageBuffer::<Luma<u16>, _>::from_vec(width, height, vec![0u16; (width * height) as usize]).unwrap())
        };
        let expected = image.as_flat_samples_u8();
        println!("test \"dynamic flat u8 {case}\" {{");
        println!("    let color = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}");
        if positive {
            println!("    let data: Vec<u8> = {data:?}");
            println!("    let buf = ImageBuffer<Rgba<u8>, Vec<u8>> {{ width: {width}, height: {height}, _phantom: (), color: color, data: data }}");
            println!("    let img = DynamicImage.ImageRgba8 {{ field0: buf }}");
        } else {
            let zeros = vec![0u16; (width * height) as usize];
            println!("    let data: Vec<u16> = {zeros:?}");
            println!("    let buf = ImageBuffer<Luma<u16>, Vec<u16>> {{ width: {width}, height: {height}, _phantom: (), color: color, data: data }}");
            println!("    let img = DynamicImage.ImageLuma16 {{ field0: buf }}");
        }
        println!("    let out = images__dynimage__DynamicImage_as_flat_samples_u8(img)");
        match expected {
            Some(flat) => {
                println!("    assert match out {{ .Some(f) => f.layout.width == {} && f.layout.height == {} && f.layout.channels == {} && f.samples.len() == {}u64, .None => false }}", flat.layout.width, flat.layout.height, flat.layout.channels, flat.samples.len());
                for (i, value) in flat.samples.iter().enumerate() {
                    println!("    assert match out {{ .Some(f) => f.samples[{i}] == {value}, .None => false }}");
                }
            }
            None => println!("    assert out.is_none()"),
        }
        println!("}}");
    }

    fn print_u16(case: usize, width: u32, height: u32, data: Vec<u16>, positive: bool) {
        let image = if positive {
            DynamicImage::ImageRgb16(ImageBuffer::<Rgb<u16>, _>::from_vec(width, height, data.clone()).unwrap())
        } else {
            DynamicImage::ImageLumaA8(ImageBuffer::<LumaA<u8>, _>::from_vec(width, height, vec![0u8; (width * height * 2) as usize]).unwrap())
        };
        let expected = image.as_flat_samples_u16();
        println!("test \"dynamic flat u16 {case}\" {{");
        println!("    let color = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}");
        if positive {
            println!("    let data: Vec<u16> = {data:?}");
            println!("    let buf = ImageBuffer<Rgb<u16>, Vec<u16>> {{ width: {width}, height: {height}, _phantom: (), color: color, data: data }}");
            println!("    let img = DynamicImage.ImageRgb16 {{ field0: buf }}");
        } else {
            let zeros = vec![0u8; (width * height * 2) as usize];
            println!("    let data: Vec<u8> = {zeros:?}");
            println!("    let buf = ImageBuffer<LumaA<u8>, Vec<u8>> {{ width: {width}, height: {height}, _phantom: (), color: color, data: data }}");
            println!("    let img = DynamicImage.ImageLumaA8 {{ field0: buf }}");
        }
        println!("    let out = images__dynimage__DynamicImage_as_flat_samples_u16(img)");
        match expected {
            Some(flat) => {
                println!("    assert match out {{ .Some(f) => f.layout.width == {} && f.layout.height == {} && f.layout.channels == {} && f.samples.len() == {}u64, .None => false }}", flat.layout.width, flat.layout.height, flat.layout.channels, flat.samples.len());
                for (i, value) in flat.samples.iter().enumerate() {
                    println!("    assert match out {{ .Some(f) => f.samples[{i}] == {value}, .None => false }}");
                }
            }
            None => println!("    assert out.is_none()"),
        }
        println!("}}");
    }

    fn print_f32(case: usize, width: u32, height: u32, data: Vec<f32>, positive: bool) {
        let image = if positive {
            DynamicImage::ImageRgba32F(ImageBuffer::<Rgba<f32>, _>::from_vec(width, height, data.clone()).unwrap())
        } else {
            DynamicImage::ImageLuma8(ImageBuffer::<Luma<u8>, _>::from_vec(width, height, vec![0u8; (width * height) as usize]).unwrap())
        };
        let expected = image.as_flat_samples_f32();
        println!("test \"dynamic flat f32 {case}\" {{");
        println!("    let color = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}");
        if positive {
            println!("    let data: Vec<f32> = {data:?}");
            println!("    let buf = ImageBuffer<Rgba<f32>, Vec<f32>> {{ width: {width}, height: {height}, _phantom: (), color: color, data: data }}");
            println!("    let img = DynamicImage.ImageRgba32F {{ field0: buf }}");
        } else {
            let zeros = vec![0u8; (width * height) as usize];
            println!("    let data: Vec<u8> = {zeros:?}");
            println!("    let buf = ImageBuffer<Luma<u8>, Vec<u8>> {{ width: {width}, height: {height}, _phantom: (), color: color, data: data }}");
            println!("    let img = DynamicImage.ImageLuma8 {{ field0: buf }}");
        }
        println!("    let out = images__dynimage__DynamicImage_as_flat_samples_f32(img)");
        match expected {
            Some(flat) => {
                println!("    assert match out {{ .Some(f) => f.layout.width == {} && f.layout.height == {} && f.layout.channels == {} && f.samples.len() == {}u64, .None => false }}", flat.layout.width, flat.layout.height, flat.layout.channels, flat.samples.len());
                for (i, value) in flat.samples.iter().enumerate() {
                    println!("    assert match out {{ .Some(f) => f.samples[{i}] == {value:?}, .None => false }}");
                }
            }
            None => println!("    assert out.is_none()"),
        }
        println!("}}");
    }

    print_u8(0, 2, 1, vec![10u8, 20, 30, 40, 50, 60, 70, 80], true);
    print_u8(1, 1, 1, vec![], false);
    print_u16(0, 1, 2, vec![300u16, 301, 302, 400, 401, 402], true);
    print_u16(1, 1, 1, vec![], false);
    print_f32(0, 1, 1, vec![0.5f32, -1.25, 3.75, 8.0], true);
    print_f32(1, 1, 1, vec![], false);
}

macro_rules! dynamic_flat_case {
    ($case:expr, $variant:ident, $pixel:ty, $pixel_text:expr, $element_text:expr, $data:expr, $method:ident, $blood:expr) => {{
        let data = $data;
        let width = 2u32;
        let height = 1u32;
        let image = DynamicImage::$variant(ImageBuffer::<$pixel, _>::from_vec(width, height, data.clone()).unwrap());
        let expected = image.$method();
        println!("test \"dynamic flat {} {}\" {}", $blood, $case, "{");
        println!("    let color = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}");
        println!("    let data: Vec<{}> = {:?}", $element_text, data);
        println!("    let buf = ImageBuffer<{}, Vec<{}>> {{ width: 2, height: 1, _phantom: (), color: color, data: data }}", $pixel_text, $element_text);
        println!("    let img = DynamicImage.{} {{ field0: buf }}", stringify!($variant));
        println!("    let out = images__dynimage__DynamicImage_as_flat_samples_{}(img)", $blood);
        let flat = expected.unwrap();
        println!("    assert match out {{ .Some(f) => f.layout.width == {} && f.layout.height == {} && f.layout.channels == {} && f.samples.len() == {}u64, .None => false }}", flat.layout.width, flat.layout.height, flat.layout.channels, flat.samples.len());
        for (i, value) in flat.samples.iter().enumerate() {
            println!("    assert match out {{ .Some(f) => f.samples[{i}] == {value:?}, .None => false }}");
        }
        println!("}}");
    }};
}

fn dynamic_flat_variant_snapshots() {
    use image::{DynamicImage, ImageBuffer};

    dynamic_flat_case!("luma8", ImageLuma8, image::Luma<u8>, "Luma<u8>", "u8", vec![9u8, 17], as_flat_samples_u8, "u8");
    dynamic_flat_case!("luma_a8", ImageLumaA8, image::LumaA<u8>, "LumaA<u8>", "u8", vec![9u8, 255, 17, 128], as_flat_samples_u8, "u8");
    dynamic_flat_case!("rgb8", ImageRgb8, image::Rgb<u8>, "Rgb<u8>", "u8", vec![1u8, 2, 3, 4, 5, 6], as_flat_samples_u8, "u8");
    dynamic_flat_case!("luma16", ImageLuma16, image::Luma<u16>, "Luma<u16>", "u16", vec![513u16, 1027], as_flat_samples_u16, "u16");
    dynamic_flat_case!("luma_a16", ImageLumaA16, image::LumaA<u16>, "LumaA<u16>", "u16", vec![513u16, 65535, 1027, 32768], as_flat_samples_u16, "u16");
    dynamic_flat_case!("rgba16", ImageRgba16, image::Rgba<u16>, "Rgba<u16>", "u16", vec![1u16, 2, 3, 4, 5, 6, 7, 8], as_flat_samples_u16, "u16");
    dynamic_flat_case!("luma32f", ImageLuma32F, image::Luma<f32>, "Luma<f32>", "f32", vec![0.25f32, -2.5], as_flat_samples_f32, "f32");
    dynamic_flat_case!("luma_a32f", ImageLumaA32F, image::LumaA<f32>, "LumaA<f32>", "f32", vec![0.25f32, 1.0, -2.5, 0.5], as_flat_samples_f32, "f32");
    dynamic_flat_case!("rgb32f", ImageRgb32F, image::Rgb<f32>, "Rgb<f32>", "f32", vec![0.5f32, 1.5, -2.0, 3.0, -4.5, 5.25], as_flat_samples_f32, "f32");
}

fn sample_layout_snapshots() {
    println!("test \"sample layout packed constructors\" {{");
    for (case, (channels, width, height)) in [
        (1u8, 1u32, 1u32),
        (3, 2, 4),
        (4, 7, 3),
        (u8::MAX, 0, 2),
    ]
    .into_iter()
    .enumerate()
    {
        for row in [true, false] {
            let layout = if row {
                image::flat::SampleLayout::row_major_packed(channels, width, height)
            } else {
                image::flat::SampleLayout::column_major_packed(channels, width, height)
            };
            let call = if row {
                format!("images__flat__SampleLayout_row_major_packed({channels}u8, {width}, {height})")
            } else {
                format!("images__flat__SampleLayout_column_major_packed({channels}u8, {width}, {height})")
            };
            println!(
                "    let l{case}{} = {call}",
                if row { "r" } else { "c" }
            );
            println!(
                "    assert l{case}{}.channels == {} && l{case}{}.width == {} && l{case}{}.height == {} && l{case}{}.width_stride == {}u64 && l{case}{}.height_stride == {}u64",
                if row { "r" } else { "c" }, layout.channels,
                if row { "r" } else { "c" }, layout.width,
                if row { "r" } else { "c" }, layout.height,
                if row { "r" } else { "c" }, layout.width_stride,
                if row { "r" } else { "c" }, layout.height_stride
            );
        }
    }
    println!("}}");
}

fn cipher_expect_snapshots() {
    println!("test \"hill decrypt key snapshots\" {{");
    for (case, key) in [
        vec![vec![1i32, 2], vec![3, 5]],
        vec![vec![1i32, 2, 3], vec![0, 1, 4], vec![0, 0, 1]],
    ]
    .into_iter()
    .enumerate()
    {
        let cipher = hill_extract::HillCipher::new(key.clone()).unwrap();
        let expected = cipher.make_decrypt_key();
        let n = key.len();
        println!("    let key{case}: Vec<Vec<i32>> = {key:?}");
        println!("    let h{case} = HillCipher {{ encrypt_key: key{case}, break_key: {n} }}");
        println!("    let d{case} = ciphers__hill_cipher__HillCipher_make_decrypt_key(h{case})");
        println!("    assert d{case}.len() == {}u64", expected.len());
        for (row, values) in expected.iter().enumerate() {
            println!("    assert d{case}[{row}].len() == {}u64", values.len());
            for (col, value) in values.iter().enumerate() {
                println!("    assert d{case}[{row}][{col}] == {value}");
            }
        }
    }
    println!("}}");
    println!("test \"hill key construction\" {{");
    for (case, key) in [
        vec![vec![1i32, 2], vec![3, 5]],
        vec![vec![-35i32, 38], vec![75, -31]],
        vec![vec![1i32, 2, 3], vec![0, 1, 4], vec![0, 0, 1]],
        vec![],
        vec![vec![1i32, 2], vec![3]],
        vec![vec![2i32, 0], vec![0, 1]],
        vec![vec![1i32, 2], vec![2, 4]],
        vec![vec![3i32, 1], vec![0, -1]],
    ]
    .into_iter()
    .enumerate()
    {
        println!("    let hk{case}: Vec<Vec<i32>> = {key:?}");
        println!("    let hr{case} = try ciphers__hill_cipher__HillCipher_new(hk{case})");
        match hill_extract::HillCipher::new(key) {
            Ok(cipher) => {
                println!("    let hw{case}: Vec<Vec<i32>> = {:?}", cipher.encrypt_key);
                println!("    assert match hr{case} {{ Ok(h) => h.encrypt_key == hw{case} && h.break_key == {}u64, Err(_) => false }}", cipher.break_key);
            }
            Err(text) => {
                println!("    assert match hr{case} {{ Ok(_) => false, Err(e) => e.value == {text:?} }}");
            }
        }
    }
    println!("}}");
    println!("test \"rsa keypair snapshots\" {{");
    for (case, (p, q)) in [(61u64, 53u64), (71, 67)].into_iter().enumerate() {
        let (public, private) = the_algorithms_rust::ciphers::generate_keypair(p, q);
        println!("    let pair{case} = generate_keypair({p}, {q})");
        println!("    assert pair{case}.0.n == {} && pair{case}.0.e == {}", public.n, public.e);
        println!("    assert pair{case}.1.n == {} && pair{case}.1.d == {}", private.n, private.d);
    }
    println!("}}");
}

fn regex_builders() {
    // The pinned crate exposes the syntax options through derived Debug.
    // Compare the entire configuration after each setter to catch resets.
    fn config(builder: &impl std::fmt::Debug) -> String {
        let debug = format!("{builder:?}");
        let (_, fields) = debug.split_once("syntaxc: Config { ").unwrap();
        fields.split_once(" }").unwrap().0.to_owned()
    }
    macro_rules! exercise {
        ($builder:expr, $prefix:literal, $view:literal) => {{
            let mut builder = $builder;
            let initial = config(&builder);
            println!("test \"{} syntax configuration\" {{", $prefix);
            println!("    let cfg = Ext_regex_automata__util__syntax__Config {{ {initial} }}");
            println!(
                "    let b = {} {{ builder: BuilderView {{ pats: [\"a+\"], metac: {}, syntaxc: cfg }} }}",
                $view,
                regex_test_meta_config_expr()
            );
            macro_rules! set {
                ($field:ident, $value:expr) => {{
                    let field = stringify!($field);
                    let expected = config(builder.$field($value));
                    let result = format!("returned_{field}_{}", $value);
                    println!(
                        "    let {result} = builders__{}_{field}(mut b, {})",
                        $prefix, $value
                    );
                    println!("    assert {result}.len() == 1");
                    for subject in ["b".into(), format!("{result}[0]")] {
                        println!("    assert {subject}.builder.pats[0] == \"a+\"");
                        for option in expected.split(", ") {
                            let (name, value) = option.split_once(": ").unwrap();
                            println!("    assert {subject}.builder.syntaxc.{name} == {value}");
                        }
                    }
                }};
            }
            for flag in [true, false] {
                set!(case_insensitive, flag);
                set!(multi_line, flag);
                set!(dot_matches_new_line, flag);
                set!(crlf, flag);
                set!(swap_greed, flag);
                set!(ignore_whitespace, flag);
                set!(unicode, flag);
                set!(octal, flag);
            }
            set!(nest_limit, 0);
            set!(nest_limit, u32::MAX);
            println!("}}");
        }};
    }
    exercise!(
        regex::RegexBuilder::new("a+"),
        "string__RegexBuilder",
        "RegexBuilderView"
    );
    exercise!(
        regex::RegexSetBuilder::new(["a+"]),
        "string__RegexSetBuilder",
        "RegexSetBuilderView"
    );
    exercise!(
        regex::bytes::RegexBuilder::new("a+"),
        "bytes__RegexBuilder",
        "RegexBuilder_2View"
    );
    exercise!(
        regex::bytes::RegexSetBuilder::new(["a+"]),
        "bytes__RegexSetBuilder",
        "RegexSetBuilder_2View"
    );
}


fn regex_debug_text() {
    println!("test \"escape metacharacters and preserve unicode\" {{");
    for text in ["", "hello", "a+b? é", "\\.*+?()|[]{}^$#&-~", "行\n次", "λ\\λ"] {
        let escaped = regex::escape(text);
        let blood = |s: &str| format!("{s:?}").replace('$', "\\u{24}");
        println!("    assert escape({}) == {}", blood(text), blood(&escaped));
    }
    println!("}}");
    // Regex/Match construction is oracle-backed by the real engine. The
    // private Key/Value renderers cannot be constructed directly in Rust, so
    // their expected fragments are parsed out of the real Captures Debug map.
    let pattern = "a+'\"\n\t\r\u{7}é\u{200b}🦀\\\\";
    let string_re = regex::Regex::new(pattern).unwrap();
    let bytes_re = regex::bytes::Regex::new(pattern).unwrap();
    println!("test \"regex debug text unicode oracle\" {{");
    let meta = regex_test_meta_expr(1);
    println!(
        "    assert regex__string__Regex_fmt_debug(Regex_2View {{ meta: {}, pattern: {pattern:?} }}) == {:?}",
        meta,
        format!("{:?}", string_re)
    );
    println!(
        "    assert regex__bytes__Regex_fmt_debug(RegexView {{ meta: {}, pattern: {pattern:?} }}) == {:?}",
        meta,
        format!("{:?}", bytes_re)
    );

    let haystack = "xxa'\"\n\t\r\u{7}é\u{200b}🦀yy";
    let dot = regex::Regex::new("(?s).+").unwrap();
    let mat = dot.find(haystack).unwrap();
    println!(
        "    let mat = Match_2 {{ haystack: {haystack:?}, start: {}u64, end: {}u64 }}",
        mat.start(),
        mat.end()
    );
    println!(
        "    assert regex__string__Match__h__fmt_debug(mat) == {:?}",
        format!("{:?}", mat)
    );

    let named = regex::Regex::new("(?<year>a+)").unwrap();
    let caps = named.captures("aa").unwrap();
    let debug = format!("{:?}", caps);
    let entries = debug
        .strip_prefix("Captures({")
        .and_then(|text| text.strip_suffix("})"))
        .expect("captures debug map shape");
    let mut parts = entries.split(", ");
    let whole = parts.next().expect("whole capture entry");
    let named_entry = parts.next().expect("named capture entry");
    let (whole_key, whole_value) = whole.split_once(": ").expect("whole key/value");
    let (named_key, _) = named_entry.split_once(": ").expect("named key/value");
    println!(
        "    assert _regex__string__Captures__h__as_core__fmt__Debug___fmt__Key__a__fmt_debug(Key_2 {{ field0: 0u64, field1: Option<str>.None }}) == {whole_key:?}"
    );
    println!(
        "    assert _regex__string__Captures__h__as_core__fmt__Debug___fmt__Key__a__fmt_debug(Key_2 {{ field0: 1u64, field1: Option<str>.Some(\"year\") }}) == {named_key:?}"
    );
    println!(
        "    assert _regex__string__Captures__h__as_core__fmt__Debug___fmt__Value__a__fmt_debug(Value_2 {{ field0: Match_2 {{ haystack: \"aa\", start: 0u64, end: 2u64 }} }}) == {whole_value:?}"
    );

    let named_bytes = regex::bytes::Regex::new("(?<year>a+)").unwrap();
    let byte_caps = named_bytes.captures(b"aa").unwrap();
    let byte_debug = format!("{:?}", byte_caps);
    let byte_entries = byte_debug
        .strip_prefix("Captures({")
        .and_then(|text| text.strip_suffix("})"))
        .expect("byte captures debug map shape");
    let mut byte_parts = byte_entries.split(", ");
    let byte_whole = byte_parts.next().expect("whole byte capture entry");
    let byte_named = byte_parts.next().expect("named byte capture entry");
    let (byte_whole_key, _) = byte_whole.split_once(": ").expect("byte whole key/value");
    let (byte_named_key, _) = byte_named.split_once(": ").expect("byte named key/value");
    println!(
        "    assert _regex__bytes__Captures__h__as_core__fmt__Debug___fmt__Key__a__fmt_debug(Key {{ field0: 0u64, field1: Option<str>.None }}) == {byte_whole_key:?}"
    );
    println!(
        "    assert _regex__bytes__Captures__h__as_core__fmt__Debug___fmt__Key__a__fmt_debug(Key {{ field0: 1u64, field1: Option<str>.Some(\"year\") }}) == {byte_named_key:?}"
    );
    println!("}}");
}

fn set_matches_debug() {
    fn emit<Mask: Fn(usize) -> bool>(label: &str, len: usize, capacity: usize, matched: Mask, expected: String) {
        let which = (0..capacity)
            .map(|index| if matched(index) { "true" } else { "false" })
            .collect::<Vec<_>>()
            .join(", ");
        println!("test \"{label}\" {{");
        println!(
            "    assert regexset__bytes__SetMatches_fmt_debug(SetMatches {{ field0: Ext_regex_automata__PatternSet {{ len: {len}u64, which: [{which}] }} }}) == {expected:?}"
        );
        println!(
            "    assert regexset__string__SetMatches_fmt_debug(SetMatches_2 {{ field0: Ext_regex_automata__PatternSet {{ len: {len}u64, which: [{which}] }} }}) == {expected:?}"
        );
        println!("}}\n");
    }

    let set = regex::RegexSet::new(["a", "b", "x+"]).unwrap();
    for (name, haystack) in [("none", "ccc"), ("one", "a"), ("two", "ab"), ("repeat", "xxa")] {
        let matches = set.matches(haystack);
        let len = matches.iter().count();
        let expected = format!("{matches:?}");
        emit(
            &format!("regexset derived debug {name}"),
            len,
            3,
            |index| matches.matched(index),
            expected,
        );
    }
}

fn regex_set_matches() {
    macro_rules! check_set {
        ($matches:expr, $kind:literal, $ty:literal, $case:expr) => {{
            let matches = $matches;
            let which: Vec<_> = (0..matches.len()).map(|i| matches.matched(i)).collect();
            let count = which.iter().filter(|&&value| value).count();
            let prefix = concat!("regexset__", $kind, "__SetMatches");
            println!("test \"regex set {} {}\" {{", $kind, $case);
            println!(
                "    let set = {} {{ field0: Ext_regex_automata__PatternSet {{ len: {count}u64, which: {which:?} }} }}",
                $ty
            );
            println!("    assert {prefix}_matched_any(set) == {}", matches.matched_any());
            println!("    assert {prefix}_matched_all(set) == {}", matches.matched_all());
            println!("    assert {prefix}_len(set) == {}u64", matches.len());
            for i in 0..=matches.len() {
                println!("    assert {prefix}_matched(set, {i}u64) == {}", matches.matched(i));
            }
            let capacity = matches.len();
            let mut borrowed = matches.iter();
            println!("    let borrowed = {prefix}_iter(set)");
            println!("    assert {prefix}Iter__a__fmt_debug(borrowed) == {:?}", format!("{borrowed:?}"));
            let last = borrowed.next_back().map_or("Option<u64>.None".to_string(), |n| format!("Option<u64>.Some({n}u64)"));
            println!("    assert {prefix}Iter__a__next_back(mut borrowed) == {last}");
            println!("    assert {prefix}Iter__a__fmt_debug(borrowed) == {:?}", format!("{borrowed:?}"));
            let mut iter = matches.into_iter();
            println!("    let iter = {prefix}_into_iter(move set)");
            println!("    assert iter.it == (0u64, {capacity}u64)");
            println!("    assert iter.patset.len == {count}u64 && iter.patset.which == {which:?}");
            for step in 0..count + 2 {
                let (lo, hi) = iter.size_hint();
                let hi = hi.map_or("Option<u64>.None".to_string(), |n| format!("Option<u64>.Some({n}u64)"));
                println!("    assert {prefix}IntoIter_size_hint(iter) == ({lo}u64, {hi})");
                let (method, value) = if step % 2 == 0 {
                    ("next", iter.next())
                } else {
                    ("next_back", iter.next_back())
                };
                let expected = value.map_or("Option<u64>.None".to_string(), |n| format!("Option<u64>.Some({n}u64)"));
                println!("    assert {prefix}IntoIter_{method}(mut iter) == {expected}");
            }
            println!("}}");
        }};
    }
    let patterns = ["a", "^a", "α$"];
    let strings = regex::RegexSet::new(patterns).unwrap();
    let bytes = regex::bytes::RegexSet::new(patterns).unwrap();
    for (case, text) in ["", "a", "zaα", "aα"].iter().enumerate() {
        check_set!(strings.matches(text), "string", "SetMatches_2", case);
        check_set!(bytes.matches(text.as_bytes()), "bytes", "SetMatches", case);
    }
    check_set!(regex::RegexSet::empty().matches(""), "string", "SetMatches_2", 4);
    check_set!(regex::bytes::RegexSet::empty().matches(b""), "bytes", "SetMatches", 4);
}

fn regex_capture_names() {
    fn render_item(value: Option<&str>) -> String {
        value.map_or("Option<str>.None".to_string(), |name| {
            format!("Option<str>.Some({name:?})")
        })
    }
    fn render_next(value: Option<Option<&str>>) -> String {
        value.map_or("Option<Option<str>>.None".to_string(), |item| {
            format!("Option<Option<str>>.Some({})", render_item(item))
        })
    }
    fn emit<'n, I: Iterator<Item = Option<&'n str>> + std::fmt::Debug>(
        make: impl Fn() -> I,
        kind: &str,
        case: usize,
        expected_len: usize,
    ) {
        let mut oracle = make();
        let mut values = Vec::new();
        while let Some(value) = oracle.next() {
            values.push(value);
        }
        let len = values.len();
        assert_eq!(len, expected_len);
        assert!(len > 0);
        let rendered = values
            .iter()
            .map(|value| render_item(*value))
            .collect::<Vec<_>>()
            .join(", ");
        // The bound strategy supplies a single pattern's group metadata.
        // Populate both lookup directions from the real engine's names.
        let groups = format!("baGroups{kind}{case}");
        let info = "Ext_regex_automata__util__captures__GroupInfo";
        let index = "Ext_regex_automata__util__primitives__SmallIndex";
        println!("priv fn {groups}() -> {info} {{");
        println!("    let lookup: Map<str, {index}> = Map.new()");
        for (i, name) in values.iter().enumerate() {
            if let Some(name) = name {
                println!("    lookup.insert({name:?}, {index} {{ field0: {i}u32 }})");
            }
        }
        println!("    let start = {index} {{ field0: 2u32 }}");
        println!("    let end = {index} {{ field0: {}u32 }}", len * 2);
        println!("    let names = [{rendered}].to_vec()");
        println!("    {info} {{ field0: {info}Inner {{ slot_ranges: [(start, end)].to_vec(), name_to_index: [lookup].to_vec(), index_to_name: [names].to_vec(), memory_extra: 0u64 }} }}");
        println!("}}");
        println!("test \"regex capture names {kind} {case}\" {{");
        println!("    assert regex__{kind}__Regex_captures_len({groups}) == {len}u64");
        for method in ["capture_locations", "locations"] {
            println!("    let {method} = regex__{kind}__Regex_{method}({groups})");
            println!("    assert regex__{kind}__CaptureLocations_len({method}) == {len}u64");
            println!("    assert {method}.field0.slots.len() == {}u64", len * 2);
            for i in 0..=len {
                println!("    assert regex__{kind}__CaptureLocations_get({method}, {i}u64).is_none()");
            }
        }
        println!("    let names = regex__{kind}__Regex_capture_names({groups})");
        let prefix = format!("regex__{kind}__CaptureNames__r");
        let mut oracle = make();
        println!("    assert {prefix}__fmt_debug(names) == {:?}", format!("{oracle:?}"));
        assert_eq!(oracle.size_hint(), (len, Some(len)));
        println!(
            "    assert {prefix}__size_hint(names) == ({len}u64, Option<u64>.Some({len}u64))"
        );
        for index in 0..len {
            let expected = oracle.next();
            assert_eq!(expected, Some(values[index]));
            println!(
                "    assert {prefix}__next(mut names) == {}",
                render_next(expected)
            );
            let remaining = len - index - 1;
            println!("    assert {prefix}__fmt_debug(names) == {:?}", format!("{oracle:?}"));
            assert_eq!(oracle.size_hint(), (remaining, Some(remaining)));
            println!(
                "    assert {prefix}__size_hint(names) == ({remaining}u64, Option<u64>.Some({remaining}u64))"
            );
        }
        assert_eq!(oracle.next(), None);
        println!(
            "    assert {prefix}__next(mut names) == Option<Option<str>>.None"
        );
        let mut counting = make();
        assert_eq!(counting.next(), Some(values[0]));
        let remaining = counting.count();
        assert_eq!(remaining, len - 1);
        println!("    let rest = regex__{kind}__Regex_capture_names({groups})");
        println!("    assert {prefix}__next(mut rest) == {}", render_next(Some(values[0])));
        println!("    assert {prefix}__count(move rest) == {remaining}u64");
        println!("}}");
    }

    macro_rules! check {
        ($re:expr, $kind:literal, $case:expr) => {{
            let re = $re.unwrap();
            let len = re.captures_len();
            for locs in [re.capture_locations(), re.locations()] {
                assert_eq!(locs.len(), len);
                for i in 0..=len {
                    assert_eq!(locs.get(i), None);
                }
            }
            emit(|| re.capture_names(), $kind, $case, len);
        }};
    }
    for (case, pattern) in [
        r"(?<year>[0-9]+)-(?<month>[0-9]+)(x)?",
        "",
        "(?<prénom>é)(🌷)?",
    ].into_iter().enumerate() {
        check!(regex::Regex::new(pattern), "string", case * 2);
        check!(regex::bytes::Regex::new(pattern), "bytes", case * 2 + 1);
    }
}


fn regex_test_meta_config_expr() -> &'static str {
    "Ext_regex_automata__meta__ConfigView { match_kind: .None, utf8_empty: .None, autopre: .None, which_captures: .None, nfa_size_limit: .None, onepass_size_limit: .None, hybrid_cache_capacity: .None, hybrid: .None, dfa: .None, dfa_size_limit: .None, dfa_state_limit: .None, onepass: .None, backtrack: .None, byte_classes: .None, line_terminator: .None, pool_capacity: .None }"
}

fn regex_test_meta_expr(pattern_len: usize) -> String {
    regex_test_meta_expr_detail(pattern_len, 0, None)
}

fn regex_test_meta_expr_detail(
    pattern_len: usize,
    explicit_len: usize,
    static_len: Option<usize>,
) -> String {
    let props = if pattern_len == 0 {
        "[]".to_owned()
    } else {
        let items = (0..pattern_len)
            .map(|_| "prop.clone()")
            .collect::<Vec<_>>()
            .join(", ");
        format!("[{items}]")
    };
    let mut out = String::new();
    out.push_str(&format!(
        "{{\n        let config = {}\n",
        regex_test_meta_config_expr()
    ));
    out.push_str("        let look = Ext_regex_syntax__hir__LookSet { bits: 0 }\n");
    let static_text = static_len.map_or("Option<u64>.None".to_owned(), |len| {
        format!("Option<u64>.Some({len}u64)")
    });
    out.push_str(&format!(
        "        let prop = Ext_regex_syntax__hir__Properties {{ field0: std.Box.new(Ext_regex_syntax__hir__PropertiesI {{ minimum_len: .None, maximum_len: .None, look_set: look, look_set_prefix: look, look_set_suffix: look, look_set_prefix_any: look, look_set_suffix_any: look, utf8: true, explicit_captures_len: {explicit_len}u64, static_explicit_captures_len: {static_text}, literal: false, alternation_literal: false }}) }}\n"
    ));
    out.push_str(&format!("        let info = Ext_regex_automata__meta__regex__RegexInfoView {{ field0: Ext_regex_automata__meta__regex__RegexInfoIView {{ config: config, props: {props}, props_union: prop }} }}\n"));
    out.push_str("        Ext_regex_automata__meta__RegexView { imp: Ext_regex_automata__meta__regex__RegexIView { info: info } }\n    }");
    out
}

fn regex_test_splitn_expr(limit: usize) -> String {
    let meta = regex_test_meta_expr(1);
    let input = "Ext_regex_automata__InputView { span: Ext_regex_automata__Span { start: 0, end: 0 }, anchored: Ext_regex_automata__Anchored.No, earliest: false }";
    let searcher = format!("Ext_regex_automata__util__iter__SearcherView {{ input: {input}, last_match_end: .None }}");
    let finder = format!("Ext_regex_automata__meta__FindMatchesView {{ re: {meta}, it: {searcher} }}");
    let splits = format!("Ext_regex_automata__meta__SplitView {{ finder: {finder}, last: 0 }}");
    format!("Ext_regex_automata__meta__SplitNView {{ splits: {splits}, limit: {limit}u64 }}")
}

fn regexset_patterns() {
    macro_rules! emit_patterns {
        ($set:expr, $expected:expr, $kind:literal, $view:literal, $case:expr) => {{
            let set = $set;
            let expected: &[&str] = $expected;
            let actual: Vec<&str> = set.patterns().iter().map(String::as_str).collect();
            assert_eq!(actual, expected);
            assert_eq!(set.len(), expected.len());
            assert_eq!(set.is_empty(), expected.is_empty());
            let rendered = actual
                .iter()
                .map(|pattern| format!("{pattern:?}"))
                .collect::<Vec<_>>()
                .join(", ");
            let prefix = concat!("regexset__", $kind, "__RegexSet_patterns");
            println!("test \"regexset patterns {} {}\" {{", $kind, $case);
            let meta = regex_test_meta_expr(actual.len());
            println!("    let set = {} {{ meta: {}, patterns: [{}] }}", $view, meta, rendered);
            let len_prefix = concat!("regexset__", $kind, "__RegexSet_len");
            let empty_prefix = concat!("regexset__", $kind, "__RegexSet_is_empty");
            println!(
                "    assert {len_prefix}(set) == {}u64",
                actual.len()
            );
            println!(
                "    assert {empty_prefix}({{ let effect = set.clone(); effect }}) == {}",
                actual.is_empty()
            );
            println!(
                "    assert {prefix}(set).len() == {}u64",
                actual.len()
            );
            for (index, pattern) in actual.iter().enumerate() {
                println!("    assert {prefix}(set)[{index}] == {pattern:?}");
            }
            let debug_prefix = concat!("regexset__", $kind, "__RegexSet_fmt_debug");
            println!(
                "    assert {debug_prefix}(set) == {:?}",
                format!("{:?}", set)
            );
            println!("}}");
        }};
    }
    let patterns = ["a+", "^b", "α$"];
    emit_patterns!(
        regex::RegexSet::new(patterns).unwrap(),
        &patterns,
        "string",
        "RegexSet_2View",
        0
    );
    emit_patterns!(
        regex::bytes::RegexSet::new(patterns).unwrap(),
        &patterns,
        "bytes",
        "RegexSetView",
        1
    );
    let empty: [&str; 0] = [];
    emit_patterns!(
        regex::RegexSet::empty(),
        &empty,
        "string",
        "RegexSet_2View",
        2
    );
    emit_patterns!(
        regex::bytes::RegexSet::empty(),
        &empty,
        "bytes",
        "RegexSetView",
        3
    );
}


fn regex_static_captures_len() {
    fn render(value: Option<usize>) -> String {
        value.map_or("Option<u64>.None".to_owned(), |len| {
            format!("Option<u64>.Some({len}u64)")
        })
    }
    for (case, (pattern, explicit, internal)) in [
        ("a", 0usize, Some(0usize)),
        ("(a)", 1, Some(1)),
        ("(a)(b)?", 2, None),
    ]
    .into_iter()
    .enumerate()
    {
        let string_re = regex::Regex::new(pattern).unwrap();
        let bytes_re = regex::bytes::Regex::new(pattern).unwrap();
        let expected = string_re.static_captures_len();
        assert_eq!(bytes_re.static_captures_len(), expected);
        let internal_total = internal.map(|len| len + 1);
        assert_eq!(expected, internal_total);
        let meta = regex_test_meta_expr_detail(1, explicit, internal);
        let expected_text = render(expected);
        println!("test \"regex static captures string {case}\" {{");
        println!(
            "    let re = Regex_2View {{ meta: {}, pattern: {:?} }}",
            meta, pattern
        );
        println!("    assert regex__string__Regex_static_captures_len(re) == {expected_text}");
        println!(
            "    assert regex__string__Regex_static_captures_len({{ let effect = re.clone(); effect }}) == {expected_text}"
        );
        println!("}}");
        println!("test \"regex static captures bytes {case}\" {{");
        println!(
            "    let re = RegexView {{ meta: {}, pattern: {:?} }}",
            meta, pattern
        );
        println!("    assert regex__bytes__Regex_static_captures_len(re) == {expected_text}");
        println!(
            "    assert regex__bytes__Regex_static_captures_len({{ let effect = re.clone(); effect }}) == {expected_text}"
        );
        println!("}}");
    }
}

fn regex_splitn_size_hint() {
    macro_rules! emit {
        ($re:expr, $haystack:expr, $kind:literal, $view:literal, $case:expr) => {{
            let re = $re;
            for (index, limit) in [0usize, 1, 3].iter().enumerate() {
                let oracle = re.splitn($haystack, *limit);
                assert_eq!(oracle.size_hint(), (0, Some(*limit)));
                let inner = regex_test_splitn_expr(*limit);
                let prefix = concat!("regex__", $kind, "__SplitN__r___h__size_hint");
                println!("test \"regex splitn size hint {} {} {}\" {{", $kind, $case, index);
                println!("    let it = {} {{ it: {} }}", $view, inner);
                println!(
                    "    assert {prefix}(it) == (0u64, Option<u64>.Some({}u64))",
                    limit
                );
                println!(
                    "    assert {prefix}({{ let effect = it.clone(); effect }}) == (0u64, Option<u64>.Some({}u64))",
                    limit
                );
                println!("}}");
            }
        }};
    }
    emit!(
        regex::Regex::new("a+").unwrap(),
        "aa",
        "string",
        "SplitN_2View",
        0
    );
    emit!(
        regex::bytes::Regex::new("a+").unwrap(),
        b"aa",
        "bytes",
        "SplitNView",
        1
    );
}

fn regex_capture_accessors() {
    fn nonmax(value: usize) -> String {
        format!(
            "Option<Ext_regex_automata__util__primitives__NonMaxUsize>.Some(Ext_regex_automata__util__primitives__NonMaxUsize {{ field0: {}u64 }})",
            value + 1
        )
    }
    fn render_slots(len: usize, spans: &[Option<(usize, usize)>]) -> String {
        let mut items = Vec::new();
        for index in 0..len {
            match spans[index] {
                Some((start, end)) => {
                    items.push(nonmax(start));
                    items.push(nonmax(end));
                }
                None => {
                    items.push("Option<Ext_regex_automata__util__primitives__NonMaxUsize>.None".to_string());
                    items.push("Option<Ext_regex_automata__util__primitives__NonMaxUsize>.None".to_string());
                }
            }
        }
        format!("([{}]).to_vec()", items.join(", "))
    }
    fn group_info(len: usize) -> String {
        format!(
            "Ext_regex_automata__util__captures__GroupInfo {{ field0: Ext_regex_automata__util__captures__GroupInfoInner {{ slot_ranges: ([(Ext_regex_automata__util__primitives__SmallIndex {{ field0: 2u32 }}, Ext_regex_automata__util__primitives__SmallIndex {{ field0: {}u32 }})]).to_vec(), name_to_index: ([baRegexCaptureNameMap()]).to_vec(), index_to_name: ([([Option<str>.None, Option<str>.Some(\"year\"), Option<str>.Some(\"month\"), Option<str>.None]).to_vec()]).to_vec(), memory_extra: 0u64 }} }}",
            len * 2
        )
    }
    fn capture_state(len: usize, spans: &[Option<(usize, usize)>]) -> String {
        format!(
            "Ext_regex_automata__util__captures__Captures {{ group_info: {}, pid: Option<Ext_regex_automata__PatternID>.Some(Ext_regex_automata__PatternID {{ field0: Ext_regex_automata__util__primitives__SmallIndex {{ field0: 0u32 }} }}), slots: {} }}",
            group_info(len),
            render_slots(len, spans)
        )
    }
    fn render_match_assert(call: &str, expected: Option<(usize, usize)>, start_fn: &str, end_fn: &str) -> String {
        match expected {
            Some((start, end)) => format!(
                "assert match {call} {{ .Some(m) => {start_fn}(m) == {start}u64 && {end_fn}(m) == {end}u64, .None => false }}"
            ),
            None => format!("assert match {call} {{ .Some(_) => false, .None => true }}"),
        }
    }
    fn render_pair(expected: Option<(usize, usize)>) -> String {
        expected.map_or("Option<(u64, u64)>.None".to_string(), |(start, end)| {
            format!("Option<(u64, u64)>.Some(({start}u64, {end}u64))")
        })
    }
    println!("pub fn baRegexCaptureNameMap() -> Map<str, Ext_regex_automata__util__primitives__SmallIndex> {{");
    println!("    let m: Map<str, Ext_regex_automata__util__primitives__SmallIndex> = Map.new()");
    println!("    m.insert(\"year\", Ext_regex_automata__util__primitives__SmallIndex {{ field0: 1u32 }})");
    println!("    m.insert(\"month\", Ext_regex_automata__util__primitives__SmallIndex {{ field0: 2u32 }})");
    println!("    m");
    println!("}}");
    macro_rules! emit_accessors {
        ($caps:expr, $haystack:expr, $kind:literal, $captures:literal, $locations:literal, $case:expr, $bytes:literal, $validate_index:expr) => {{
            let caps = $caps;
            let len = caps.len();
            assert_eq!(len, 4);
            let spans = (0..len)
                .map(|index| caps.get(index).map(|m| (m.start(), m.end())))
                .collect::<Vec<_>>();
            assert_eq!(caps.get(0).map(|m| (m.start(), m.end())), spans[0]);
            assert_eq!(caps.get(len), None);
            assert_eq!(caps.get(usize::MAX), None);
            assert_eq!(caps.name("year").map(|m| (m.start(), m.end())), spans[1]);
            assert_eq!(caps.name("month").map(|m| (m.start(), m.end())), spans[2]);
            assert_eq!(caps.name("missing"), None);
            let validate_index: fn(&_, &str) = $validate_index;
            validate_index(&caps, &$haystack[spans[1].unwrap().0..spans[1].unwrap().1]);
            let state = capture_state(len, &spans);
            let prefix = concat!("regex__", $kind, "__Captures__h__");
            println!("test \"regex capture accessors {} {}\" {{", $kind, $case);
            if $bytes {
                println!("    let input = {{ let x: [u8] = {:?}; x }}", $haystack);
                println!("    let raw = {state}");
                println!("    let state = {} {{ haystack: input, caps: raw.clone(), static_captures_len: Option<u64>.None }}", $captures);
            } else {
                println!("    let raw = {state}");
                println!("    let state = {} {{ haystack: {:?}, caps: raw.clone(), static_captures_len: Option<u64>.None }}", $captures, $haystack);
            }
            println!("    assert {}len(state) == {}u64", prefix, len);
            for (index, expected) in spans.iter().copied().enumerate() {
                println!(
                    "    {}",
                    render_match_assert(
                        &format!("{}get(state, {}u64)", prefix, index),
                        expected,
                        &format!("{}Match__h__start", concat!("regex__", $kind, "__")),
                        &format!("{}Match__h__end", concat!("regex__", $kind, "__")),
                    )
                );
            }
            println!(
                "    {}",
                render_match_assert(
                    &format!("{}get(state, {}u64)", prefix, len),
                    None,
                    &format!("{}Match__h__start", concat!("regex__", $kind, "__")),
                    &format!("{}Match__h__end", concat!("regex__", $kind, "__")),
                )
            );
            println!("    let whole = {}get_match(state)", prefix);
            println!(
                "    assert {}Match__h__start(whole) == {}u64 && {}Match__h__end(whole) == {}u64",
                concat!("regex__", $kind, "__"),
                spans[0].expect("whole match").0,
                concat!("regex__", $kind, "__"),
                spans[0].expect("whole match").1,
            );
            for (name, index) in [("year", 1usize), ("month", 2usize)] {
                println!(
                    "    {}",
                    render_match_assert(
                        &format!("{}name(state, {name:?})", prefix),
                        spans[index],
                        &format!("{}Match__h__start", concat!("regex__", $kind, "__")),
                        &format!("{}Match__h__end", concat!("regex__", $kind, "__")),
                    )
                );
            }
            println!(
                "    assert match {}name(state, \"missing\") {{ .Some(_) => false, .None => true }}",
                prefix
            );
            let year = spans[1].expect("year capture");
            let year_text = &$haystack[year.0..year.1];
            if $bytes {
                println!("    let indexed_year = {{ let x: [u8] = {year_text:?}; x }}");
            } else {
                println!("    let indexed_year = {year_text:?}");
            }
            println!(
                "    assert {}index_2(state, \"year\") == indexed_year",
                prefix
            );
            println!("    let locs = {} {{ field0: raw }}", $locations);
            println!("    assert regex__{}__CaptureLocations_len(locs) == {}u64", $kind, len);
            for (index, expected) in spans.iter().copied().enumerate() {
                println!(
                    "    assert regex__{}__CaptureLocations_get(locs, {}u64) == {}",
                    $kind,
                    index,
                    render_pair(expected)
                );
                println!(
                    "    assert regex__{}__CaptureLocations_pos(locs, {}u64) == {}",
                    $kind,
                    index,
                    render_pair(expected)
                );
            }
            println!(
                "    assert regex__{}__CaptureLocations_get(locs, {}u64) == Option<(u64, u64)>.None",
                $kind,
                len
            );
            if !$bytes {
                println!(
                    "    assert regex__{}__Captures__h__fmt_debug(state) == {:?}",
                    $kind,
                    format!("{:?}", caps)
                );
            }
            println!("}}");
        }};
    }

    let pattern = r"(?<year>[0-9]+)-(?<month>[0-9]+)(x)?";
    let text = "2024-03x";
    let string_re = regex::Regex::new(pattern).unwrap();
    emit_accessors!(
        string_re.captures(text).unwrap(),
        text,
        "string",
        "Captures_2",
        "CaptureLocations_2",
        0,
        false,
        |caps: &regex::Captures<'_>, expected: &str| assert_eq!(&caps["year"], expected)
    );
    let bytes_re = regex::bytes::Regex::new(pattern).unwrap();
    emit_accessors!(
        bytes_re.captures(text.as_bytes()).unwrap(),
        text,
        "bytes",
        "Captures",
        "CaptureLocations",
        1,
        true,
        |caps: &regex::bytes::Captures<'_>, expected: &str| assert_eq!(&caps["year"], expected.as_bytes())
    );

    let absent = "2024-03";
    let string_absent = string_re.captures(absent).unwrap();
    assert_eq!(string_absent.get(3), None);
    emit_accessors!(
        string_absent,
        absent,
        "string",
        "Captures_2",
        "CaptureLocations_2",
        2,
        false,
        |caps: &regex::Captures<'_>, expected: &str| assert_eq!(&caps["year"], expected)
    );
    let bytes_absent = bytes_re.captures(absent.as_bytes()).unwrap();
    assert_eq!(bytes_absent.get(3), None);
    emit_accessors!(
        bytes_absent,
        absent,
        "bytes",
        "Captures",
        "CaptureLocations",
        3,
        true,
        |caps: &regex::bytes::Captures<'_>, expected: &str| assert_eq!(&caps["year"], expected.as_bytes())
    );
}



fn regex_subcapture_iterator_state() {
    fn nonmax(value: usize) -> String {
        format!(
            "Option<Ext_regex_automata__util__primitives__NonMaxUsize>.Some(Ext_regex_automata__util__primitives__NonMaxUsize {{ field0: {}u64 }})",
            value + 1
        )
    }
    fn render_slots(len: usize, spans: &[Option<(usize, usize)>]) -> String {
        let mut items = Vec::new();
        for index in 0..len {
            match spans[index] {
                Some((start, end)) => {
                    items.push(nonmax(start));
                    items.push(nonmax(end));
                }
                None => {
                    items.push("Option<Ext_regex_automata__util__primitives__NonMaxUsize>.None".to_string());
                    items.push("Option<Ext_regex_automata__util__primitives__NonMaxUsize>.None".to_string());
                }
            }
        }
        format!("([{}]).to_vec()", items.join(", "))
    }
    fn names(len: usize) -> String {
        let mut values = vec!["Option<str>.None".to_string()];
        values.push("Option<str>.Some(\"year\")".to_string());
        values.push("Option<str>.Some(\"month\")".to_string());
        while values.len() < len {
            values.push("Option<str>.None".to_string());
        }
        format!("([{}]).to_vec()", values.join(", "))
    }
    fn group_info(len: usize) -> String {
        format!(
            "Ext_regex_automata__util__captures__GroupInfo {{ field0: Ext_regex_automata__util__captures__GroupInfoInner {{ slot_ranges: ([(Ext_regex_automata__util__primitives__SmallIndex {{ field0: 2u32 }}, Ext_regex_automata__util__primitives__SmallIndex {{ field0: {}u32 }})]).to_vec(), name_to_index: [], index_to_name: ([{}]).to_vec(), memory_extra: 0u64 }} }}",
            len * 2,
            names(len)
        )
    }
    fn capture_state(len: usize, spans: &[Option<(usize, usize)>]) -> String {
        format!(
            "Ext_regex_automata__util__captures__Captures {{ group_info: {}, pid: Option<Ext_regex_automata__PatternID>.Some(Ext_regex_automata__PatternID {{ field0: Ext_regex_automata__util__primitives__SmallIndex {{ field0: 0u32 }} }}), slots: {} }}",
            group_info(len),
            render_slots(len, spans)
        )
    }
    fn iterator_state(len: usize) -> String {
        format!(
            "Ext_regex_automata__util__captures__CapturesPatternIter {{ caps: raw.clone(), names: Ext_core__iter__Enumerate<Ext_regex_automata__util__captures__GroupInfoPatternNames> {{ iter: Ext_regex_automata__util__captures__GroupInfoPatternNames {{ it: ({}, (0u64, {len}u64)) }}, count: 0u64 }} }}",
            names(len)
        )
    }
    macro_rules! emit_iter {
        ($caps:expr, $haystack:expr, $kind:literal, $captures:literal, $subcaptures:literal, $case:expr, $bytes:literal) => {{
            let caps = $caps;
            let len = caps.len();
            let spans = (0..len)
                .map(|index| caps.get(index).map(|m| (m.start(), m.end())))
                .collect::<Vec<_>>();
            let mut oracle = caps.iter();
            assert_eq!(oracle.size_hint(), (len, Some(len)));
            assert_eq!(oracle.count(), len);
            let mut oracle_next = caps.iter();
            let mut observed = Vec::new();
            while let Some(group) = oracle_next.next() {
                observed.push(group.map(|m| (m.start(), m.end())));
            }
            assert_eq!(observed.len(), len);
            assert_eq!(oracle_next.next(), None);
            let raw = capture_state(len, &spans);
            let iter = iterator_state(len);
            let sub_prefix = concat!("regex__", $kind, "__SubCaptureMatches__c___h__");
            let cap_prefix = concat!("regex__", $kind, "__Captures__h__iter");
            println!("test \"regex subcapture iterator state {} {}\" {{", $kind, $case);
            if $bytes {
                println!("    let input = {{ let x: [u8] = {:?}; x }}", $haystack);
                println!("    let raw = {raw}");
                println!("    let state = {} {{ haystack: input, caps: raw.clone(), static_captures_len: Option<u64>.None }}", $captures);
                println!("    let manual = {} {{ haystack: input, it: {iter} }}", $subcaptures);
            } else {
                println!("    let raw = {raw}");
                println!("    let state = {} {{ haystack: {:?}, caps: raw.clone(), static_captures_len: Option<u64>.None }}", $captures, $haystack);
                println!("    let manual = {} {{ haystack: {:?}, it: {iter} }}", $subcaptures, $haystack);
            }
            println!(
                "    assert {}size_hint(manual) == ({}u64, Option<u64>.Some({}u64))",
                sub_prefix, len, len
            );
            println!("    assert {}count(move manual) == {}u64", sub_prefix, len);
            println!("    let made = {}(state)", cap_prefix);
            println!(
                "    assert {}size_hint(made) == ({}u64, Option<u64>.Some({}u64))",
                sub_prefix, len, len
            );
            println!("    assert {}count(move made) == {}u64", sub_prefix, len);
            println!("    let advancing = {} {{ haystack: {}, it: {} }}", $subcaptures, if $bytes { "input".to_owned() } else { format!("{:?}", $haystack) }, iter);
            let match_type = if $bytes { "Match" } else { "Match_2" };
            let method_prefix = concat!("regex__", $kind, "__Match__h__");
            for item in observed.iter() {
                let inner = match item {
                    Some((start, end)) => format!(
                        "match inner {{ .Some(m) => {method_prefix}start(m) == {start}u64 && {method_prefix}end(m) == {end}u64, .None => false }}"
                    ),
                    None => "match inner { .Some(_) => false, .None => true }".to_owned(),
                };
                println!(
                    "    assert match {}next(mut advancing) {{ .Some(inner) => {inner}, .None => false }}",
                    sub_prefix
                );
            }
            println!(
                "    assert match {}next(mut advancing) {{ .Some(_) => false, .None => true }}",
                sub_prefix
            );
            println!("}}");
        }};
    }

    let pattern = r"(?<year>[0-9]+)-(?<month>[0-9]+)(x)?";
    let text = "2024-03x";
    let string_re = regex::Regex::new(pattern).unwrap();
    emit_iter!(
        string_re.captures(text).unwrap(),
        text,
        "string",
        "Captures_2",
        "SubCaptureMatches_2",
        0,
        false
    );
    let bytes_re = regex::bytes::Regex::new(pattern).unwrap();
    emit_iter!(
        bytes_re.captures(text.as_bytes()).unwrap(),
        text,
        "bytes",
        "Captures",
        "SubCaptureMatches",
        1,
        true
    );
}

fn regex_replacer_ref_forwarding() {
    struct AppendProbe {
        hits: usize,
    }
    impl regex::Replacer for AppendProbe {
        fn replace_append(&mut self, _: &regex::Captures<'_>, dst: &mut String) {
            self.hits += 1;
            dst.push_str("xy");
        }
    }
    impl regex::bytes::Replacer for AppendProbe {
        fn replace_append(&mut self, _: &regex::bytes::Captures<'_>, dst: &mut Vec<u8>) {
            self.hits += 1;
            dst.extend_from_slice(b"xy");
        }
    }

    let string_re = regex::Regex::new("a").unwrap();
    let string_caps = string_re.captures("a").unwrap();
    let mut string_probe = AppendProbe { hits: 0 };
    {
        let mut forwarded = regex::Replacer::by_ref(&mut string_probe);
        let mut dst = String::from("a");
        regex::Replacer::replace_append(&mut forwarded, &string_caps, &mut dst);
        assert_eq!(dst, "axy");
    }
    assert_eq!(string_probe.hits, 1);

    let bytes_re = regex::bytes::Regex::new("a").unwrap();
    let bytes_caps = bytes_re.captures(b"a").unwrap();
    let mut bytes_probe = AppendProbe { hits: 0 };
    {
        let mut forwarded = regex::bytes::Replacer::by_ref(&mut bytes_probe);
        let mut dst = b"a".to_vec();
        regex::bytes::Replacer::replace_append(&mut forwarded, &bytes_caps, &mut dst);
        assert_eq!(dst, b"axy");
    }
    assert_eq!(bytes_probe.hits, 1);

    println!("pub struct ReplacerProbe {{ hits: u64 }}");
    println!("impl BaTrait_regex_string_Replacer for ReplacerProbe {{");
    println!("    fn no_expansion(mut this: ReplacerProbe) -> Option<BaCowStr> {{ Option<BaCowStr>.None }}");
    println!("    fn replace_append(mut this: ReplacerProbe, unused1: Captures_2, mut dst: str) -> () {{");
    println!("        this.hits += 1u64");
    println!("        std.text.push(mut dst, \"xy\")");
    println!("    }}");
    println!("}}");
    println!("impl BaTrait_regex_bytes_Replacer for ReplacerProbe {{");
    println!("    fn no_expansion(mut this: ReplacerProbe) -> Option<BaCowBytes> {{ Option<BaCowBytes>.None }}");
    println!("    fn replace_append(mut this: ReplacerProbe, unused1: Captures, mut dst: Vec<u8>) -> () {{");
    println!("        this.hits += 1u64");
    println!("        dst.push(120u8)");
    println!("        dst.push(121u8)");
    println!("    }}");
    println!("}}");
    println!("priv fn baReplacerCaps() -> Ext_regex_automata__util__captures__Captures {{");
    println!("    let inner = Ext_regex_automata__util__captures__GroupInfoInner {{ slot_ranges: [], name_to_index: [], index_to_name: [], memory_extra: 0u64 }}");
    println!("    let info = Ext_regex_automata__util__captures__GroupInfo {{ field0: inner }}");
    println!("    Ext_regex_automata__util__captures__Captures {{ group_info: info, pid: Option<Ext_regex_automata__PatternID>.Some(Ext_regex_automata__PatternID {{ field0: Ext_regex_automata__util__primitives__SmallIndex {{ field0: 0u32 }} }}), slots: [] }}");
    println!("}}");
    println!("test \"generic replacer ref forwards string replace append\" {{");
    println!("    let caps = Captures_2 {{ haystack: \"a\", caps: baReplacerCaps(), static_captures_len: Option<u64>.Some(1u64) }}");
    println!("    let rep = {{ let probe = ReplacerProbe {{ hits: 0u64 }}; probe.hits += 1u64; probe }}");
    println!("    let dst = \"a\"");
    println!("    regex__string__ReplacerRef__a__R__replace_append<ReplacerProbe>(mut rep, caps, mut dst)");
    println!("    assert dst == \"axy\"");
    println!("    assert rep.hits == 2u64");
    println!("}}");
    println!("test \"generic replacer ref forwards bytes replace append\" {{");
    println!("    let input = {{ let x: [u8] = \"a\"; x }}");
    println!("    let caps = Captures {{ haystack: input, caps: baReplacerCaps(), static_captures_len: Option<u64>.Some(1u64) }}");
    println!("    let rep = ReplacerProbe {{ hits: 0u64 }}");
    println!("    let dst: Vec<u8> = [97u8][..].to_vec()");
    println!("    regex__bytes__ReplacerRef__a__R__replace_append<ReplacerProbe>(mut rep, caps, mut dst)");
    println!("    assert dst.len() == 3u64 && dst[0] == 97u8 && dst[1] == 120u8 && dst[2] == 121u8");
    println!("    assert rep.hits == 1u64");
    println!("}}");

    let mut bytes = vec![97u8];
    let mut text = String::from("a");
    let mut byte_calls = 0u8;
    let mut text_calls = 0u8;
    let mut replace_bytes = |_: &regex::bytes::Captures<'_>| {
        byte_calls += 1;
        vec![0, byte_calls, 255]
    };
    let mut replace_text = |_: &regex::Captures<'_>| {
        text_calls += 1;
        if text_calls == 2 { "" } else { "é" }
    };
    println!("test \"mutable replacers append temporary bytes and text exactly once\" {{");
    println!("    let input = {{ let x: [u8] = \"a\"; x }}");
    println!("    let b = Captures {{ haystack: input, caps: baReplacerCaps(), static_captures_len: .Some(1u64) }}");
    println!("    let s = Captures_2 {{ haystack: \"a\", caps: baReplacerCaps(), static_captures_len: .Some(1u64) }}");
    println!("    let bytes: Vec<u8> = [97u8]");
    println!("    let text = \"a\"");
    println!("    let nb: u8 = 0");
    println!("    let ns: u8 = 0");
    let rb_callback = r#"{ (c: Captures) -> ReplacementProbe => { nb += 1; ReplacementProbe { bytes: [0u8, nb, 255u8], text: "" } } }"#;
    let rs_callback = r#"{ (c: Captures_2) -> ReplacementProbe => { ns += 1; ReplacementProbe { bytes: [], text: if ns == 2 { "" } else { "é" } } } }"#;
    for step in 1..=3 {
        regex::bytes::Replacer::replace_append(&mut replace_bytes, &bytes_caps, &mut bytes);
        regex::Replacer::replace_append(&mut replace_text, &string_caps, &mut text);
        println!("    F_replace_append<ReplacementProbe>({rb_callback}, b, mut bytes)");
        println!("    F_replace_append_2<ReplacementProbe>({rs_callback}, s, mut text)");
        println!("    let expected{step}: Vec<u8> = {bytes:?}");
        println!("    assert bytes == expected{step} && text == {text:?}");
    }
    println!("    assert nb == {byte_calls} && ns == {text_calls}");
    println!("}}");
}

fn regex_matches() {
    let string_re = regex::Regex::new("α+").unwrap();
    let bytes_re = regex::bytes::Regex::new("α+").unwrap();
    let mut case = 0;
    for text in ["α", "xxααβ", "Greek: αβγδ", "水α水αα"] {
        let m = string_re.find(text).unwrap();
        println!("test \"regex string match {case}\" {{");
        println!("    let text = {text:?}");
        println!(
            "    let m = regex__string__Match__h__new(text, {}, {})",
            m.start(),
            m.end()
        );
        println!(
            "    assert regex__string__Match__h__range(m) == ({}, {}) && core__ops__Range_usize__from_2(m) == ({}, {})",
            m.range().start,
            m.range().end,
            m.start(),
            m.end()
        );
        println!(
            "    assert regex__string__Match__h__start(m) == {}",
            m.start()
        );
        println!("    assert regex__string__Match__h__end(m) == {}", m.end());
        println!("    assert regex__string__Match__h__len(m) == {}", m.len());
        println!(
            "    assert regex__string__Match__h__is_empty(m) == {}",
            m.is_empty()
        );
        println!(
            "    assert regex__string__Match__h__as_str(m) == {:?}",
            m.as_str()
        );
        println!("    assert __h_str_from(m) == {:?}", m.as_str());
        println!("}}");
        let b = bytes_re.find(text.as_bytes()).unwrap();
        println!("test \"regex bytes match {case}\" {{");
        println!("    let text = {text:?}");
        println!("    let bytes = std.bytes.of_str(text)");
        println!(
            "    let m = regex__bytes__Match__h__new(bytes, {}, {})",
            b.start(),
            b.end()
        );
        println!(
            "    assert regex__bytes__Match__h__range(m) == ({}, {}) && core__ops__Range_usize__from(m) == ({}, {})",
            b.range().start,
            b.range().end,
            b.start(),
            b.end()
        );
        println!(
            "    assert regex__bytes__Match__h__start(m) == {}",
            b.start()
        );
        println!("    assert regex__bytes__Match__h__end(m) == {}", b.end());
        println!("    assert regex__bytes__Match__h__len(m) == {}", b.len());
        println!(
            "    assert regex__bytes__Match__h__is_empty(m) == {}",
            b.is_empty()
        );
        println!(
            "    assert std.bytes.cmp(regex__bytes__Match__h__as_bytes(m), std.bytes.of_str({:?})) == .Equal",
            str::from_utf8(b.as_bytes()).unwrap()
        );
        println!(
            "    assert std.bytes.cmp(__h__u8__from(m), std.bytes.of_str({:?})) == .Equal",
            str::from_utf8(b.as_bytes()).unwrap()
        );
        println!("}}");
        case += 1;
    }
}

fn rust_borrow_snapshots() {
    println!("test \"longest common substring byte lengths\" {{");
    for (s1, s2) in [
        ("", ""),
        ("abcdef", "bcd"),
        ("abcdxyz", "xyzabcd"),
        ("αβγδ", "xxβγ"),
        ("aaaaaaaaaaaaa", "aaa"),
    ] {
        println!(
            "    assert longest_common_substring({s1:?}, {s2:?}) == {}",
            the_algorithms_rust::dynamic_programming::longest_common_substring(s1, s2)
        );
    }
    println!("}}");
    for (case, input) in [
        vec![],
        vec![1],
        vec![5, 4, 3, 2, 1],
        vec![1, 2, 2, 3, 4, 2],
        vec![3, 2, 1, 1, 2, 3, 4],
    ]
    .into_iter()
    .enumerate()
    {
        let expected =
            the_algorithms_rust::dynamic_programming::longest_continuous_increasing_subsequence(
                &input,
            );
        println!("test \"longest continuous increasing slice {case}\" {{");
        println!("    let input: Vec<i32> = {input:?}");
        println!("    let out = longest_continuous_increasing_subsequence(input)");
        println!("    assert out.len() == {}", expected.len());
        for (i, value) in expected.iter().enumerate() {
            println!("    assert out[{i}] == {value}");
        }
        println!("}}");
    }
}

fn text_byte_views() {
    println!("test \"xor through immutable text bytes\" {{");
    for (i, (text, key)) in [
        ("", 0u8),
        ("test string", 32),
        ("The quick brown fox", 64),
        ("日本語", 42),
    ]
    .into_iter()
    .enumerate()
    {
        let expected = the_algorithms_rust::ciphers::xor(text, key);
        println!("    let out{i} = xor({text:?}, {key})");
        println!("    assert out{i}.len() == {}", expected.len());
        for (j, byte) in expected.iter().enumerate() {
            println!("    assert out{i}[{j}] == {byte}");
        }
    }
    println!("}}");
    println!("test \"Rabin Karp byte hash snapshots\" {{");
    for (i, text) in ["abcabd", "αβγδ", "水α水αα"].into_iter().enumerate() {
        println!(
            "    assert compute_hash({text:?}) == {}",
            compute_hash(text)
        );
        for (old, new, width) in [(0usize, 2, 2), (1, 4, 3)] {
            if new < text.len() {
                let mut radix_pow = 1;
                for _ in 0..width - 1 {
                    radix_pow = (radix_pow * RADIX) % MOD;
                }
                let seed = (old * 17 + new + width) % MOD;
                println!(
                    "    assert update_hash({text:?}, {old}, {new}, {seed}, {radix_pow}) == {}",
                    update_hash(text, old, new, seed, radix_pow)
                );
            }
        }
    }
    println!("}}");
}

#[allow(deprecated)]
fn byte_search() {
    use std::error::Error;
    println!("test \"regex error descriptions\" {{");
    for text in ["", "unclosed group", "gruppo α"] {
        let err = regex::Error::Syntax(text.into());
        println!(
            "    assert error__Error_description(Error.Syntax {{ field0: {text:?} }}) == {:?}",
            err.description()
        );
        println!(
            "    assert error__Error_fmt_debug(Error.Syntax {{ field0: {text:?} }}) == {:?}",
            format!("{:?}", err)
        );
    }
    for limit in [0, 1024, usize::MAX] {
        let err = regex::Error::CompiledTooBig(limit);
        println!(
            "    assert error__Error_description(Error.CompiledTooBig {{ field0: {limit} }}) == {:?}",
            err.description()
        );
        println!(
            "    assert error__Error_fmt_debug(Error.CompiledTooBig {{ field0: {limit} }}) == {:?}",
            format!("{:?}", err)
        );
    }
    println!("}}");
    let inputs = [
        vec![],
        vec![0, 255, 0, 128, 255],
        "aé水a".as_bytes().to_vec(),
        (0..=255u8).rev().collect(),
    ];
    for (case, bytes) in inputs.iter().enumerate() {
        // An index equal to the input length represents absence in the oracle.
        let expected: Vec<_> = (0..=255u8)
            .map(|needle| find_byte::find_byte(needle, bytes).unwrap_or(bytes.len()))
            .collect();
        println!("test \"First byte offset {case}\" {{");
        println!("    let bytes: Vec<u8> = {bytes:?}");
        println!("    let expected: Vec<u64> = {expected:?}");
        println!("    for i in 0u64..expected.len() {{");
        println!("        let result = find_byte(i.to_u8(), bytes)");
        println!("        if expected[i] == bytes.len() {{");
        println!("            assert result.is_none()");
        println!("        }} else {{");
        println!("            assert result.unwrap_or(bytes.len()) == expected[i]");
        println!("        }}");
        println!("    }}\n}}");
    }
}

fn lookup_tables() {
    let ramp = std::array::from_fn(|i| i as u32);
    let step = std::array::from_fn(|i| if i < 120 { 0 } else { u32::MAX });
    for (case, (a, b)) in [
        ([0; 256], ramp),
        (ramp, [0; 256]),
        (ramp, ramp),
        (ramp, step),
        (step, ramp),
    ]
    .into_iter()
    .enumerate()
    {
        println!("test \"histogram lookup {case}\" {{");
        println!("    let source: [u32; 256] = {a:?}");
        println!("    let target: [u32; 256] = {b:?}");
        println!("    let expected: [u64; 256] = {:?}", histogram_lut(&a, &b));
        println!("    let actual = histogram_lut(source, target)");
        println!("    for i in 0u64..256 {{ assert actual[i] == expected[i] }}\n}}");
    }
}

fn array_results() {
    fn check_state(label: &str, state: &State) {
        println!("    let cells_{label}: [[[bool; 64]; 5]; 5] = {state:?}");
        println!("    for x in 0u64..5 {{ for y in 0u64..5 {{ for z in 0u64..64 {{");
        println!("        assert state[x][y][z] == cells_{label}[x][y][z]");
        println!("    }} }} }}");
        println!(
            "    let expected_{label}: [bool; 1600] = {:?}",
            state_dump(state)
        );
        println!("    let actual_{label} = state_dump(state)");
        println!("    for i in 0u64..1600 {{ assert actual_{label}[i] == expected_{label}[i] }}");
    }
    println!("test \"empty block\" {{");
    println!("    let expected: [u64; 16] = {:?}", blank_block());
    println!("    let actual = blank_block()");
    println!("    for i in 0u64..16 {{ assert actual[i] == expected[i] }}\n}}");
    let mut state = state_new();
    println!("test \"nested boolean arrays\" {{");
    println!("    let state = state_new()");
    check_state("initial", &state);
    for (x, y, z) in [(1, 0, 7), (4, 3, 63), (0, 4, 12), (2, 0, 7)] {
        state[x][y][z] = true;
        println!("    state[{x}][{y}][{z}] = true");
    }
    for (name, op) in [("pi", pi as fn(&mut State)), ("chi", chi), ("theta", theta)] {
        op(&mut state);
        println!("    {name}(mut state)");
        check_state(name, &state);
    }
    iota(&mut state, 7);
    println!("    iota(mut state, 7u8)");
    check_state("iota", &state);
    rnd(&mut state, 23);
    println!("    rnd(mut state, 23u8)");
    check_state("rnd", &state);
    let expected = keccak_f(&state_dump(&state));
    println!("    let permuted = keccak_f(actual_rnd[..])");
    println!("    let expected: [bool; 1600] = {expected:?}");
    println!("    for i in 0u64..1600 {{ assert permuted[i] == expected[i] }}");
    println!("}}");
}

fn mutable_slice_snapshots() {
    for (case, (x, m)) in [(3isize, 10isize), (8, 70), (64, 137)].into_iter().enumerate() {
        let expected = pad101(x, m);
        println!("test \"pad101 mutable ends {case}\" {{");
        println!("    let expected: Vec<bool> = {expected:?}");
        println!("    let actual = pad101({x}, {m})");
        println!("    assert actual.len() == {}", expected.len());
        println!(
            "    for i in 0u64..{} {{ assert actual[i] == expected[i] }}\n}}",
            expected.len()
        );
    }

    let cases: [Vec<(u64, u32)>; 4] = [
        vec![(3, 2)],
        vec![(1, 63), (7, 3)],
        vec![(u64::MAX, 64)],
        vec![(5, 20), (9, 57), (11, 40)],
    ];
    for (case, values) in cases.into_iter().enumerate() {
        let mut encoding = HuffmanEncoding::new();
        println!("test \"Huffman mutable last {case}\" {{");
        println!("    let enc = general__huffman_encoding__HuffmanEncoding_new()");
        for (value, bits) in values {
            encoding.add_data(HuffmanValue { value, bits });
            println!(
                "    general__huffman_encoding__HuffmanEncoding_add_data(mut enc, HuffmanValue {{ value: {value}, bits: {bits} }})"
            );
        }
        println!("    assert enc.num_bits == {}", encoding.num_bits);
        println!("    assert enc.data.len() == {}", encoding.data.len());
        for (index, expected) in encoding.data.iter().enumerate() {
            println!("    assert enc.data[{index}] == {expected}");
        }
        println!("}}");
    }
}

fn integer_digits() {
    fn check_bytes(len: usize, start: usize, text: &str) {
        for i in 0..len {
            let expected = text.as_bytes().get(i.wrapping_sub(start)).copied().unwrap_or(255);
            println!("    assert buf[{i}].unwrap_or(0) == {expected}");
        }
    }

    // Exercise the generic dispatch separately from the concrete writers.
    // Reusing storage makes stale digits and writes past the window visible.
    macro_rules! format_values {
        ($ty:ident, $kind:literal, $extreme:expr) => {{
            let mut original = itoa::Buffer::new();
            let capacity = std::mem::size_of_val(&original);
            let mut expected = vec![None; capacity];
            let width = original.format($extreme).len();
            let target = format!("{}{}", $kind, $ty::BITS);
            println!("test \"generic format {}\" {{", stringify!($ty));
            println!("    let storage = Buffer_new()");
            for value in [$extreme, 7, 0, $ty::MAX, 10] {
                let text = original.format(value);
                println!("    assert Buffer_format<[Option<u8>; {width}], {target}>(mut storage, {value}{target}) == \"{text}\"");
                for (slot, byte) in expected[width - text.len()..width].iter_mut().zip(text.bytes()) {
                    *slot = Some(byte);
                }
                for (index, byte) in expected.iter().enumerate() {
                    match byte {
                        Some(byte) => println!("    assert storage.bytes[{index}] == Option<u8>.Some({byte}u8)"),
                        None => println!("    assert storage.bytes[{index}].is_none()"),
                    }
                }
            }
            println!("}}");
        }};
    }
    format_values!(u8, "u", u8::MAX);
    format_values!(i8, "i", i8::MIN);
    format_values!(u16, "u", u16::MAX);
    format_values!(i16, "i", i16::MIN);
    format_values!(u32, "u", u32::MAX);
    format_values!(i32, "i", i32::MIN);
    format_values!(u64, "u", u64::MAX);
    format_values!(i64, "i", i64::MIN);
    format_values!(usize, "u", usize::MAX);
    format_values!(isize, "i", isize::MIN);

    let mut buffer = itoa::Buffer::new();
    macro_rules! unsigned {
        ($ty:ident) => {{
            let len = buffer.format($ty::MAX).len();
            let mut inputs = vec![0, 1, 9, 10, 99, 100, $ty::MAX - 1, $ty::MAX];
            for boundary in [1000u128, 10000, 10u128.pow(16), 10u128.pow(32)] {
                if boundary < $ty::MAX as u128 {
                    let x = boundary as $ty;
                    inputs.extend([x - 1, x, x + 1]);
                }
            }
            for x in inputs {
                let ty = stringify!($ty);
                let text = buffer.format(x);
                let arg = if $ty::BITS == 128 {
                    format!("({}u64, {}u64)", x as u64, (x as u128) >> 64)
                } else {
                    format!("{x}u{}", $ty::BITS)
                };
                if ty != "usize" {
                    println!("test \"{ty} decimal {x}\" {{");
                    println!("    let buf = [Option<u8>.Some(255); {len}]");
                    println!("    assert {ty}_fmt({arg}, mut buf) == {}", len - text.len());
                    check_bytes(len, len - text.len(), text);
                    println!("}}");
                }
                println!("test \"{ty} write {x}\" {{");
                println!("    let buf = [Option<u8>.Some(255); {len}]");
                println!("    assert {ty}_write({arg}, mut buf) == \"{text}\"");
                check_bytes(len, len - text.len(), text);
                println!("}}");
            }
        }};
    }
    unsigned!(u8);
    unsigned!(u16);
    unsigned!(u32);
    unsigned!(u64);
    unsigned!(u128);
    unsigned!(usize);

    macro_rules! signed {
        ($ty:ident) => {{
            let len = buffer.format($ty::MIN).len();
            let mut inputs = vec![$ty::MIN, $ty::MIN + 1, 0, $ty::MAX - 1, $ty::MAX];
            for value in [1i128, 9, 10, 99, 100, 1000, 10000, 10i128.pow(16), 10i128.pow(32)] {
                if value <= $ty::MAX as i128 {
                    inputs.extend([value as $ty, -value as $ty]);
                }
            }
            for x in inputs {
                let ty = stringify!($ty);
                let text = buffer.format(x);
                let arg = if $ty::BITS == 128 {
                    format!("({}u64, {}u64)", x as u64, (x as u128) >> 64)
                } else {
                    format!("{x}i{}", $ty::BITS)
                };
                println!("test \"{ty} write {x}\" {{");
                println!("    let buf = [Option<u8>.Some(255); {len}]");
                println!("    assert {ty}_write({arg}, mut buf) == \"{text}\"");
                check_bytes(len, len - text.len(), text);
                println!("}}");
            }
        }};
    }
    signed!(i8);
    signed!(i16);
    signed!(i32);
    signed!(i64);
    signed!(i128);
    signed!(isize);

    println!("struct Seven {{}}");
    println!("impl BaConst_usize for Seven {{ fn value() -> u64 {{ 7 }} }}");
    for (function, start) in [("enc_16lsd<Seven>", 7), ("enc_16lsd__7", 7), ("enc_16lsd__23", 23)] {
        for n in [0u64, 1, 1234567890123456, 9999999999999999] {
            println!("test \"{function} padded digits {n}\" {{");
            println!("    let buf = [Option<u8>.Some(255); 40]");
            println!("    {function}(mut buf, {n}u64)");
            check_bytes(40, start, &format!("{n:016}"));
            println!("}}");
        }
    }
}

fn floating_digits() {
    // Exponents advance from the start. Mantissas write backwards from
    // the end. Compare both guarded ranges to Rust's decimal digits.
    fn guarded(name: &str, value: i64, suffix: &str, backwards: bool) {
        let text = value.to_string();
        let mut bytes = [0xff; 24];
        bytes[2..2 + text.len()].copy_from_slice(text.as_bytes());
        let cursor = if backwards { 2 + text.len() } else { 2 };
        println!("test \"{name} {value}\" {{");
        println!("    let buf = [Option<u8>.Some(255u8); 24]");
        let call = format!("{name}({value}{suffix}, mut buf, {cursor}i64)");
        if backwards {
            println!("    {call}");
        } else {
            println!("    assert {call} == {}u64", text.len());
        }
        for (i, byte) in bytes.iter().enumerate() {
            println!("    assert buf[{i}] == Option<u8>.Some({byte}u8)");
        }
        println!("}}");
    }
    for exponent in [-324, -100, -99, -9, 0, 9, 10, 99, 100, 308] {
        guarded("write_exponent3", exponent, "i64", false);
        if (-99..=99).contains(&exponent) {
            guarded("write_exponent2", exponent, "i64", false);
        }
    }
    for mantissa in [0, 9, 10, 99, 100, 9999, 10000, 123456789, 98765432101234567] {
        guarded("write_mantissa_long", mantissa, "u64", true);
        if u32::try_from(mantissa).is_ok() {
            guarded("write_mantissa", mantissa, "u32", true);
        }
    }
    // Use the Rust writer on initialized storage so even writes outside
    // the returned text are observable. Keep guards on both ends.
    macro_rules! check {
        ($ty:ident, $writer:ident) => {{
            let ty = stringify!($ty);
            let mut original = ryu::Buffer::new();
            for method in ["format", "format_finite"] {
                println!("test \"{ty} generic {method} with reused storage\" {{");
                println!("    let storage = buffer__Buffer_new()");
                let mut expected = [0xffu8; 32];
                for value in [
                    $ty::MIN, 0.0, -0.0, $ty::from_bits(1), -$ty::MIN_POSITIVE, 1.25,
                    12345.678, 1e10, 1e-5, 1e-8, $ty::MAX, $ty::INFINITY,
                    $ty::NEG_INFINITY, -$ty::NAN,
                ] {
                    if method == "format_finite" && !value.is_finite() {
                        continue;
                    }
                    let text = if method == "format" {
                        original.format(value)
                    } else {
                        original.format_finite(value)
                    };
                    let arg = format!("{ty}.from_bits({})", value.to_bits());
                    println!("    assert buffer__Buffer_{method}<{ty}>(mut storage, {arg}) == \"{text}\"");
                    if value.is_finite() {
                        // The pinned writer needs at most 24 writable bytes.
                        let n = unsafe { ryu::raw::$writer(value, expected[4..28].as_mut_ptr()) };
                        assert_eq!(&expected[4..4 + n], text.as_bytes());
                    }
                    for (i, &byte) in expected[4..28].iter().enumerate() {
                        if byte == 0xff {
                            println!("    assert storage.bytes[{i}].is_none()");
                        } else {
                            println!("    assert storage.bytes[{i}] == Option<u8>.Some({byte}u8)");
                        }
                    }
                }
                println!("}}");
            }
            for value in [$ty::MIN, -0.0, $ty::from_bits(1), 1.25, 1e10, 12345.678, $ty::MAX] {
                let mut bytes = [0xffu8; 32];
                let n = unsafe { ryu::raw::$writer(value, bytes[4..28].as_mut_ptr()) };
                let arg = format!("{ty}.from_bits({})", value.to_bits());
                for name in [stringify!($writer), concat!(stringify!($ty), "_write_to_ryu_buffer")] {
                    println!("test \"{name} guarded output {}\" {{", value.to_bits());
                    println!("    let buf = [Option<u8>.Some(255u8); 32]");
                    println!("    assert {name}({arg}, mut buf, 4i64) == {n}u64");
                    for (i, byte) in bytes.iter().enumerate() {
                        println!("    assert buf[{i}] == Option<u8>.Some({byte}u8)");
                    }
                    println!("}}");
                }
            }
        }};
    }
    check!(f32, format32);
    check!(f64, format64);
}

fn buffer_sizes<T: Clone + Default>(prefix: &str, new: T) {
    // Both pinned buffers contain a single byte array. Compare its length
    // without inspecting any uninitialized Rust storage.
    let cloned = new.clone();
    println!("test \"fresh buffer storage\" {{");
    for (name, arg, value) in [
        ("new", "", new),
        ("default", "", T::default()),
        ("clone", "fresh_new", cloned),
    ] {
        println!("    let fresh_{name} = {prefix}Buffer_{name}({arg})");
        println!(
            "    assert fresh_{name}.bytes.len() == {}",
            std::mem::size_of_val(&value)
        );
        println!(
            "    for i in 0u64..fresh_{name}.bytes.len() {{ assert fresh_{name}.bytes[i].is_none() }}"
        );
    }
    println!("}}");
}

fn winning_lines() {
    use Players::*;
    let mut boards = vec![
        [Blank; 9],
        [
            PlayerX, PlayerO, PlayerX, PlayerX, PlayerO, PlayerO, PlayerO, PlayerX, PlayerX,
        ],
    ];
    for side in [PlayerX, PlayerO] {
        for line in [
            [0, 1, 2],
            [3, 4, 5],
            [6, 7, 8],
            [0, 3, 6],
            [1, 4, 7],
            [2, 5, 8],
            [0, 4, 8],
            [2, 4, 6],
        ] {
            let mut board = [Blank; 9];
            for square in line {
                board[square] = side;
            }
            boards.push(board);
        }
    }
    for (i, squares) in boards.into_iter().enumerate() {
        let board: Vec<_> = squares.chunks(3).map(<[Players]>::to_vec).collect();
        let rows = board
            .iter()
            .map(|row| {
                let cells = row.iter().map(|p| format!(".{p:?}")).collect::<Vec<_>>();
                format!("[{}]", cells.join(", "))
            })
            .collect::<Vec<_>>();
        println!("test \"Winning lines {i}\" {{");
        println!("    let board: Vec<Vec<Players>> = [{}]", rows.join(", "));
        for side in [Blank, PlayerX, PlayerO] {
            println!(
                "    assert win_check(.{side:?}, board) == {}",
                win_check(side, &board)
            );
        }
        println!("}}");
    }
}

fn ordered_searches() {
    use the_algorithms_rust::searching::{
        binary_search, binary_search_rec, exponential_search, fibonacci_search,
        interpolation_search, saddleback_search, ternary_search_rec,
    };
    for (i, row) in [vec![], vec![2], vec![1, 2, 2, 4, 8], vec![8, 4, 2, 2, 1]]
        .into_iter()
        .enumerate()
    {
        println!("test \"Ordered search row {i}\" {{");
        println!("    let row: Vec<i32> = {row:?}");
        for x in 0..=9 {
            check_index(
                &format!("binary_search({x}i32, row)"),
                binary_search(&x, &row),
            );
            check_index(
                &format!("binary_search_rec({x}i32, row, 0, row.len())"),
                binary_search_rec(&x, &row, 0, row.len()),
            );
            if !row.is_empty() {
                let (mut left, mut right) = (0, row.len());
                let asc = is_asc_arr(&row);
                let found = match_compare(&x, &row, &mut left, &mut right, asc);
                println!("    let left{x}: u64 = 0");
                println!("    let right{x} = row.len()");
                println!(
                    "    assert match_compare({x}i32, row, mut left{x}, mut right{x}, {asc}) == {found}"
                );
                println!("    assert left{x} == {left} && right{x} == {right}");
            }
            if row.is_sorted() {
                check_index(
                    &format!("exponential_search({x}i32, row)"),
                    exponential_search(&x, &row),
                );
                check_index(
                    &format!("fibonacci_search({x}i32, row)"),
                    fibonacci_search(&x, &row),
                );
                if row.is_empty() || x >= row[0] {
                    let end = row.len().saturating_sub(1);
                    check_index(
                        &format!("ternary_search_rec({x}i32, row, 0, {end})"),
                        ternary_search_rec(&x, &row, 0, end),
                    );
                }
            }
        }
        println!("}}");
    }
    println!("test \"Interpolation and saddleback searches\" {{");
    let nums = [1, 2, 3, 4, 5];
    let table = [vec![1, 3, 5], vec![2, 4, 6]];
    println!("    let nums: Vec<i32> = {nums:?}");
    println!("    let table: Vec<Vec<i32>> = {table:?}");
    for x in 0..=7 {
        let (row, col) = saddleback_search(&table, x);
        println!("    let pos{x} = saddleback_search(table, {x})");
        println!("    assert pos{x}.0 == {row} && pos{x}.1 == {col}");
        let expected = match interpolation_search::<i32>(&nums, &x) {
            Ok(n) => format!(".Ok(v) => v == {n}"),
            Err(n) => format!(".Err(e) => e.value == {n}"),
        };
        println!(
            "    assert match (try interpolation_search<i32>(nums, {x})) {{ {expected}, _ => false }}"
        );
    }
    println!("}}");
}

fn comparison_results() {
    use the_algorithms_rust::dynamic_programming::{
        maximum_subarray, minimum_palindrome_partitions,
    };
    use the_algorithms_rust::math::perfect_cube_binary_search;
    println!("test \"Cubes and palindrome cuts\" {{");
    for x in -65..=65 {
        let cube = perfect_cube_binary_search(x);
        println!("    assert perfect_cube_binary_search({x}) == {cube}");
    }
    for s in ["", "a", "aabb", "racecar", "a水aé"] {
        let cuts = minimum_palindrome_partitions(s);
        println!("    assert minimum_palindrome_partitions({s:?}) == {cuts}");
    }
    println!("}}");
    for (i, data) in [vec![], vec![-4], vec![-3, 4, -1, 3], vec![-5, -2, -7]]
        .into_iter()
        .enumerate()
    {
        let expected = match maximum_subarray(&data) {
            Ok(n) => format!(".Ok(v) => v == {n}"),
            Err(e) => format!(".Err(e) => match e.value {{ .{e:?} => true }}"),
        };
        println!("test \"Maximum subarray {i}\" {{");
        println!("    let data: Vec<i64> = {data:?}");
        println!("    assert match (try maximum_subarray(data)) {{ {expected}, _ => false }}\n}}");
    }
    println!("test \"Dynamic programming tables\" {{");
    let weights = [1, 2];
    let table = [vec![0, 0, 0, 0], vec![0, 3, 3, 3], vec![0, 3, 5, 8]];
    println!("    let weights: Vec<u64> = {weights:?}");
    println!("    let table: Vec<Vec<u64>> = {table:?}");
    for cap in 0..4 {
        let expected = retrieve_knapsack_items(&weights, &table, 2, cap);
        println!("    let result{cap} = retrieve_knapsack_items(weights, table, 2, {cap})");
        println!("    assert result{cap}.len() == {}", expected.len());
        for (j, v) in expected.iter().enumerate() {
            println!("    assert result{cap}[{j}] == {v}");
        }
    }
    let a = ['a', 'b', '水'];
    let b = ['b', '水', 'b', 'a'];
    println!("    let a: Vec<u32> = {:?}", a.map(u32::from));
    println!("    let b: Vec<u32> = {:?}", b.map(u32::from));
    println!("    let lengths = initialize_lcs_lengths(a, b)");
    let lengths = initialize_lcs_lengths(&a, &b);
    println!("    assert lengths.len() == {}", lengths.len());
    for (i, row) in lengths.iter().enumerate() {
        println!("    assert lengths[{i}].len() == {}", row.len());
        for (j, v) in row.iter().enumerate() {
            println!("    assert lengths[{i}][{j}] == {v}");
        }
    }
    println!("}}");
    for (i, (x, y)) in [(1, 2), (2, 1), (1, 1)].into_iter().enumerate() {
        println!("test \"Candidate and suffix comparison {i}\" {{");
        let candidate = |weight| Candidate {
            estimated_weight: weight,
            real_weight: 0,
            state: 3,
        };
        let (a, b) = (candidate(x), candidate(y));
        for (name, weight) in [("a", x), ("b", y)] {
            println!(
                "    let {name} = Candidate<i32, i32> {{ estimated_weight: {weight}, real_weight: 0, state: 3 }}"
            );
        }
        let prefix = "graph__astar__Candidate_V__E__";
        println!(
            "    assert match {prefix}cmp(a, b) {{ .{:?} => true, _ => false }}",
            a.cmp(&b)
        );
        let partial = a.partial_cmp(&b).unwrap();
        println!(
            "    assert match {prefix}partial_cmp(a, b) {{ .Some(.{partial:?}) => true, _ => false }}"
        );
        let s = Suffix {
            index: 0,
            rank: (x, 2),
        };
        let t = Suffix {
            index: 1,
            rank: (y, 4),
        };
        println!("    let s = Suffix {{ index: 0, rank: ({x}, 2) }}");
        println!("    let t = Suffix {{ index: 1, rank: ({y}, 4) }}");
        println!(
            "    assert match string__suffix_array__Suffix_cmp(s, t) {{ .{:?} => true, _ => false }}",
            s.cmp(&t)
        );
        println!("}}");
    }
}

fn text_encoding_oracles() {
    use the_algorithms_rust::ciphers::{base32_decode, base32_encode, base85_decode, decode_ascii};
    use the_algorithms_rust::hashing::md5_hex;

    println!("test \"base encodings and hex digest\" {{");
    for (case, input) in [
        b"".as_slice(),
        b"Hello World!",
        b"123456",
        b"some long complex string",
        &[0, 1, 2, 250, 255],
    ]
    .iter()
    .enumerate()
    {
        let encoded = base32_encode(input);
        println!("    let input{case}: Vec<u8> = {input:?}");
        println!("    assert base32_encode(input{case}) == {encoded:?}");
        let decoded = base32_decode(&encoded).expect("roundtrip");
        println!("    let encoded{case}: Vec<u8> = {encoded:?}");
        println!("    assert match (try base32_decode(encoded{case})) {{ .Ok(v) => v == {decoded:?}, .Err(_) => false }}");
        println!("    assert md5_hex(input{case}) == {:?}", md5_hex(input));
    }
    for (case, input) in [b"".as_slice(), b"0etOA2#", b"@UX=h+?24"].iter().enumerate() {
        println!("    let b85input{case}: Vec<u8> = {input:?}");
        println!("    assert base85_decode(b85input{case}) == {:?}", base85_decode(input));
    }
    for (case, input) in [b"!".as_slice(), &[0xff, b'A']].iter().enumerate() {
        let expected = base32_decode(input).expect_err("invalid input");
        println!("    let bad{case}: Vec<u8> = {input:?}");
        println!("    assert match (try base32_decode(bad{case})) {{ .Err(e) => e.value == {expected:?}, .Ok(_) => false }}");
    }
    for (case, input) in [
        "",
        "44 23 24 43 24 43 11 44 15 43 44 ",
        "94 63 64 83 64 48 77 00 05 47 48 ",
        "11 22 33 4",
    ]
    .iter()
    .enumerate()
    {
        println!("    assert decode_ascii({input:?}) == {:?}", decode_ascii(input));
    }
    println!("}}\n");
}

fn json_utf8_as_str_oracle() {
    println!("pub struct WitnessJsonRead {{ line: u64, column: u64, failed: bool }}");
    println!("fn witness_json_error() -> Error {{ Error {{ err: ErrorImpl {{ code: ErrorCode.EofWhileParsingString, line: 0, column: 0 }} }} }}");
    println!("impl BaTrait_read_Read for WitnessJsonRead {{");
    println!("    fn should_early_return_if_failed() -> bool {{ false }}");
    println!("    fn parse_str_raw(mut arg0: Self, mut arg1: Vec<u8>) -> std.Result<Reference<Vec<u8>>, Error> {{ assert false }}");
    println!("    fn byte_offset(arg0: Self) -> u64 {{ 0 }}");
    println!("    fn decode_hex_escape(mut arg0: Self) -> std.Result<u16, Error> {{ .Err(witness_json_error()) }}");
    println!("    fn discard(mut arg0: Self) -> () {{ () }}");
    println!("    fn ignore_str(mut arg0: Self) -> std.Result<(), Error> {{ .Ok(()) }}");
    println!("    fn parse_str(mut arg0: Self, mut arg1: Vec<u8>) -> std.Result<Reference<str>, Error> {{ .Err(witness_json_error()) }}");
    println!("    fn next(mut arg0: Self) -> std.Result<Option<u8>, Error> {{ .Ok(Option<u8>.None) }}");
    println!("    fn peek(mut arg0: Self) -> std.Result<Option<u8>, Error> {{ .Ok(Option<u8>.None) }}");
    println!("    fn peek_position(arg0: Self) -> Position {{ Position {{ line: arg0.line, column: arg0.column }} }}");
    println!("    fn position(arg0: Self) -> Position {{ Position {{ line: arg0.line, column: arg0.column }} }}");
    println!("    fn set_failed(mut arg0: Self, mut arg1: bool) -> () {{ arg0.failed = arg1 }}");
    println!("}}");
    println!("test \"json as_str utf8 positions\" {{");
    for (case, (bytes, line, column)) in [
        (b"text".as_slice(), 3u64, 10u64),
        (&[0xff], 4, 10),
        (&[b'a', 0xff], 5, 12),
        (&[b'a', 0xe1, 0x80], 6, 20),
    ]
    .iter()
    .enumerate()
    {
        println!("    let bytes{case}: Vec<u8> = {bytes:?}");
        println!("    let reader{case} = WitnessJsonRead {{ line: {line}, column: {column}, failed: false }}");
        match std::str::from_utf8(bytes) {
            Ok(text) => println!(
                "    assert match (try as_str<WitnessJsonRead>(reader{case}, bytes{case})) {{ .Ok(s) => s == {text:?}, .Err(_) => false }}"
            ),
            Err(error) => {
                let expected_column = column.saturating_sub(bytes.len() as u64 - error.valid_up_to() as u64);
                println!("    assert match (try as_str<WitnessJsonRead>(reader{case}, bytes{case})) {{");
                println!("        .Err(e) => e.value.err.line == {line} && e.value.err.column == {expected_column} && match e.value.err.code {{ .InvalidUnicodeCodePoint => true, _ => false }},");
                println!("        .Ok(_) => false");
                println!("    }}");
            }
        }
    }
    println!("}}\n");
}

fn digests() {
    use the_algorithms_rust::hashing::{md5, sha224, sha256};
    println!("test \"complete digests\" {{");
    // Lengths around the padding and block boundaries.
    for (case, len) in [0usize, 1, 3, 55, 56, 57, 63, 64, 65, 119, 120, 128, 200]
        .into_iter()
        .enumerate()
    {
        let message: Vec<u8> = (0..len).map(|i| (i * 37 + len) as u8).collect();
        println!("    let message{case}: Vec<u8> = {message:?}");
        println!("    assert md5(message{case}) == {:?}", md5(&message));
        println!("    assert sha224(message{case}) == {:?}", sha224(&message));
        println!("    assert sha256(message{case}) == {:?}", sha256(&message));
    }
    println!("}}\n");
}

fn checked_algorithms() {
    use the_algorithms_rust::ciphers::theoretical_rot13;
    use the_algorithms_rust::math::{
        Matrix, aliquot_sum, combinations, leaky_relu, mod_inverse, modular_exponential,
    };
    println!("test \"valid integer arguments\" {{");
    for n in 1..=64 {
        println!("    assert aliquot_sum({n}) == {}", aliquot_sum(n));
    }
    for n in 0..=12 {
        for k in 0..=n {
            println!(
                "    assert combinations({n}, {k}) == {}",
                combinations(n, k)
            );
        }
    }
    for a in 0..17 {
        println!(
            "    assert legendre_symbol({a}, 17) == {}",
            legendre_symbol(a, 17)
        );
    }
    for x in 1..17 {
        println!(
            "    assert mod_inverse_3({x}, 17) == {}",
            mod_inverse(x, 17)
        );
        for power in [-3, -1, 0, 1, 6] {
            let value = modular_exponential(x, power, 17);
            println!("    assert modular_exponential({x}, {power}, 17) == {value}");
        }
    }
    println!("}}");

    println!("test \"owned text and matrix data\" {{");
    for text in ["", "aMz z!", "éü水abc"] {
        println!(
            "    assert theoretical_rot13({text:?}) == {:?}",
            theoretical_rot13(text)
        );
    }
    let data = vec![0, 1, 2, -3, 4, 5];
    let matrix = Matrix::new(data.clone(), 2, 3);
    println!("    let data: Vec<i32> = {data:?}");
    println!("    let m = math__matrix_ops__Matrix_T__new(move data, 2, 3)");
    println!("    assert m.rows == 2 && m.cols == 3 && m.data.len() == 6");
    for i in 0..6 {
        println!("    assert m.data[{i}] == {}", matrix[[i / 3, i % 3]]);
    }
    println!("}}");
    let input = vec![-5.0, -0.0, 0.0, 1.0, 3.5];
    for (i, alpha) in [0.0, 0.125, 1.0].into_iter().enumerate() {
        let actual = leaky_relu(&input, alpha);
        println!("test \"leaky relu {i}\" {{");
        println!("    let input: Vec<f64> = {input:?}");
        println!("    let output = leaky_relu(input, {alpha:?})");
        println!("    assert output.len() == {}", actual.len());
        for (j, value) in actual.iter().enumerate() {
            println!("    assert output[{j}].to_bits() == {}", value.to_bits());
            println!("    assert input[{j}].to_bits() == {}", input[j].to_bits());
        }
        println!("}}");
    }
}

fn segments() {
    use the_algorithms_rust::geometry::{Point, Segment};
    let line = Segment::new(0., 0., 3., 3.);
    let prefix = "geometry__segment__Segment_";
    println!("test \"segment endpoints and crossings\" {{");
    println!("    let line = {prefix}new(0.0, 0.0, 3.0, 3.0)");
    for (i, x) in [-1., 0., 1., 3., 4., 2.].into_iter().enumerate() {
        let y = if i == 5 { -1. } else { x };
        let point = Point::new(x, y);
        println!("    let p{i} = geometry__point__Point_new({x:?}, {y:?})");
        println!(
            "    assert {prefix}on_segment(line, p{i}) == {}",
            line.on_segment(&point)
        );
        if line.is_colinear(&point) {
            let expected = line.colinear_point_on_segment(&point);
            println!("    assert {prefix}colinear_point_on_segment(line, p{i}) == {expected}");
        }
    }
    for (a, b, c, d) in [
        (0., 3., 3., 0.),
        (3., 3., 4., 5.),
        (1., 1., 2., 2.),
        (0., 2., 1., 3.),
    ] {
        let expected = line.intersects(&Segment::new(a, b, c, d));
        let other = format!("{prefix}new({a:?}, {b:?}, {c:?}, {d:?})");
        println!("    assert {prefix}intersects(line, {other}) == {expected}");
    }
    println!("}}");
}



fn imagebuffer_clone_from_runtime() {
    use image::{ImageBuffer, Rgb};

    print_clone_container_probe();
    let source_container = CloneContainerProbe {
        data: [1, 2, 3, 4, 5, 6],
        cloned: 0,
    };
    let target_container = CloneContainerProbe {
        data: [9, 9, 9, 9, 9, 9],
        cloned: 0,
    };
    let source = ImageBuffer::<Rgb<u8>, _>::from_raw(2, 1, source_container).unwrap();
    let mut target = ImageBuffer::<Rgb<u8>, _>::from_raw(1, 2, target_container).unwrap();
    target.clone_from(&source);
    assert_eq!(target.width(), 2);
    assert_eq!(target.height(), 1);
    assert_eq!(target.as_raw().data, [2, 3, 4, 5, 6, 7]);

    println!("test \"imagebuffer clone_from handwritten container witness\" {{");
    println!("    let srgb = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}");
    println!("    let sourcec = CloneContainerProbe {{ data: [1u8, 2u8, 3u8, 4u8, 5u8, 6u8], cloned: 0 }}");
    println!("    let targetc = CloneContainerProbe {{ data: [9u8, 9u8, 9u8, 9u8, 9u8, 9u8], cloned: 0 }}");
    println!("    let source = ImageBuffer<Rgb<u8>, CloneContainerProbe> {{ width: 2, height: 1, color: srgb, data: sourcec, _phantom: () }}");
    println!("    let target = ImageBuffer<Rgb<u8>, CloneContainerProbe> {{ width: 1, height: 2, color: srgb, data: targetc, _phantom: () }}");
    println!("    images__buffer__ImageBuffer_P__Container__clone_from(mut target, source)");
    println!("    assert target.width == 2 && target.height == 1");
    for (index, value) in [2u8, 3, 4, 5, 6, 7].iter().enumerate() {
        println!("    assert target.data.data[{index}] == {value}u8");
    }
    println!("    assert target.data.cloned == 1");
    println!("}}");
}

fn clone_aggregate_image_runtime() {
    use image::error::{
        DecodingError, EncodingError, ImageFormatHint, LimitError, LimitErrorKind,
        ParameterError, ParameterErrorKind, UnsupportedError, UnsupportedErrorKind,
    };
    use image::{ExtendedColorType, ImageError, ImageFormat};

    println!("test \"clone of image error aggregates\" {{");
    for format in [ImageFormat::Png, ImageFormat::Tiff, ImageFormat::Jpeg] {
        let hint = ImageFormatHint::from(format);
        let unsupported = UnsupportedError::from_format_and_kind(
            hint.clone(),
            UnsupportedErrorKind::Color(ExtendedColorType::A8),
        );
        let UnsupportedErrorKind::Color(color) = unsupported.kind() else {
            panic!()
        };
        let ImageFormatHint::Exact(source) = unsupported.format_hint() else {
            panic!()
        };
        println!(
            "    let unsupported{format:?} = UnsupportedError {{ format: ImageFormatHint.Exact {{ field0: .{format:?} }}, kind: UnsupportedErrorKind.Color {{ field0: .A8 }} }}"
        );
        println!(
            "    assert match error__UnsupportedError_kind(unsupported{format:?}) {{ .Color {{ field0: .{color:?} }} => true, _ => false }}"
        );
        println!(
            "    assert match error__UnsupportedError_format_hint(unsupported{format:?}) {{ .Exact {{ field0: .{source:?} }} => true, _ => false }}"
        );

        let decoding = DecodingError::from_format_hint(hint.clone());
        let ImageFormatHint::Exact(decoded) = decoding.format_hint() else {
            panic!()
        };
        println!(
            "    let decoding{format:?} = error__DecodingError_from_format_hint(move ImageFormatHint.Exact {{ field0: .{format:?} }})"
        );
        println!(
            "    assert match error__DecodingError_format_hint(decoding{format:?}) {{ .Exact {{ field0: .{decoded:?} }} => true, _ => false }}"
        );

        let encoding = EncodingError::from_format_hint(hint.clone());
        let ImageFormatHint::Exact(encoded) = encoding.format_hint() else {
            panic!()
        };
        println!(
            "    let encoding{format:?} = error__EncodingError_from_format_hint(move ImageFormatHint.Exact {{ field0: .{format:?} }})"
        );
        println!(
            "    assert match error__EncodingError_format_hint(encoding{format:?}) {{ .Exact {{ field0: .{encoded:?} }} => true, _ => false }}"
        );

        let converted = UnsupportedError::from(hint);
        let ImageFormatHint::Exact(converted_format) = converted.format_hint() else {
            panic!()
        };
        println!(
            "    let converted{format:?} = error__UnsupportedError_from(move ImageFormatHint.Exact {{ field0: .{format:?} }})"
        );
        println!(
            "    assert match error__UnsupportedError_format_hint(converted{format:?}) {{ .Exact {{ field0: .{converted_format:?} }} => true, _ => false }}"
        );
        println!(
            "    assert match error__UnsupportedError_kind(converted{format:?}) {{ .Format {{ field0: .Exact {{ field0: .{converted_format:?} }} }} => true, _ => false }}"
        );
    }
    println!("}}");

    println!("test \"clone of parameter and limit error kinds\" {{");
    for (name, blood, rust) in [
        ("dimension", "DimensionMismatch", ParameterErrorKind::DimensionMismatch),
        ("no_more_data", "NoMoreData", ParameterErrorKind::NoMoreData),
        ("buffer", "BufferSizeMismatch", ParameterErrorKind::BufferSizeMismatch),
    ] {
        let error = ParameterError::from_kind(rust);
        let kind = error.kind();
        println!(
            "    let parameter_{name} = error__ParameterError_from_kind(move ParameterErrorKind.{blood})"
        );
        println!(
            "    assert match error__ParameterError_kind(parameter_{name}) {{ .{blood} => true, _ => false }}",
            blood = if matches!(kind, ParameterErrorKind::DimensionMismatch) {
                "DimensionMismatch"
            } else if matches!(kind, ParameterErrorKind::NoMoreData) {
                "NoMoreData"
            } else {
                "BufferSizeMismatch"
            }
        );
    }
    for (name, blood, rust) in [
        ("dimension", "DimensionError", LimitErrorKind::DimensionError),
        ("memory", "InsufficientMemory", LimitErrorKind::InsufficientMemory),
    ] {
        let error = LimitError::from_kind(rust);
        let kind = error.kind();
        println!("    let limit_{name} = LimitError {{ kind: LimitErrorKind.{blood} }}");
        println!(
            "    assert match error__LimitError_kind(limit_{name}) {{ .{blood} => true, _ => false }}",
            blood = if matches!(kind, LimitErrorKind::DimensionError) {
                "DimensionError"
            } else {
                "InsufficientMemory"
            }
        );
    }
    println!("}}");

    println!("test \"clone in nested image end predicate\" {{");
    for (name, blood, error, expected) in [
        (
            "no_more_data",
            "ImageError.Parameter { field0: ParameterError { kind: ParameterErrorKind.NoMoreData, underlying: .None } }",
            ImageError::Parameter(ParameterError::from_kind(ParameterErrorKind::NoMoreData)),
            true,
        ),
        (
            "dimension",
            "ImageError.Parameter { field0: ParameterError { kind: ParameterErrorKind.DimensionMismatch, underlying: .None } }",
            ImageError::Parameter(ParameterError::from_kind(ParameterErrorKind::DimensionMismatch)),
            false,
        ),
    ] {
        fn is_end_reached_original(err: &ImageError) -> bool {
            if let ImageError::Parameter(param_err) = err {
                matches!(param_err.kind(), ParameterErrorKind::NoMoreData)
            } else {
                false
            }
        }
        let actual = is_end_reached_original(&error);
        assert_eq!(actual, expected);
        println!("    assert is_end_reached({blood}) == {actual}");
    }
    println!("}}");
}

fn clone_aggregate_hdr_runtime() {
    use image::codecs::hdr::HdrDecoder;
    let bytes = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\nEXPOSURE=2.0\n\n-Y 2 +X 3\n";
    let decoder = HdrDecoder::new(&bytes[..]).expect("valid HDR header");
    let metadata = decoder.metadata();
    let attributes = metadata
        .custom_attributes
        .iter()
        .map(|(key, value)| format!("({key:?}, {value:?})"))
        .collect::<Vec<_>>()
        .join(", ");
    println!("test \"clone of HDR metadata\" {{");
    println!(
        "    let hdr = HdrDecoder<u8> {{ r: 0, meta: HdrMetadata {{ width: {}, height: {}, orientation: (({}, {}), ({}, {})), exposure: {}, color_correction: .None, pixel_aspect_ratio: .None, custom_attributes: [{}] }} }}",
        metadata.width,
        metadata.height,
        metadata.orientation.0 .0,
        metadata.orientation.0 .1,
        metadata.orientation.1 .0,
        metadata.orientation.1 .1,
        metadata
            .exposure
            .map(|x| format!(".Some({x:?}f32)"))
            .unwrap_or_else(|| ".None".into()),
        attributes
    );
    println!("    let metadata = codecs__hdr__decoder__HdrDecoder_R__metadata<u8>(hdr)");
    println!("    assert metadata.width == {} && metadata.height == {}", metadata.width, metadata.height);
    println!(
        "    assert metadata.orientation.0.0 == {} && metadata.orientation.0.1 == {} && metadata.orientation.1.0 == {} && metadata.orientation.1.1 == {}",
        metadata.orientation.0 .0,
        metadata.orientation.0 .1,
        metadata.orientation.1 .0,
        metadata.orientation.1 .1
    );
    println!("    assert metadata.custom_attributes.len() == {}", metadata.custom_attributes.len());
    for (index, (key, value)) in metadata.custom_attributes.iter().enumerate() {
        println!(
            "    assert metadata.custom_attributes[{index}].0 == {key:?} && metadata.custom_attributes[{index}].1 == {value:?}"
        );
    }
    println!("}}");
}

fn clone_aggregate_log_runtime() {
    let mut builder = log::MetadataBuilder::new();
    builder.level(log::Level::Warn).target("clone-target");
    let metadata = builder.build();
    println!("test \"clone of log metadata\" {{");
    println!(
        "    let built = MetadataBuilder__a__build(MetadataBuilder {{ metadata: Metadata {{ level: .Warn, target: \"clone-target\" }} }})"
    );
    println!(
        "    assert match built.level {{ .{:?} => true, _ => false }}",
        metadata.level()
    );
    println!("    assert built.target == {:?}", metadata.target());
    println!("}}");
}

fn clone_aggregate_jarvis_runtime() {
    use the_algorithms_rust::geometry::{jarvis_march, Point};
    let cases: Vec<Vec<(f64, f64)>> = vec![
        vec![],
        vec![(0.0, 0.0), (0.0, 0.0), (0.0, 0.0)],
        vec![(1.0, 1.0), (2.0, 1.0), (1.5, 2.0)],
        vec![(1.0, 1.0), (2.0, 1.0), (2.0, 2.0), (1.0, 2.0)],
        vec![(1.0, 0.0), (2.0, 0.0), (3.0, 0.0), (4.0, 0.0)],
    ];
    println!("test \"clone in jarvis march\" {{");
    for (index, case) in cases.iter().enumerate() {
        let input = case
            .iter()
            .map(|(x, y)| format!("geometry__point__Point_new({x:?}, {y:?})"))
            .collect::<Vec<_>>()
            .join(", ");
        let points = case
            .iter()
            .map(|(x, y)| Point::new(*x, *y))
            .collect::<Vec<_>>();
        let expected = jarvis_march(points);
        println!("    let out{index} = jarvis_march([{input}])");
        println!("    assert out{index}.len() == {}", expected.len());
        for (point_index, point) in expected.iter().enumerate() {
            println!(
                "    assert out{index}[{point_index}].x.to_bits() == {} && out{index}[{point_index}].y.to_bits() == {}",
                point.x.to_bits(),
                point.y.to_bits()
            );
        }
    }
    println!("}}");
}

fn byte_vec(bytes: &[u8]) -> String {
    format!(
        "[{}]",
        bytes
            .iter()
            .map(|byte| format!("{byte}u8"))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn regex_cow_snapshots() {
    use std::borrow::Cow;
    use regex::bytes::Replacer as BytesReplacer;
    use regex::Replacer as StringReplacer;

    println!("{}", r#"
struct Replacement { bytes: [u8; 3], text: str }
impl BaTrait_core_convert_AsRef for Replacement {
    fn as_ref__u8_(arg0: Self) -> [u8] { arg0.bytes[..] }
    fn as_ref_str(arg0: Self) -> str { (arg0.text).clone() }
}
"#);
    for (i, text) in ["é!", "a$1"].into_iter().enumerate() {
        let bytes = text.as_bytes();
        let vector = bytes.to_vec();
        let string = text.to_owned();
        let data = byte_vec(bytes);
        println!("test \"regex transparent replacements {i}\" {{");
        println!("    let input = Replacement {{ bytes: {data}, text: {text:?} }}");
        fn compare<T: ?Sized + ToOwned + PartialEq>(
            call: &str, result: Option<Cow<'_, T>>, expected: &T, literal: &str,
        ) {
            match result {
                None => println!("    assert match {call} {{ .None => true, .Some(_) => false }}"),
                Some(Cow::Borrowed(value)) => {
                    assert!(value == expected);
                    println!("    assert match {call} {{ .Some(c) => match c {{ .Borrowed {{ field0: x }} => x == {literal}, .Owned {{ field0: _ }} => false }}, .None => false }}");
                }
                Some(Cow::Owned(_)) => panic!("unexpected owned replacement"),
            }
        }
        let literal = format!("{text:?}");
        let mut byte_cow = Cow::Owned(vector.clone());
        let borrowed_bytes = Cow::Borrowed(bytes);
        let mut text_cow = Cow::Owned(string.clone());
        let borrowed_text = Cow::Borrowed(text);
        compare("no_expansion_2<Replacement>(input)", BytesReplacer::no_expansion(&mut &vector), bytes, &data);
        compare("no_expansion_4<Replacement>(input)", StringReplacer::no_expansion(&mut &string), text, &literal);
        for (name, value, method, result) in [
            ("slice", data.clone(), "__a__u8__no_expansion", BytesReplacer::no_expansion(&mut &bytes[..])),
            ("vec", format!("{data}[..].to_vec()"), "__a_alloc__vec__Vec_u8__no_expansion", BytesReplacer::no_expansion(&mut &vector)),
            ("bc", format!("BaCowBytes.Owned {{ field0: {data} }}"), "alloc__borrow__Cow__a___u8___no_expansion", BytesReplacer::no_expansion(&mut byte_cow)),
            ("br", format!("BaCowBytes.Borrowed {{ field0: {data} }}"), "__a_alloc__borrow__Cow__a___u8___no_expansion", BytesReplacer::no_expansion(&mut &borrowed_bytes)),
        ] {
            println!("    let {name} = {value}");
            compare(&format!("{method}(mut {name})"), result, bytes, &data);
        }
        for (name, value, method, result) in [
            ("s", literal.clone(), "__a_str_no_expansion", StringReplacer::no_expansion(&mut &string[..])),
            ("shared", literal.clone(), "__a_alloc__string__String_no_expansion", StringReplacer::no_expansion(&mut &string)),
            ("owned", literal.clone(), "alloc__string__String_no_expansion", StringReplacer::no_expansion(&mut string.clone())),
            ("tc", format!("BaCowStr.Owned {{ field0: {literal} }}"), "alloc__borrow__Cow__a__str__no_expansion", StringReplacer::no_expansion(&mut text_cow)),
            ("tr", format!("BaCowStr.Borrowed {{ field0: {literal} }}"), "__a_alloc__borrow__Cow__a__str__no_expansion", StringReplacer::no_expansion(&mut &borrowed_text)),
        ] {
            println!("    let {name} = {value}");
            compare(&format!("{method}(mut {name})"), result, text, &literal);
        }
        println!("}}");
    }

    struct ByteDefault;
    impl BytesReplacer for ByteDefault {
        fn replace_append(&mut self, _: &regex::bytes::Captures<'_>, _: &mut Vec<u8>) {}
    }
    struct StringDefault;
    impl StringReplacer for StringDefault {
        fn replace_append(&mut self, _: &regex::Captures<'_>, _: &mut String) {}
    }

    println!("impl BaTrait_regex_bytes_Replacer for u8 {{");
    println!("    fn no_expansion(mut arg0: u8) -> Option<BaCowBytes> {{ Option<BaCowBytes>.None }}");
    println!("    fn replace_append(mut arg0: u8, arg1: Captures, mut arg2: Vec<u8>) -> () {{ () }}");
    println!("}}");
    println!("impl BaTrait_regex_string_Replacer for u8 {{");
    println!("    fn no_expansion(mut arg0: u8) -> Option<BaCowStr> {{ Option<BaCowStr>.None }}");
    println!("    fn replace_append(mut arg0: u8, arg1: Captures_2, mut arg2: str) -> () {{ () }}");
    println!("}}");
    let mut byte_default = ByteDefault;
    assert!(BytesReplacer::no_expansion(&mut byte_default).is_none());
    println!("test \"regex bytes Cow replacer default\" {{");
    println!("    let br = 0u8");
    println!("    assert match no_expansion<u8>(mut br) {{ .Some(_) => false, .None => true }}");
    println!("}}");
    let mut string_default = StringDefault;
    assert!(StringReplacer::no_expansion(&mut string_default).is_none());
    println!("test \"regex string Cow replacer default\" {{");
    println!("    let sr = 0u8");
    println!("    assert match no_expansion_3<u8>(mut sr) {{ .Some(_) => false, .None => true }}");
    println!("}}");

    // Direct calls to the concrete no_expansion bodies: NoExpand always
    // yields the Borrowed variant with the inner content.
    {
        use regex::NoExpand as StrNoExpand;
        let mut ne = StrNoExpand("abc");
        let got = regex::Replacer::no_expansion(&mut ne).expect("NoExpand expands to a borrow");
        assert_eq!(&*got, "abc");
        assert!(matches!(got, std::borrow::Cow::Borrowed(_)));
        println!("test \"regex string NoExpand direct borrow\" {{");
        println!("    let ne = NoExpand_2 {{ field0: \"abc\" }}");
        println!("    assert match regex__string__NoExpand__s__no_expansion(mut ne) {{ .Some(c) => baCowStrRead((c).clone()) == \"abc\" && baCowStrIsBorrowed((c).clone()), .None => false }}");
        println!("}}");
    }
    {
        use regex::bytes::NoExpand as BytesNoExpand;
        let mut ne = BytesNoExpand(b"xy");
        let got = regex::bytes::Replacer::no_expansion(&mut ne).expect("NoExpand expands to a borrow");
        assert_eq!(&*got, b"xy");
        println!("test \"regex bytes NoExpand direct borrow\" {{");
        println!("    let ne = NoExpand {{ field0: [120u8, 121u8] }}");
        println!("    assert match regex__bytes__NoExpand__s__no_expansion(mut ne) {{ .Some(c) => baCowBytesRead((c).clone()).len() == 2, .None => false }}");
        println!("}}");
    }
    {
        let mut v: Vec<u8> = vec![65u8, 66];
        let got = regex::bytes::Replacer::no_expansion(&mut v).expect("Vec expansion");
        assert_eq!(&*got, b"AB");
        println!("test \"regex Vec u8 no_expansion direct\" {{");
        println!("    let vv = Vec<u8>.with_capacity(0)");
        println!("    vv.push(65u8)");
        println!("    vv.push(66u8)");
        println!("    assert match alloc__vec__Vec_u8__no_expansion(mut vv) {{ .Some(c) => baCowBytesRead((c).clone()).len() == 2, .None => false }}");
        println!("}}");
    }
}


fn json_visitor_coverage() {
    // Every deserialization below necessarily ends in one specific visitor
    // body: the serde_core value deserializers call exactly the visitor
    // method matching their scalar. The oracle verifies the produced values
    // through real serde deserialization; the Blood side drives the crate's
    // own Deserialize entry points through a handwritten witness
    // implementation, so the same visitor bodies are exercised inside the
    // genuine dispatch chain `Deserialize::deserialize -> deserialize_any ->
    // visit_*`. KeyClassifier and the map Visitor are crate-private, so their
    // expectations are structural (visit_str/visit_string build
    // KeyClass::Map(text); visit_unit builds an empty map).
    use serde_core::de::value::{
        BoolDeserializer, I64Deserializer, StrDeserializer, StringDeserializer, U64Deserializer,
        UnitDeserializer,
    };
    use serde_core::de::value::Error as ValueError;
    type Vd<E> = Result<serde_json::Value, E>;
    let boolean: Vd<_> = serde_core::de::Deserialize::deserialize(BoolDeserializer::<ValueError>::new(true));
    assert_eq!(boolean.unwrap(), serde_json::Value::Bool(true));
    let unsigned: Vd<_> = serde_core::de::Deserialize::deserialize(U64Deserializer::<ValueError>::new(42u64));
    assert_eq!(unsigned.unwrap().as_u64(), Some(42));
    let unsigned_max: Vd<_> = serde_core::de::Deserialize::deserialize(U64Deserializer::<ValueError>::new(u64::MAX));
    assert_eq!(unsigned_max.unwrap().as_u64(), Some(u64::MAX));
    let signed: Vd<_> = serde_core::de::Deserialize::deserialize(I64Deserializer::<ValueError>::new(-7i64));
    assert_eq!(signed.unwrap().as_i64(), Some(-7));
    let unit: Vd<_> = serde_core::de::Deserialize::deserialize(UnitDeserializer::<ValueError>::new());
    assert_eq!(unit.unwrap(), serde_json::Value::Null);
    let borrowed: Vd<_> = serde_core::de::Deserialize::deserialize(StrDeserializer::<ValueError>::new("abc"));
    assert_eq!(borrowed.unwrap().as_str(), Some("abc"));
    let owned: Vd<_> = serde_core::de::Deserialize::deserialize(StringDeserializer::<ValueError>::new("owned text".to_owned()));
    assert_eq!(owned.unwrap().as_str(), Some("owned text"));
    let number_unsigned: serde_json::Number = serde_core::de::Deserialize::deserialize(U64Deserializer::<ValueError>::new(99u64)).unwrap();
    assert_eq!(number_unsigned.as_u64(), Some(99));
    let number_signed: serde_json::Number = serde_core::de::Deserialize::deserialize(I64Deserializer::<ValueError>::new(-99i64)).unwrap();
    assert_eq!(number_signed.as_i64(), Some(-99));
    let unit_map: serde_json::Map<String, serde_json::Value> =
        serde_core::de::Deserialize::deserialize(UnitDeserializer::<ValueError>::new()).unwrap();
    assert!(unit_map.is_empty());
    println!("{}", include_str!("typed_json_coverage.blood"));
}

fn json_cow_snapshots() {
    println!("test \"json Cow constructor and conversion\" {{");
    for (case, input) in ["", "true", "é key"].iter().enumerate() {
        let borrowed = cow_json_original::content_after_new(std::borrow::Cow::Borrowed(*input));
        let owned = cow_json_original::content_after_new(std::borrow::Cow::Owned((*input).to_owned()));
        assert_eq!(borrowed, *input);
        assert_eq!(owned, *input);
        for (variant, ctor) in [("borrowed", "Borrowed"), ("owned", "Owned")] {
            println!("    let de{case}{variant} = value__de__BorrowedCowStrDeserializer__de__new(BaCowStr.{ctor} {{ field0: {input:?} }})");
            println!("    assert baCowStrRead((de{case}{variant}.value).clone()) == {input:?}");
        }
        for variant in ["borrowed", "owned"] {
            let value = if variant == "borrowed" {
                serde_json::Value::from(std::borrow::Cow::Borrowed(*input))
            } else {
                serde_json::Value::from(std::borrow::Cow::Owned((*input).to_owned()))
            };
            let serde_json::Value::String(text) = value else {
                panic!("expected a string Value")
            };
            assert_eq!(text, *input);
            println!("    assert match value__Value_from_16({input:?}) {{ .String {{ field0: x }} => x == {input:?}, _ => false }}");
        }
    }
    println!("}}");
}

fn image_cow_snapshots() {
    println!("test \"image avif set_color copy-on-write type\" {{");
    for color in [image::ExtendedColorType::Rgb8, image::ExtendedColorType::Rgba8] {
        assert_eq!(avif_color_original::set_color_probe(color), 7);
    }
    println!("    let enc = Ext_ravif__Encoder {{ quantizer: 80u8, alpha_quantizer: 80u8, speed: 4u8, premultiplied_alpha: false, color_model: Ext_ravif__ColorModel.RGB, threads: Option<u64>.None, alpha_color_mode: Ext_ravif__AlphaColorMode.UnassociatedDirty, output_depth: Ext_ravif__BitDepth.Eight, exif: Option<BaCowBytes>.None }}");
    println!("    let av = AvifEncoder<u8> {{ inner: 7u8, encoder: enc }}");
    println!("    codecs__avif__encoder__AvifEncoder_W__set_color<u8>(mut av, ExtendedColorType.Rgb8)");
    println!("    assert av.inner == 7u8");
    println!("}}");

    println!("test \"image gif FrameInfo ignores Cow storage\" {{");
    for (case, borrowed) in [(0usize, true), (1, false)] {
        let buffer: &'static [u8] = b"abc";
        let frame = gif::Frame {
            delay: 3,
            dispose: gif::DisposalMethod::Background,
            transparent: None,
            needs_user_input: false,
            top: 2,
            left: 1,
            width: 4,
            height: 5,
            interlaced: false,
            palette: None,
            buffer: if borrowed {
                std::borrow::Cow::Borrowed(buffer)
            } else {
                std::borrow::Cow::Owned(buffer.to_vec())
            },
        };
        let (left, top, width, height, dispose, millis) = gif_frame_original::parts_from_frame(&frame);
        assert_eq!(dispose, gif::DisposalMethod::Background);
        let rendered = byte_vec(buffer);
        println!("    let gf{case} = Ext_gif__Frame {{ delay: {}u16, dispose: Ext_gif__DisposalMethod.Background, transparent: Option<u8>.None, needs_user_input: false, top: {}u16, left: {}u16, width: {}u16, height: {}u16, interlaced: false, palette: Option<Vec<u8>>.None, buffer: BaCowBytes.{} {{ field0: {rendered} }} }}", frame.delay, frame.top, frame.left, frame.width, frame.height, if borrowed { "Borrowed" } else { "Owned" });
        println!("    let fi{case} = codecs__gif__FrameInfo_new_from_frame(gf{case})");
        println!("    assert fi{case}.left == {left} && fi{case}.top == {top} && fi{case}.width == {width} && fi{case}.height == {height}");
        println!("    assert match fi{case}.disposal_method {{ .Background => true, _ => false }}");
        println!("    assert animation__Delay_as_millis(fi{case}.delay) == {millis}");
    }
    println!("}}");
}


fn operator_mir_algorithms() {
    use the_algorithms_rust::ciphers::{tea_decrypt, tea_encrypt};
    use the_algorithms_rust::conversions::int_to_roman;
    use the_algorithms_rust::math::nthprime;

    let bytes = |data: &[u8]| {
        format!(
            "[{}]",
            data.iter()
                .map(|byte| format!("{byte}u8"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    println!("test \"external operator mir algorithms\" {{");
    let key = [
        0x00u8, 0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd,
        0xef, 0xcd, 0xab, 0x89, 0x67, 0x45, 0x23, 0x01,
    ];
    for (case, plain) in [
        vec![0u8; 8],
        (0u8..16).collect::<Vec<_>>(),
        vec![255u8; 16],
    ]
    .iter()
    .enumerate()
    {
        let cipher = tea_encrypt(plain, &key);
        assert_eq!(tea_decrypt(&cipher, &key), *plain);
        println!(
            "    assert tea_encrypt({}, {}) == {}",
            bytes(plain),
            bytes(&key),
            bytes(&cipher)
        );
        println!(
            "    assert tea_decrypt({}, {}) == {}",
            bytes(&cipher),
            bytes(&key),
            bytes(plain)
        );
        let _ = case;
    }
    for number in [1u32, 4, 900, 1990, 3999] {
        let roman = int_to_roman(number).unwrap();
        println!(
            "    assert match (try int_to_roman({number}u32)) {{ .Ok(text) => text == {roman:?}, .Err(_) => false }}"
        );
    }
    for number in [0u32, 4000] {
        println!(
            "    assert match (try int_to_roman({number}u32)) {{ .Ok(_) => false, .Err(_) => true }}"
        );
    }
    for nth in [1u64, 2, 20, 100] {
        println!("    assert nthprime({nth}) == {}u64", nthprime(nth));
    }
    println!("}}\n");
}

fn byte_arrays(cases: &[&[&[u8]]]) -> Vec<String> {
    cases
        .iter()
        .map(|case| {
            let parts = case
                .iter()
                .map(|bytes| {
                    format!(
                        "[{}]",
                        bytes
                            .iter()
                            .map(|byte| format!("{byte}u8"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                })
                .collect::<Vec<_>>();
            format!("[{}]", parts.join(", "))
        })
        .collect()
}

fn main() {
    println!("namespace baport\n");
    match std::env::args().nth(1).as_deref() {
        Some("itertools") => {
            typed_fmt::debug_itertools();
            cons_tuple_projection_snapshots();
            either_or_both();
            typed_kernels::itertools();
            typed_asserts::itertools();
            typed_traits::itertools_constructor_defaults();
            typed_external::itertools();
            typed_missing::itertools();
        }
        Some("itoa") => {
            buffer_sizes("", itoa::Buffer::new());
            integer_digits();
        }
        Some("ryu") => {
            buffer_sizes("buffer__", ryu::Buffer::new());
            floating_digits();
        }
        Some("imageproc-panics") => rect_tryfrom_panic_tests(),
        Some("imageproc") => {
            typed_fmt::imageproc();
            typed_fmt::debug_imageproc();
            canvas_projection_snapshots();
            generic_operator_snapshots();
            typed_floats::imageproc();
            typed_kernels::imageproc();
            println!("test \"BRIEF descriptor metadata\" {{");
            for (case, bits, x, y, score) in [
                (0, vec![0u128], 3u32, 4u32, 0.5f32),
                (1, vec![1, u128::MAX], u32::MAX, 0, -2.25),
            ] {
                let descriptor = imageproc::binary_descriptors::brief::BriefDescriptor {
                    bits: bits.clone(),
                    corner: imageproc::corners::Corner::new(x, y, score),
                };
                let blood_bits = bits
                    .iter()
                    .map(|bits| words(*bits))
                    .collect::<Vec<_>>()
                    .join(", ");
                println!(
                    "    let d{case} = BriefDescriptor {{ bits: [{blood_bits}], corner: Corner {{ x: {x}, y: {y}, score: {score:?} }} }}"
                );
                println!(
                    "    assert binary_descriptors__brief__BriefDescriptor_get_size(d{case}) == {}",
                    imageproc::binary_descriptors::BinaryDescriptor::get_size(&descriptor)
                );
                println!(
                    "    let d{case}position = BriefDescriptor {{ bits: [{blood_bits}], corner: Corner {{ x: {x}, y: {y}, score: {score:?} }} }}"
                );
                let position = imageproc::binary_descriptors::BinaryDescriptor::position(&descriptor);
                println!(
                    "    let p{case} = binary_descriptors__brief__BriefDescriptor_position(d{case}position)"
                );
                println!("    assert p{case}.x == {} && p{case}.y == {}", position.x, position.y);
            }
            println!("}}");
            typed_searches::imageproc();
            typed_traits::imageproc_trait_defaults();
            typed_traits::imageproc_weighted_channel_sum();
            typed_missing::imageproc();
            typed_external::imageproc();
            for (x, y, w, h) in [(0, 0, 1, 1), (-4, 2, 5, 7), (3, -3, 8, 1)] {
                let rect = imageproc::rect::Rect::at(x, y).of_size(w, h);
                println!("test \"rectangle {x} {y}\" {{");
                println!(
                    "    let r = rect__RectPosition_of_size(rect__Rect_at({x}, {y}), {w}, {h})"
                );
                println!(
                    "    assert r.left == {} && r.top == {}",
                    rect.left(),
                    rect.top()
                );
                println!(
                    "    assert r.width == {} && r.height == {}",
                    rect.width(),
                    rect.height()
                );
                println!("}}");
            }
            rect_tryfrom_runtime_tests();
            lookup_tables();
            points();
            forest::constructors();
            forest::operations();
            imageproc_borrow_snapshots();
        }
        Some("image") => {
            typed_merged::image();
            typed_witness::image();
            typed_fmt::forward_image_ico();
            typed_fmt::debug_image_errors();
            typed_fmt::image();
            typed_fmt::debug_image();
            colors();
            pixel_borrows();
            image_dimensions();
            image_private_borrow_snapshots();
            pnm_optional_snapshots();
            pnm_reference_snapshots();
            view_flat_snapshots();
            dynamic_flat_snapshots();
            dynamic_flat_variant_snapshots();
            sample_layout_snapshots();
            subimage_projection_snapshots();
            print_image_clone_witnesses();
            typed_errors::image_errors::compare();
            imagebuffer_clone_from_runtime();
            clone_aggregate_image_runtime();
            clone_aggregate_hdr_runtime();
            typed_traits::image();
            typed_traits::image_direct_generic_blend();
            typed_traits::image_trait_defaults();
            typed_traits::image_generic_mutation();
            animation_nonzero_snapshots();
            image_cow_snapshots();
            typed_floats::image();
            typed_kernels::image();
            typed_searches::image();
            typed_patterns::image();
            typed_external::image();
            typed_missing::image();
            println!("{}", include_str!("typed_image_coverage.blood"));
        }
        Some("regex") => {
            typed_fmt::forward_regex();
            regex_builders();
            byte_search();
            regex_matches();
            regex_debug_text();
            regex_set_matches();
            set_matches_debug();
            regex_capture_names();
            regexset_patterns();
            regex_capture_accessors();
            regex_subcapture_iterator_state();
            regex_static_captures_len();
            regex_splitn_size_hint();
            regex_replacer_ref_forwarding();
            regex_cow_snapshots();
            typed_witness::regex();
        }
        Some("Rust") => {
            typed_merged::rust();
            digests();
            operator_mir_algorithms();
            text_encoding_oracles();
            typed_external::rust();
            typed_missing::rust();
            typed_traits::rust_generic_counting_sort();
            typed_floats::algorithms();
            typed_kernels::algorithms();
            typed_searches::algorithms();
            typed_patterns::algorithms();
            typed_texts::algorithms();
            typed_asserts::algorithms();
            typed_fmt::algorithms();
            typed_fmt::debug_algorithms();
            clone_aggregate_jarvis_runtime();
            winning_lines();
            ordered_searches();
            comparison_results();
            checked_algorithms();
            segments();
            array_results();
            mutable_slice_snapshots();
            mutable_owned_accumulator_results();
            algorithms();
            bit_manipulation();
            matrix_and_strings();
            ordering();
            sets::constructors();
            text_and_bytes();
            typed_vectors::compare();
            schedules();
            float_display_callers();
            text_byte_views();
            rust_borrow_snapshots();
            println!("test \"rounded double to wide int\" {{");
            for x in [
                0.0f64,
                -0.0,
                0.49,
                0.5,
                -0.5,
                1.5,
                -1.5,
                2.5,
                -2.5,
                1e20,
                -1e20,
                1e30,
                -1e30,
                f64::MAX,
                f64::MIN_POSITIVE,
                f64::NAN,
                f64::INFINITY,
                f64::NEG_INFINITY,
            ] {
                let input = format!("f64.from_bits({})", x.to_bits());
                check_words(
                    &format!("double_to_int({input})"),
                    typed_floats::original::double_to_int(x) as u128,
                );
            }
            println!("}}");
            println!("test \"Moore voting const slices\" {{");
            let majority: &[u8] = &[9];
            let other: &[u8] = &[1];
            let third: &[u8] = &[8];
            let tied: &[u8] = &[2];
            let cases: Vec<Vec<&[u8]>> = vec![
                vec![majority, other, majority],
                vec![majority, other, third, other, majority],
                vec![majority, other, tied, other],
                vec![],
            ];
            let rendered = byte_arrays(
                &cases
                    .iter()
                    .map(|case| case.as_slice())
                    .collect::<Vec<_>>(),
            );
            for (index, case) in cases.iter().enumerate() {
                let input = case.as_slice();
                let call = format!("moore_voting_2pass_c({})", rendered[index]);
                match moore_voting_2pass_c(input) {
                    Some(expected) => {
                        let content = expected
                            .iter()
                            .enumerate()
                            .map(|(i, byte)| format!("v[{i}] == {byte}u8"))
                            .collect::<Vec<_>>()
                            .join(" && ");
                        println!(
                            "    assert match {call} {{ .Some(v) => v.len() == {}u64 && {content}, .None => false }}",
                            expected.len()
                        );
                    }
                    None => println!("    assert match {call} {{ .Some(_) => false, .None => true }}"),
                }
            }
            println!("}}");
            kth_factor_slice_get();
            matrix_projection_snapshots();
            matrix_generic_operations();
            cipher_expect_snapshots();
        }
        Some("libm") => {
            typed_merged::libm();
            typed_fmt::debug_libm();
            hex_float_parser();
            integers();
            typed_kernels::libm();
            typed_libm::libm();
            typed_asserts::libm();
            typed_kernels::wide();
            typed_traits::libm_trait_defaults();
        }
        Some("log") => {
            typed_fmt::forward_pad_log();
            typed_fmt::debug_log();
            levels();
            clone_aggregate_log_runtime();
            log_kvs_forwarding();
            typed_missing::log();
            maybe_static_str_snapshots();
            record_snapshots();
        }
        Some("json") => {
            typed_merged::json();
            typed_witness::json();
            typed_witness::json_maps();
            json_cursors();
            json_string_writes();
            json_error_text();
            json_utf8_as_str_oracle();
            json_unit_constant_oracles();
            json_identity_constructor_oracles();
            typed_fmt::json();
            typed_fmt::debug_json();
            json_numbers();
            number_hash_writes();
            typed_errors::json_errors::compare();
            typed_values::compare();
            typed_traits::json();
            typed_traits::json_collect_str();
            typed_traits::json_direct_generic_option_from();
            typed_floats::json();
            typed_kernels::json();
            typed_patterns::json();
            typed_texts::json();
            json_reader_snapshots();
            json_digit_first();
            json_cow_snapshots();
            json_visitor_coverage();
            typed_missing::json();
            for shift in [0, 4] {
                println!("test \"hex table shift {shift}\" {{");
                println!(
                    "    let expected: [i16; 256] = {:?}",
                    build_hex_table(shift)
                );
                println!("    let actual = build_hex_table({shift})");
                println!("    for i in 0u64..256 {{ assert actual[i] == expected[i] }}\n}}");
            }
        }
        _ => panic!("expected a pinned library name"),
    }
}
