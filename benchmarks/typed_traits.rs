use image::metadata::{CicpColorPrimaries, CicpTransferCharacteristics};
use serde_core::Deserializer;
use serde_core::de::{self, Visitor};
use serde_json::{Map, Number, Result, Value};

mod parser {
    use super::{Result, de};
    include!("parser_number.rs");
}

mod goldschmidt_original {
    include!("libm_goldschmidt.rs");
}

include!("encoder_default_trait.rs");
include!("pnm_header_trait.rs");
use encoder_original::{CopiedImageEncoder, MethodSealedToImage};
use pnm_header_original::CopiedHeaderReader;

use image::codecs::pnm::SampleEncoding;
use image::imageops::ColorMap;
use image::io::{DecodedImageAttributes, DecoderPreparedImage, SequenceControl};
use image::{
    ColorType, DynamicImage, ExtendedColorType, GenericImageView, ImageDecoder, ImageEncoder,
    ImageError, ImageResult, Rgba,
};

#[derive(Clone, Copy)]
struct TestView {
    w: u32,
    h: u32,
}

impl GenericImageView for TestView {
    type Pixel = Rgba<u8>;

    fn dimensions(&self) -> (u32, u32) {
        (self.w, self.h)
    }

    fn get_pixel(&self, x: u32, y: u32) -> Self::Pixel {
        let first = x.wrapping_mul(31).wrapping_add(y.wrapping_mul(17)) as u8;
        Rgba([first, x as u8, y as u8, 255])
    }
}


#[derive(Clone, Copy)]
struct MutableImageProbe {
    data: [u8; 16],
    width: u32,
    height: u32,
}

impl MutableImageProbe {
    fn new() -> Self {
        Self {
            data: core::array::from_fn(|i| i as u8 + 1),
            width: 4,
            height: 4,
        }
    }
}

impl GenericImageView for MutableImageProbe {
    type Pixel = image::Luma<u8>;

    fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn get_pixel(&self, x: u32, y: u32) -> Self::Pixel {
        image::Luma([self.data[(y * self.width + x) as usize]])
    }
}

impl image::GenericImage for MutableImageProbe {
    fn put_pixel(&mut self, x: u32, y: u32, pixel: Self::Pixel) {
        self.data[(y * self.width + x) as usize] = pixel.0[0];
    }
}

fn print_mutable_image_probe() {
    println!("@derive(Copy)
pub struct MutableImageProbe {{ data: [u8; 16], width: u32, height: u32 }}");
    println!("impl BaTrait_std_clone_Clone for MutableImageProbe {{");
    println!("    fn clone_from(mut arg0: Self, arg1: Self) -> () {{ arg0 = arg1 }}");
    println!("    fn clone_op(arg0: Self) -> Self {{ arg0 }}");
    println!("}}");
    println!("impl BaTrait_std_clone_Clone for Luma<u8> {{");
    println!("    fn clone_from(mut arg0: Self, arg1: Self) -> () {{ arg0 = arg1 }}");
    println!("    fn clone_op(arg0: Self) -> Self {{ arg0 }}");
    println!("}}");
    println!("impl BaTrait_images_generic_image_GenericImage<Luma<u8>> for MutableImageProbe {{");
    println!("    fn put_pixel(mut arg0: Self, move x: u32, move y: u32, move pixel: Luma<u8>) -> () {{");
    println!("        arg0.data[((y * arg0.width) + x).to_u64()] = pixel.field0[0]
    }}
}}");
    println!("impl BaTrait_images_generic_image_GenericImageView<Luma<u8>> for MutableImageProbe {{");
    println!("    fn pixels(p: Self) -> Pixels<Self> {{ Pixels<MutableImageProbe> {{ image: p, x: 0, y: 0, width: p.width, height: p.height }} }}");
    println!("    fn pixel_CHANNEL_COUNT() -> u8 {{ 1u8 }}");
    println!("    fn dimensions(arg0: Self) -> (u32, u32) {{ (arg0.width, arg0.height) }}");
    println!("    fn width(arg0: Self) -> u32 {{ arg0.width }}");
    println!("    fn height(arg0: Self) -> u32 {{ arg0.height }}");
    println!("    fn get_pixel(arg0: Self, move x: u32, move y: u32) -> Luma<u8> {{ Luma<u8> {{ field0: [arg0.data[((y * arg0.width) + x).to_u64()]] }} }}");
    println!("    fn pixel_invert(mut arg0: Luma<u8>) -> () {{ arg0.field0[0] = 255u8 - arg0.field0[0] }}");
    println!("    fn pixel_blend(mut arg0: Luma<u8>, other: Luma<u8>) -> () {{ arg0.field0[0] = other.field0[0] }}
}}");
}

fn image_from_vec() {
    let constructor = "images__buffer__ImageBuffer_P__std__vec__Vec__P_as_traits__Pixel___Subpixel___from_vec";
    println!("test \"image buffer length and trailing bytes\" {{");
    for (width, height, len) in [(0, 1, 0), (2, 1, 7), (2, 1, 8), (2, 1, 9), (u32::MAX, u32::MAX, 1)] {
        let bytes: Vec<u8> = (0..len).collect();
        let image = image::ImageBuffer::<image::Rgba<u8>, _>::from_vec(width, height, bytes.clone());
        println!("    match {constructor}<u8, Rgba<u8>>({width}u32, {height}u32, {bytes:?}) {{");
        if let Some(image) = image {
            println!("        .Some(img) => {{");
            println!("            assert img.width == {}u32", image.width());
            println!("            assert img.height == {}u32", image.height());
            println!("            assert img.data.len() == {}u64", image.as_raw().len());
            for (i, byte) in image.as_raw().iter().enumerate() {
                println!("            assert img.data[{i}] == {byte}u8");
            }
            println!("        }}, .None => assert false");
        } else {
            println!("        .Some(_) => assert false, .None => assert true");
        }
        println!("    }}");
    }
    println!("}}");
}

pub fn image_generic_mutation() {
    image_from_vec();
    print_mutable_image_probe();
    let initial = MutableImageProbe::new().data;
    let mut probe = MutableImageProbe::new();
    let shared = probe.to_pixel_view().is_none();
    let exclusive = image::GenericImage::to_pixel_view_mut(&mut probe).is_none();
    println!("test \"default pixel views preserve the image\" {{");
    println!("    let p = MutableImageProbe {{ data: {initial:?}, width: 4, height: 4 }}");
    println!("    assert (match to_pixel_view<Luma<u8>, MutableImageProbe>(p) {{ .None => true, .Some(_) => false }}) == {shared}");
    println!("    assert (match to_pixel_view_mut<Luma<u8>, MutableImageProbe>(mut p) {{ .None => true, .Some(_) => false }}) == {exclusive}");
    println!("    assert p.data == {:?}", probe.data);
    println!("}}");
    println!("test \"image generic in-place operations\" {{");
    let unary: [(&str, fn(&mut MutableImageProbe)); 4] = [
        ("invert", |p| image::imageops::invert(p)),
        ("flip_horizontal_in_place", |p| image::imageops::flip_horizontal_in_place(p)),
        ("flip_vertical_in_place", |p| image::imageops::flip_vertical_in_place(p)),
        ("rotate180_in_place", |p| image::imageops::rotate180_in_place(p)),
    ];
    for (name, operation) in unary {
        let mut probe = MutableImageProbe::new();
        operation(&mut probe);
        println!("    let p_{name} = MutableImageProbe {{ data: {initial:?}, width: 4, height: 4 }}");
        println!("    {name}<Luma<u8>, MutableImageProbe>(mut p_{name})");
        println!("    assert p_{name}.data == {:?}", probe.data);
    }
    for (name, x, y) in [("replace", -1i64, 1i64), ("overlay", 1, -1)] {
        let mut bottom = MutableImageProbe::new();
        let mut top = MutableImageProbe::new();
        top.width = 2;
        top.height = 2;
        top.data = core::array::from_fn(|i| 200u8.wrapping_add(i as u8));
        match name {
            "replace" => image::imageops::replace(&mut bottom, &top, x, y),
            _ => image::imageops::overlay(&mut bottom, &top, x, y),
        }
        println!("    let bottom_{name} = MutableImageProbe {{ data: {initial:?}, width: 4, height: 4 }}");
        println!("    let top_{name} = MutableImageProbe {{ data: {:?}, width: 2, height: 2 }}", top.data);
        println!("    {name}<Luma<u8>, MutableImageProbe, MutableImageProbe>(mut bottom_{name}, top_{name}, {x}, {y})");
        println!("    assert bottom_{name}.data == {:?}", bottom.data);
    }
    let mut tiled = MutableImageProbe::new();
    let mut tile = MutableImageProbe::new();
    tile.width = 2;
    tile.height = 2;
    tile.data = core::array::from_fn(|i| 100u8.wrapping_add(i as u8));
    image::imageops::tile(&mut tiled, &tile);
    println!("    let bottom_tile = MutableImageProbe {{ data: {initial:?}, width: 4, height: 4 }}");
    println!("    let top_tile = MutableImageProbe {{ data: {:?}, width: 2, height: 2 }}", tile.data);
    println!("    tile<Luma<u8>, MutableImageProbe, MutableImageProbe>(mut bottom_tile, top_tile)");
    println!("    assert bottom_tile.data == {:?}", tiled.data);
    for (case, source, x, y) in [
        (0, image::math::Rect { x: 0, y: 0, width: 2, height: 2 }, 1u32, 1u32),
        (1, image::math::Rect { x: 1, y: 0, width: 2, height: 2 }, 0, 1),
        (2, image::math::Rect { x: 0, y: 0, width: 3, height: 4 }, 2, 0),
    ] {
        let mut probe = MutableImageProbe::new();
        let expected = image::GenericImage::copy_within(&mut probe, source, x, y);
        println!("    let cp{case} = MutableImageProbe {{ data: {initial:?}, width: 4, height: 4 }}");
        println!(
            "    assert copy_within_2<Luma<u8>, MutableImageProbe>(mut cp{case}, Rect {{ x: {}, y: {}, width: {}, height: {} }}, {x}, {y}) == {expected}",
            source.x, source.y, source.width, source.height
        );
        println!("    assert cp{case}.data == {:?}", probe.data);
    }
    println!("}}");
}


#[derive(Clone, Copy)]
struct TestMap;

impl ColorMap for TestMap {
    type Color = u8;

    fn index_of(&self, color: &Self::Color) -> usize {
        *color as usize
    }

    fn map_color(&self, _color: &mut Self::Color) {}
}

#[derive(Clone, Copy)]
struct TestDecoder {
    reads: u8,
}

impl ImageDecoder for TestDecoder {
    fn prepare_image(&mut self) -> ImageResult<DecoderPreparedImage> {
        Ok(DecoderPreparedImage::new(4, 3, ColorType::L8))
    }

    fn read_image(&mut self, buf: &mut [u8]) -> ImageResult<DecodedImageAttributes> {
        self.reads += 1;
        buf[0] = self.reads;
        if buf[1] == 255 {
            return Err(ImageError::Limits(image::error::LimitErrorKind::DimensionError.into()));
        }
        buf[11] = self.reads;
        Ok(DecodedImageAttributes::default())
    }
}

#[derive(Clone, Copy)]
struct TestEncoder;

impl CopiedImageEncoder for TestEncoder {}

impl ImageEncoder for TestEncoder {
    fn write_image(
        self,
        _buf: &[u8],
        _width: u32,
        _height: u32,
        _color_type: ExtendedColorType,
    ) -> ImageResult<()> {
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct HeaderValues {
    values: [u32; 3],
    at: u32,
    fail_at: u32,
}

// HeaderValues supplies numeric fields without an underlying byte stream.
// Fail immediately if the generated code dispatches to another reader.
const UNUSED_HEADER_READS: &str = r#"    fn read_arbitrary_header(mut arg0: Self) -> std.Result<ArbitraryHeader, ImageError> { assert false }
    fn read_graymap_header(mut arg0: Self, move encoding: SampleEncoding) -> std.Result<GraymapHeader, ImageError> { assert false }
    fn read_magic_constant(mut arg0: Self) -> std.Result<[u8; 2], ImageError> { assert false }
    fn read_next_line(mut arg0: Self) -> std.Result<str, ImageError> { assert false }
    fn read_pixmap_header(mut arg0: Self, move encoding: SampleEncoding) -> std.Result<PixmapHeader, ImageError> { assert false }"#;

impl CopiedHeaderReader for HeaderValues {
    fn read_next_u32(&mut self) -> ImageResult<u32> {
        if self.at == self.fail_at {
            Err(ImageError::IoError(
                std::io::ErrorKind::UnexpectedEof.into(),
            ))
        } else {
            let value = self.values[self.at as usize];
            self.at += 1;
            Ok(value)
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct ConstructorIter {
    values: [i32; 4],
    at: usize,
}

impl Iterator for ConstructorIter {
    type Item = i32;

    fn next(&mut self) -> Option<Self::Item> {
        let value = *self.values.get(self.at)?;
        self.at += 1;
        Some(value)
    }
}

#[derive(Clone, Copy, Debug)]
struct OptionIter {
    values: [Option<i32>; 4],
    at: usize,
}

impl Iterator for OptionIter {
    type Item = Option<i32>;

    fn next(&mut self) -> Option<Self::Item> {
        let value = *self.values.get(self.at)?;
        self.at += 1;
        Some(value)
    }
}

#[derive(Clone, Copy, Debug)]
struct ResultIter {
    values: [std::result::Result<i32, bool>; 4],
    at: usize,
}

impl Iterator for ResultIter {
    type Item = std::result::Result<i32, bool>;

    fn next(&mut self) -> Option<Self::Item> {
        let value = *self.values.get(self.at)?;
        self.at += 1;
        Some(value)
    }
}

#[derive(Clone, Copy, Debug)]
struct PairIter {
    values: [(i32, i32); 2],
    at: usize,
}

impl Iterator for PairIter {
    type Item = (i32, i32);

    fn next(&mut self) -> Option<Self::Item> {
        let value = *self.values.get(self.at)?;
        self.at += 1;
        Some(value)
    }
}

#[derive(Clone, Copy, Debug)]
struct TestBuildHasher {
    seed: u64,
}

#[derive(Clone, Copy, Debug, Default)]
struct TestHasher {
    seed: u64,
    written: u64,
}

impl std::hash::Hasher for TestHasher {
    fn finish(&self) -> u64 {
        self.seed ^ self.written
    }

    fn write(&mut self, bytes: &[u8]) {
        self.written = self
            .written
            .wrapping_mul(31)
            .wrapping_add(bytes.len() as u64);
    }
}

impl std::hash::BuildHasher for TestBuildHasher {
    type Hasher = TestHasher;

    fn build_hasher(&self) -> Self::Hasher {
        TestHasher {
            seed: self.seed,
            written: 0,
        }
    }
}

fn debug_has<T: std::fmt::Debug>(value: &T, needle: &str) {
    let rendered = format!("{value:?}");
    assert!(rendered.contains(needle), "{rendered} missing {needle}");
}

#[derive(Clone, Copy)]
struct TestCanvas {
    w: u32,
    h: u32,
}

impl imageproc::drawing::Canvas for TestCanvas {
    type Pixel = imageproc::image::Luma<u8>;

    fn dimensions(&self) -> (u32, u32) {
        (self.w, self.h)
    }

    fn get_pixel(&self, _x: u32, _y: u32) -> Self::Pixel {
        unimplemented!()
    }

    fn draw_pixel(&mut self, _x: u32, _y: u32, _color: Self::Pixel) {}
}

pub fn itertools_constructor_defaults() {
    use itertools::Itertools;

    println!("@derive(Copy)\npub struct TestIter {{ values: [i32; 4], at: u32 }}");
    println!("@derive(Copy)\npub struct ResultTestIter {{ values: [i32; 4], at: u32 }}");
    println!("@derive(Copy)\npub struct OptionTestIter {{ values: [i32; 4], at: u32 }}");
    println!("@derive(Copy)\npub struct PairTestIter {{ values: [i32; 4], at: u32 }}");
    println!("@derive(Copy)\npub struct TestClosure {{ add: i32 }}");
    println!("@derive(Copy)\npub struct TestHasher {{ seed: u64 }}");
    println!("impl BaTrait_Itertools<i32> for TestIter {{  }}");
    println!("impl BaTrait_Itertools<std.Result<i32, bool>> for ResultTestIter {{  }}");
    println!("impl BaTrait_Itertools<Option<i32>> for OptionTestIter {{  }}");
    println!("impl BaTrait_Itertools<(i32, i32)> for PairTestIter {{  }}");
    println!("impl BaTrait_tuple_impl_HomogeneousTuple for (i32, i32) {{  }}");
    println!(
        "impl BaTrait_tuple_impl_TupleCollect<i32, [Option<i32>; 1]> for (i32, i32) {{ fn buffer_default() -> [Option<i32>; 1] {{ [Option<i32>.None] }} fn buffer_len(arg0: [Option<i32>; 1]) -> u64 {{ if arg0[0].is_some() {{ 1u64 }} else {{ 0u64 }} }} fn left_shift_push(mut arg0: Self, move item: i32) {{ arg0 = (arg0.1, item) }} fn num_items() -> u64 {{ 2u64 }} }}"
    );
    println!("impl BaTrait_std_hash_BuildHasher<u8> for TestHasher {{  }}");
    println!("test \"itertools constructor default methods\" {{");
    for (case, (values, add, seed)) in [([1, 2, 3, 4], 3, 9u64), ([5, -2, 0, 8], 4, 11)]
        .into_iter()
        .enumerate()
    {
        let input = ConstructorIter { values, at: 0 };
        let rendered_values = format!("{values:?}");

        let mut batched = input.batching(move |it| it.next().map(|x| x + add));
        debug_has(&batched, &rendered_values);
        assert_eq!(batched.next(), Some(values[0] + add));

        let mut filtered = ResultIter {
            values: [Ok(values[0]), Err(false), Ok(values[2]), Ok(values[3])],
            at: 0,
        }
        .filter_ok(move |x: &i32| (x + add) % 2 == 0);
        debug_has(&filtered, "Err(false)");
        let expected_filter = if (values[0] + add) % 2 == 0 {
            Some(Ok(values[0]))
        } else {
            Some(Err(false))
        };
        assert_eq!(filtered.next(), expected_filter);

        let mut mapped = ResultIter {
            values: [Ok(values[0]), Err(false), Ok(values[2]), Ok(values[3])],
            at: 0,
        }
        .filter_map_ok(move |x| (x + add >= 0).then_some(x + add));
        debug_has(&mapped, "Err(false)");
        let expected_map = if values[0] + add >= 0 {
            Some(Ok(values[0] + add))
        } else {
            Some(Err(false))
        };
        assert_eq!(mapped.next(), expected_map);

        let mut taken = input.take_while_inclusive(move |x| (x + add) % 2 == 0);
        debug_has(&taken, &rendered_values);
        debug_has(&taken, "done: false");
        assert_eq!(taken.next(), Some(values[0]));
        let expected_take = ((values[0] + add) % 2 == 0).then_some(values[1]);
        assert_eq!(taken.next(), expected_take);

        let mut windows = input.tuple_windows::<(i32, i32)>();
        debug_has(&windows, &rendered_values);
        debug_has(&windows, "last: None");
        assert_eq!(windows.next(), Some((values[0], values[1])));

        let mut some = OptionIter {
            values: [Some(values[0]), Some(values[1]), None, Some(values[3])],
            at: 0,
        }
        .while_some();
        debug_has(&some, "Some");
        assert_eq!(some.next(), Some(values[0]));

        let grouping = PairIter {
            values: [(values[0], values[1]), (values[2], values[3])],
            at: 0,
        }
        .into_grouping_map_with_hasher(TestBuildHasher { seed });
        debug_has(&grouping, &format!("seed: {seed}"));

        println!(
            "    let it{case} = TestIter {{ values: [{}, {}, {}, {}], at: 0 }}",
            values[0], values[1], values[2], values[3]
        );
        println!(
            "    let itr{case} = ResultTestIter {{ values: [{}, {}, {}, {}], at: 0 }}",
            values[0], values[1], values[2], values[3]
        );
        println!(
            "    let ito{case} = OptionTestIter {{ values: [{}, {}, {}, {}], at: 0 }}",
            values[0], values[1], values[2], values[3]
        );
        println!(
            "    let itp{case} = PairTestIter {{ values: [{}, {}, {}, {}], at: 0 }}",
            values[0], values[1], values[2], values[3]
        );
        println!("    let f{case} = TestClosure {{ add: {add} }}");
        println!("    let h{case} = TestHasher {{ seed: {seed} }}");
        for (name, call) in [
            (
                "batching",
                format!("batching_2<i32, TestIter, i32, TestClosure>(it{case}, f{case})"),
            ),
            (
                "filter_ok",
                format!("filter_ok_2<std.Result<i32, bool>, ResultTestIter, TestClosure, i32, bool>(itr{case}, f{case})"),
            ),
            (
                "filter_map_ok",
                format!(
                    "filter_map_ok_2<std.Result<i32, bool>, ResultTestIter, TestClosure, i32, i32, bool>(itr{case}, f{case})"
                ),
            ),
            (
                "take_while_inclusive",
                format!("take_while_inclusive<i32, TestIter, TestClosure>(it{case}, f{case})"),
            ),
        ] {
            println!("    let {name}{case} = {call}");
            println!(
                "    assert {name}{case}.iter.values[0] == {} && {name}{case}.iter.values[3] == {} && {name}{case}.iter.at == 0",
                values[0], values[3]
            );
            if name != "take_while_inclusive" {
                println!("    assert {name}{case}.f.add == {add}");
            } else {
                println!("    assert {name}{case}.predicate.add == {add} && !{name}{case}.done");
            }
        }
        println!("    let tw{case} = tuple_windows_2<(i32, i32), PairTestIter, (i32, i32)>(itp{case})");
        println!(
            "    assert tw{case}.iter.values[0] == {} && tw{case}.iter.at == 0 && tw{case}.last.is_none()",
            values[0]
        );
        println!("    let ws{case} = while_some_2<Option<i32>, OptionTestIter, i32>(ito{case})");
        println!(
            "    assert ws{case}.iter.values[0] == {} && ws{case}.iter.at == 0",
            values[0]
        );
        println!(
            "    let gm{case} = into_grouping_map_with_hasher<(i32, i32), PairTestIter, i32, i32, TestHasher>(itp{case}, h{case})"
        );
        println!(
            "    assert gm{case}.iter.values[0] == {} && gm{case}.iter.at == 0 && gm{case}.hash_builder.seed == {seed}",
            values[0]
        );
    }
    println!("}}");
}

pub fn imageproc_trait_defaults() {
    use imageproc::drawing::Canvas;

    println!("@derive(Copy)\npub struct TestCanvas {{ w: u32, h: u32 }}");
    println!("fn test_canvas_dimensions(this: TestCanvas) -> (u32, u32) {{ (this.w, this.h) }}");
    println!("impl BaTrait_drawing_canvas_Canvas<u8> for TestCanvas {{");
    // TestCanvas::get_pixel in the dimension-only Rust fixture always panics.
    println!("    fn get_pixel(arg0: Self, move x: u32, move y: u32) -> u8 {{ assert false }}");
    println!("    fn dimensions(this: Self) -> (u32, u32) {{ test_canvas_dimensions(this) }}");
    println!("    fn width(this: Self) -> u32 {{ this.w }}");
    println!("    fn height(this: Self) -> u32 {{ this.h }}");
    println!(
        "    fn draw_pixel(mut this: Self, move x: u32, move y: u32, move pixel: u8) -> () {{ () }}\n}}"
    );
    println!("test \"canvas default methods\" {{");
    for (case, (w, h)) in [(7, 5), (0, 4), (3, 0)].into_iter().enumerate() {
        let canvas = TestCanvas { w, h };
        println!("    let c{case} = TestCanvas {{ w: {w}, h: {h} }}");
        println!(
            "    assert width<u8, TestCanvas>(c{case}) == {} && height<u8, TestCanvas>(c{case}) == {}",
            canvas.width(),
            canvas.height()
        );
    }
    println!("}}");
}

pub fn libm_trait_defaults() {
    use libm::support::{CastFrom, DInt, Float};

    for (float, int, signed, sigbits, onebits, negzerobits, expmask) in [
        ("f32", "u32", "i32", 23, "0x3f80_0000", "0x8000_0000", "0x7f80_0000"),
        (
            "f64",
            "u64",
            "i64",
            52,
            "0x3ff0_0000_0000_0000",
            "0x8000_0000_0000_0000",
            "0x7ff0_0000_0000_0000",
        ),
    ] {
        // Exercise the generic normalization path even on targets where
        // only f64 has a separate specialized body.
        let params = format!("<{int}, {signed}, {float}>");
        let norm = "math__fma__Norm_F__";
        println!("test \"libm normalization {float}\" {{");
        for (name, raw, zero, special) in [
            ("unit", onebits, false, false),
            ("negative_zero", negzerobits, true, true),
            ("infinity", expmask, false, true),
            ("subnormal", "1", false, false),
        ] {
            println!("    let {name} = {norm}from_float{params}({float}.from_bits({raw}{int}))");
            println!("    assert {norm}is_zero{params}({name}.clone()) == {zero}");
            println!("    assert {norm}is_zero_nan_inf{params}({name}.clone()) == {special}");
            if float == "f64" {
                println!("    let concrete_{name} = {norm}from_float__f64(f64.from_bits({raw}u64))");
                println!("    assert concrete_{name}.m == {name}.m");
                println!("    assert concrete_{name}.e == {name}.e");
                println!("    assert concrete_{name}.neg == {name}.neg");
                println!("    assert {norm}is_zero__f64(concrete_{name}.clone()) == {zero}");
                println!("    assert {norm}is_zero_nan_inf__f64(concrete_{name}.clone()) == {special}");
            }
        }
        println!("    assert unit.m == {}{int}", 1u64 << (sigbits + 1));
        println!("    assert unit.e == -{}", sigbits + 1);
        println!("    assert negative_zero.neg");
        println!("}}");
    }
    println!("impl BaTrait_math_support_int_traits_CastInto<u32> for u16 {{");
    println!("    fn cast_T(move arg0: Self) -> u32 {{ arg0.to_u32() }}");
    println!("    fn cast_lossy_T(move arg0: Self) -> u32 {{ arg0.to_u32() }}");
    println!("}}");
    println!("impl BaTrait_math_support_int_traits_CastInto<u8> for u32 {{");
    println!("    fn cast_T(move arg0: Self) -> u8 {{ arg0.to_u8() }}");
    println!("    fn cast_lossy_T(move arg0: Self) -> u8 {{ arg0.to_u8() }}");
    println!("}}");
    println!("impl BaTrait_core_convert_From<u8> for u32 {{");
    println!("    fn from_T(move x: u8) -> u32 {{ x.to_u32() }}");
    println!("}}");
    for int in ["u32", "u64"] {
        println!("impl BaTrait_core_fmt_Display for {int} {{  }}");
    }
    println!("test \"libm direct generic square roots\" {{");
    for x in [0.0f32, -0.0, f32::from_bits(1), 2.0, 4.0, f32::MAX, f32::INFINITY] {
        let bits = x.to_bits();
        let expected = libm::sqrtf(x).to_bits();
        let params = "<u32, u32, u32, i32, f32>";
        println!("    assert sqrt{params}(f32.from_bits({bits})).to_bits() == {expected}");
        println!("    assert sqrt_round{params}(f32.from_bits({bits}), Round.Nearest).val.to_bits() == {expected}");
        println!("    assert sqrt_round__f32(f32.from_bits({bits}), Round.Nearest).val.to_bits() == {expected}");
    }
    for x in [0.0f64, -0.0, f64::from_bits(1), 2.0, 4.0, f64::MAX, f64::INFINITY] {
        let bits = x.to_bits();
        let expected = libm::sqrt(x).to_bits();
        let params = "<u32, u32, u64, i64, f64>";
        println!("    assert sqrt{params}(f64.from_bits({bits})).to_bits() == {expected}");
        println!("    assert sqrt_round{params}(f64.from_bits({bits}), Round.Nearest).val.to_bits() == {expected}");
        println!("    assert sqrt_round__f64(f64.from_bits({bits}), Round.Nearest).val.to_bits() == {expected}");
    }
    println!("}}");
    println!("test \"libm float trait default methods\" {{");
    for bits in [
        0u32,
        0x8000_0000,
        0x3f80_0000,
        0xbf80_0000,
        0x7fc0_0000,
        0x7fc0_0001,
    ] {
        let x = f32::from_bits(bits);
        println!(
            "    assert is_sign_positive<u32, i32, f32>(f32.from_bits({bits})) == {}",
            Float::is_sign_positive(x)
        );
    }
    for bits in [
        0u64,
        0x8000_0000_0000_0000,
        0x3ff0_0000_0000_0000,
        0xbff0_0000_0000_0000,
        0x7ff8_0000_0000_0000,
    ] {
        let x = f64::from_bits(bits);
        println!(
            "    assert is_sign_positive<u64, i64, f64>(f64.from_bits({bits})) == {}",
            Float::is_sign_positive(x)
        );
    }
    for (left, right) in [
        (0x3f80_0000u32, 0x3f80_0000u32),
        (0x3f80_0000, 0xbf80_0000),
        (0, 0x8000_0000),
        (0x7fc0_0000, 0x7fc0_0000),
        (0x7fc0_0000, 0x7fc0_0001),
    ] {
        let x = f32::from_bits(left);
        let y = f32::from_bits(right);
        println!(
            "    assert eq_repr<u32, i32, f32>(f32.from_bits({left}), f32.from_bits({right})) == {}",
            Float::eq_repr(x, y)
        );
    }
    for (left, right) in [
        (0x3ff0_0000_0000_0000u64, 0x3ff0_0000_0000_0000u64),
        (0, 0x8000_0000_0000_0000),
        (0x7ff8_0000_0000_0000, 0x7ff8_0000_0000_0001),
    ] {
        let x = f64::from_bits(left);
        let y = f64::from_bits(right);
        println!(
            "    assert eq_repr<u64, i64, f64>(f64.from_bits({left}), f64.from_bits({right})) == {}",
            Float::eq_repr(x, y)
        );
    }
    for bits in [
        0u32,
        1,
        0x007f_ffff,
        0x0080_0000,
        0x3f80_0000,
        0xbf80_0000,
        0x7fc0_0000,
    ] {
        let x = f32::from_bits(bits);
        println!(
            "    assert biteq<u32, i32, f32>(f32.from_bits({bits}), f32.from_bits({bits})) == {}",
            Float::biteq(x, x)
        );
        println!(
            "    assert frac<u32, i32, f32>(f32.from_bits({bits})) == {}u32",
            Float::frac(x)
        );
        println!(
            "    assert is_subnormal<u32, i32, f32>(f32.from_bits({bits})) == {}",
            Float::is_subnormal(x)
        );
        println!(
            "    assert signum<u32, i32, f32>(f32.from_bits({bits})).to_bits() == {}",
            Float::signum(x).to_bits()
        );
        println!(
            "    assert to_bits_signed<u32, i32, f32>(f32.from_bits({bits})) == {}i32",
            Float::to_bits_signed(x)
        );
    }
    for bits in [
        0u64,
        1,
        0x000f_ffff_ffff_ffff,
        0x0010_0000_0000_0000,
        0x3ff0_0000_0000_0000,
        0xbff0_0000_0000_0000,
        0x7ff8_0000_0000_0000,
    ] {
        let x = f64::from_bits(bits);
        println!(
            "    assert biteq<u64, i64, f64>(f64.from_bits({bits}), f64.from_bits({bits})) == {}",
            Float::biteq(x, x)
        );
        println!(
            "    assert frac<u64, i64, f64>(f64.from_bits({bits})) == {}u64",
            Float::frac(x)
        );
        println!(
            "    assert is_subnormal<u64, i64, f64>(f64.from_bits({bits})) == {}",
            Float::is_subnormal(x)
        );
        println!(
            "    assert signum<u64, i64, f64>(f64.from_bits({bits})).to_bits() == {}",
            Float::signum(x).to_bits()
        );
        println!(
            "    assert to_bits_signed<u64, i64, f64>(f64.from_bits({bits})) == {}i64",
            Float::to_bits_signed(x)
        );
    }
    println!("}}");
    println!("test \"libm direct float generic bodies\" {{");
    for bits in [
        0u32,
        0x8000_0000,
        1,
        0x007f_ffff,
        0x0080_0000,
        0x3f80_0000,
        0xbf80_0000,
        0x7f7f_ffff,
        0x7f80_0000,
        0xff80_0000,
        0x7fc0_0001,
    ] {
        let x = f32::from_bits(bits);
        println!(
            "    assert ex<u32, i32, f32>(f32.from_bits({bits})) == {}",
            Float::ex(x)
        );
    }
    for bits in [
        0u64,
        0x8000_0000_0000_0000,
        1,
        0x000f_ffff_ffff_ffff,
        0x0010_0000_0000_0000,
        0x3ff0_0000_0000_0000,
        0xbff0_0000_0000_0000,
        0x7fef_ffff_ffff_ffff,
        0x7ff0_0000_0000_0000,
        0xfff0_0000_0000_0000,
        0x7ff8_0000_0000_0001,
    ] {
        let x = f64::from_bits(bits);
        println!(
            "    assert ex<u64, i64, f64>(f64.from_bits({bits})) == {}",
            Float::ex(x)
        );
    }
    for (negative, exponent, significand) in [
        (false, 0, 0),
        (true, 0, 1),
        (false, 127, 0x0040_0000),
        (true, 255, 0x007f_ffff),
        (false, 300, 0xffff_ffff),
    ] {
        let expected = <f32 as Float>::from_parts(negative, exponent, significand).to_bits();
        println!(
            "    assert from_parts<u32, i32, f32>({negative}, {exponent}u32, {significand}u32).to_bits() == {expected}"
        );
    }
    for (negative, exponent, significand) in [
        (false, 0, 0),
        (true, 0, 1),
        (false, 1023, 0x0008_0000_0000_0000),
        (true, 2047, 0x000f_ffff_ffff_ffff),
        (false, 4095, 0xffff_ffff_ffff_ffff),
    ] {
        let expected = <f64 as Float>::from_parts(negative, exponent, significand).to_bits();
        println!(
            "    assert from_parts<u64, i64, f64>({negative}, {exponent}u32, {significand}u64).to_bits() == {expected}"
        );
    }
    for (x, y) in [
        (0x3f80_0000u32, 0x3f80_0000u32),
        (0x4049_0fdb, 0x3fc9_0fdb),
        (0xbf80_0000, 0x4049_0fdb),
        (0x0000_0001, 0x3f80_0000),
        (0x7f80_0000, 0x3f80_0000),
        (0x3f80_0000, 0x0000_0000),
        (0x7fc0_0001, 0x3f80_0000),
    ] {
        let (x, y) = (f32::from_bits(x), f32::from_bits(y));
        let expected = libm::fmodf(x, y).to_bits();
        println!(
            "    assert fmod<u32, i32, f32>(f32.from_bits({}), f32.from_bits({})).to_bits() == {expected}",
            x.to_bits(),
            y.to_bits()
        );
    }
    for (x, y) in [
        (0x3ff0_0000_0000_0000u64, 0x3ff0_0000_0000_0000u64),
        (0x4009_21fb_5444_2d18, 0x3ff9_21fb_5444_2d18),
        (0xbff0_0000_0000_0000, 0x4009_21fb_5444_2d18),
        (0x0000_0000_0000_0001, 0x3ff0_0000_0000_0000),
        (0x7ff0_0000_0000_0000, 0x3ff0_0000_0000_0000),
        (0x3ff0_0000_0000_0000, 0x0000_0000_0000_0000),
        (0x7ff8_0000_0000_0001, 0x3ff0_0000_0000_0000),
    ] {
        let (x, y) = (f64::from_bits(x), f64::from_bits(y));
        let expected = libm::fmod(x, y).to_bits();
        println!(
            "    assert fmod<u64, i64, f64>(f64.from_bits({}), f64.from_bits({})).to_bits() == {expected}",
            x.to_bits(),
            y.to_bits()
        );
    }
    println!("}}");
    println!("test \"libm direct rounding generic bodies\" {{");
    for bits in [
        0u32,
        0x8000_0000,
        0x3e88_0000,
        0xbe88_0000,
        0x3f00_0000,
        0xbf00_0000,
        0x3fc0_0000,
        0xbfc0_0000,
        0x4023_3333,
        0xc023_3333,
        0x4b00_0000,
        0x7f80_0000,
    ] {
        let x = f32::from_bits(bits);
        let rint = libm::rintf(x).to_bits();
        let even = libm::roundevenf(x).to_bits();
        println!("    let rr32_{bits} = rint_round<u32, i32, f32>(f32.from_bits({bits}), Round.Nearest)");
        println!("    assert rr32_{bits}.val.to_bits() == {rint} && rr32_{bits}.status.field0 == 0u8");
        println!(
            "    assert roundeven_impl<u32, i32, f32>(f32.from_bits({bits})).to_bits() == {even}"
        );
    }
    for bits in [
        0u64,
        0x8000_0000_0000_0000,
        0x3fb1_0000_0000_0000,
        0xbfb1_0000_0000_0000,
        0x3fe0_0000_0000_0000,
        0xbfe0_0000_0000_0000,
        0x3ff8_0000_0000_0000,
        0xbff8_0000_0000_0000,
        0x4004_6666_6666_6666,
        0xc004_6666_6666_6666,
        0x4300_0000_0000_0000,
        0x7ff0_0000_0000_0000,
    ] {
        let x = f64::from_bits(bits);
        let rint = libm::rint(x).to_bits();
        let even = libm::roundeven(x).to_bits();
        println!("    let rr64_{bits} = rint_round<u64, i64, f64>(f64.from_bits({bits}), Round.Nearest)");
        println!("    assert rr64_{bits}.val.to_bits() == {rint} && rr64_{bits}.status.field0 == 0u8");
        println!(
            "    assert roundeven_impl<u64, i64, f64>(f64.from_bits({bits})).to_bits() == {even}"
        );
    }
    println!("}}");
    println!("test \"libm hex constructors and goldschmidt\" {{");
    for text in ["0x1p0", "-0x1.8p+1", "0x1.fffffep127", "0x1p-149"] {
        println!(
            "    assert hf32(\"{text}\").to_bits() == {}",
            libm::support::hf32(text).to_bits()
        );
    }
    for text in ["0x1p0", "-0x1.8p+1", "0x1.fffffffffffffp1023", "0x1p-1074"] {
        println!(
            "    assert hf64(\"{text}\").to_bits() == {}",
            libm::support::hf64(text).to_bits()
        );
    }
    for (case, (r, s, count, final_set)) in [
        (0, (100_000u32, 200_000u32, 2, true)),
        (1, (1, 1, 1, false)),
        (2, (u32::MAX, 0x8000_0000, 3, true)),
        (3, (0x4000_0000, 0x2000_0000, 0, true)),
        (4, (0x1234_5678, 0x7654_3210, 4, false)),
    ] {
        let expected = goldschmidt_original::goldschmidt::<f32, u32>(r, s, count, final_set);
        println!(
            "    let gs{case} = goldschmidt<f32, u64, u32, i32, u32>({r}u32, {s}u32, {count}u32, {final_set})"
        );
        println!("    assert gs{case}.0 == {}u32 && gs{case}.1 == {}u32", expected.0, expected.1);
    }
    println!("}}");
    println!("test \"libm cast from generic\" {{");
    for (case, value) in [(0, 0u16), (1, 1), (2, 257), (3, u16::MAX)] {
        let expected = <u32 as CastFrom<u16>>::cast_from(value);
        println!("    assert T_cast_from<u32, u16>(move {value}) == {expected}u32");
    }
    for (case, value) in [(0, 0u32), (1, 255), (2, 256), (3, 0x1234_5678), (4, u32::MAX)] {
        let expected = <u8 as CastFrom<u32>>::cast_from_lossy(value);
        println!("    assert T_cast_from_lossy<u8, u32>(move {value}) == {expected}u8");
    }
    println!("}}");
    println!("test \"libm integer lo_hi default\" {{");
    for x in [0u32, 1, 0xaabb_ccdd, u32::MAX] {
        let (lo, hi) = DInt::lo_hi(x);
        println!("    assert lo_hi<u16, u32>({x}) == ({lo}, {hi})");
    }
    for x in [0u64, 1, 0xaaaa_aaaa_aaaa_aaaa, u64::MAX] {
        let (lo, hi) = DInt::lo_hi(x);
        println!("    assert lo_hi<u32, u64>({x}) == ({lo}, {hi})");
    }
    println!("}}");
}

pub fn image_trait_defaults() {
    println!("@derive(Copy)\npub struct TestView {{ w: u32, h: u32 }}");
    println!("fn test_view_dimensions(this: TestView) -> (u32, u32) {{ (this.w, this.h) }}");
    println!("fn test_view_pixel(this: TestView, x: u32, y: u32) -> Rgba<u8> {{");
    println!("    Rgba<u8> {{ field0: [(x * 31u32 + y * 17u32).to_u8(), x.to_u8(), y.to_u8(), 255u8] }}");
    println!("}}");
    println!("fn rgba_blend_channel(bg: u8, fg: u8, bg_alpha: f32, fg_alpha: f32, alpha: f32) -> u8 {{");
    println!("    let out = (((fg.to_f32() / 255.0f32) * fg_alpha) + (((bg.to_f32() / 255.0f32) * bg_alpha) * (1.0f32 - fg_alpha))) / alpha");
    println!("    ((out * 255.0f32) + 0.5f32).to_u8()");
    println!("}}");
    println!("impl BaTrait_images_generic_image_GenericImageView<Rgba<u8>> for TestView {{");
    println!("    fn pixels(p: Self) -> Pixels<Self> {{ Pixels<TestView> {{ image: p, x: 0, y: 0, width: p.w, height: p.h }} }}");
    println!("    fn pixel_CHANNEL_COUNT() -> u8 {{ 4u8 }}");
    println!("    fn dimensions(this: Self) -> (u32, u32) {{ test_view_dimensions(this) }}");
    println!("    fn width(this: Self) -> u32 {{ this.w }}");
    println!("    fn height(this: Self) -> u32 {{ this.h }}");
    println!("    fn get_pixel(this: Self, move x: u32, move y: u32) -> Rgba<u8> {{ test_view_pixel(this, x, y) }}");
    println!("    fn pixel_invert(mut pixel: Rgba<u8>) -> () {{");
    println!("        pixel.field0[0] = 255u8 - pixel.field0[0]");
    println!("        pixel.field0[1] = 255u8 - pixel.field0[1]");
    println!("        pixel.field0[2] = 255u8 - pixel.field0[2]");
    println!("    }}");
    println!("    fn pixel_blend(mut bottom: Rgba<u8>, top: Rgba<u8>) -> () {{");
    println!("        if top.field0[3] == 0u8 {{");
    println!("        }} else if top.field0[3] == 255u8 {{");
    println!("            bottom = top");
    println!("        }} else {{");
    println!("            let bg_alpha = bottom.field0[3].to_f32() / 255.0f32");
    println!("            let fg_alpha = top.field0[3].to_f32() / 255.0f32");
    println!("            let alpha = (bg_alpha + fg_alpha) - (bg_alpha * fg_alpha)");
    println!("            bottom.field0[0] = rgba_blend_channel(bottom.field0[0], top.field0[0], bg_alpha, fg_alpha, alpha)");
    println!("            bottom.field0[1] = rgba_blend_channel(bottom.field0[1], top.field0[1], bg_alpha, fg_alpha, alpha)");
    println!("            bottom.field0[2] = rgba_blend_channel(bottom.field0[2], top.field0[2], bg_alpha, fg_alpha, alpha)");
    println!("            bottom.field0[3] = ((alpha * 255.0f32) + 0.5f32).to_u8()");
    println!("        }}");
    println!("    }}\n}}");
    println!("test \"generic image view default methods\" {{");
    for (case, (w, h)) in [(7, 5), (1, 1), (0, 4), (3, 0)].into_iter().enumerate() {
        let view = TestView { w, h };
        println!("    let v{case} = TestView {{ w: {w}, h: {h} }}");
        println!(
            "    assert width<Rgba<u8>, TestView>(v{case}) == {} && height<Rgba<u8>, TestView>(v{case}) == {}",
            view.width(),
            view.height()
        );
        for (x, y) in [
            (0, 0),
            (w.saturating_sub(1), h.saturating_sub(1)),
            (w, 0),
            (0, h),
        ] {
            println!(
                "    assert in_bounds<Rgba<u8>, TestView>(v{case}, {x}, {y}) == {}",
                view.in_bounds(x, y)
            );
        }
        for (x, y) in [
            (0.0, 0.0),
            (0.5, 0.5),
            (0.375, 0.75),
            (1.0, 1.0),
            (6.0, 4.0),
            (-0.25, 0.0),
        ] {
            for (method, result) in [
                ("interpolate_bilinear", image::imageops::interpolate_bilinear(&view, x, y)),
                ("sample_bilinear", image::imageops::sample_bilinear(&view, x, y)),
            ] {
                let call = format!("{method}<u8, Rgba<u8>, TestView>(v{case}, {x:?}f32, {y:?}f32)");
                if let Some(pixel) = result {
                    println!("    assert match {call} {{ .Some(p) => p.field0 == {:?}, .None => false }}", pixel.0);
                } else {
                    println!("    assert {call}.is_none()");
                }
            }
        }
    }
    for (case, (w, h)) in [(2u32, 2u32), (0, 4), (3, 0)].into_iter().enumerate() {
        let view = TestView { w, h };
        let mut iterator = view.pixels();
        println!("    let pv{case} = TestView {{ w: {w}, h: {h} }}");
        println!("    let pi{case} = pixels<Rgba<u8>, TestView>(pv{case})");
        for _step in 0..=usize::try_from(w * h + 1).unwrap() {
            let expected = iterator.next();
            let call = format!(
                "images__generic_image__Pixels_____I__next<Rgba<u8>, TestView>(mut pi{case})"
            );
            if let Some((x, y, pixel)) = expected {
                println!("    assert match {call} {{ .Some(p) => p.0 == {x} && p.1 == {y} && p.2.field0 == {:?}, .None => false }}", pixel.0);
            } else {
                println!("    assert {call}.is_none()");
            }
        }
    }

    println!("}}");

    println!("@derive(Copy)\npub struct TestMap {{  }}");
    println!("impl BaTrait_imageops_colorops_ColorMap<u8> for TestMap {{");
    println!("    fn index_of(arg0: Self, color: u8) -> u64 {{ color.to_u64() }}");
    println!("}}");
    println!("test \"color map default methods\" {{");
    let map = TestMap;
    println!("    let m = TestMap {{  }}");
    for color in [0u8, 1, 255] {
        println!(
            "    assert BaTrait_imageops_colorops_ColorMap.index_of(m, {color}u8) == {}u64",
            map.index_of(&color)
        );
    }
    println!(
        "    assert has_lookup<u8, TestMap>(m) == {}",
        map.has_lookup()
    );
    for index in [0usize, 1, usize::MAX] {
        println!(
            "    assert lookup<u8, TestMap>(m, {index}).is_none() == {}",
            map.lookup(index).is_none()
        );
    }
    println!("}}");

    println!("@derive(Copy)\npub struct TestDecoder {{ reads: u8 }}");
    println!(
        "fn test_prepare_image(mut this: TestDecoder) -> std.Result<DecoderPreparedImage, ImageError> {{"
    );
    println!(
        "    std.Result<DecoderPreparedImage, ImageError>.Ok(DecoderPreparedImage {{ layout: ImageLayout {{ color: ColorType.L8, width: 4, height: 3 }} }})"
    );
    println!("}}");
    println!("{}", r#"impl BaTrait_io_decoder_ImageDecoder for TestDecoder {
    fn prepare_image(mut arg0: Self) -> std.Result<DecoderPreparedImage, ImageError> { test_prepare_image(mut arg0) }
    fn format_attributes(d: Self) -> FormatAttributes { format_attributes<Self>(d) }
    fn animation_attributes(mut d: Self) -> Option<DecodedAnimationAttributes> { animation_attributes<Self>(mut d) }
    fn more_images(d: Self) -> SequenceControl { more_images<Self>(d) }
    fn read_image(mut d: Self, mut buf: [u8]) -> std.Result<DecodedImageAttributes, ImageError> {
        d.reads += 1u8
        buf[0] = d.reads
        if buf[1] == 255u8 {
            return std.Result<DecodedImageAttributes, ImageError>.Err(ImageError.Limits {
                field0: LimitError { kind: LimitErrorKind.DimensionError }
            })
        }
        buf[11] = d.reads
        std.Result<DecodedImageAttributes, ImageError>.Ok(DecodedImageAttributes {
            x: 0, y: 0, delay: .None, orientation: .None, original_color_type: .None
        })
    }
    fn set_limits(mut d: Self, move limits: Limits) -> std.Result<(), ImageError> {
        match (try set_limits<Self>(mut d, move limits)) {
            .Ok(_) => std.Result<(), ImageError>.Ok(()),
            .Err(e) => std.Result<(), ImageError>.Err(e.value)
        }
    }
    fn finish(mut d: Self) -> std.Result<(), ImageError> {
        std.Result<(), ImageError>.Ok(())
    }
    fn icc_profile(mut d: Self) -> std.Result<Option<Vec<u8>>, ImageError> {
        std.Result<Option<Vec<u8>>, ImageError>.Ok(.None)
    }
    fn exif_metadata(mut d: Self) -> std.Result<Option<Vec<u8>>, ImageError> {
        std.Result<Option<Vec<u8>>, ImageError>.Ok(.None)
    }
    fn xmp_metadata(mut d: Self) -> std.Result<Option<Vec<u8>>, ImageError> {
        std.Result<Option<Vec<u8>>, ImageError>.Ok(.None)
    }
    fn iptc_metadata(mut d: Self) -> std.Result<Option<Vec<u8>>, ImageError> {
        std.Result<Option<Vec<u8>>, ImageError>.Ok(.None)
    }
}"#);
    println!("test \"decoder default methods\" {{");
    println!("    let d = TestDecoder {{ reads: 0 }}");
    let mut decoder = TestDecoder { reads: 0 };
    for name in [
        "icc_profile",
        "exif_metadata",
        "xmp_metadata",
        "iptc_metadata",
    ] {
        let expected = match name {
            "icc_profile" => decoder.icc_profile().map(|v| v.is_none()),
            "exif_metadata" => decoder.exif_metadata().map(|v| v.is_none()),
            "xmp_metadata" => decoder.xmp_metadata().map(|v| v.is_none()),
            _ => decoder.iptc_metadata().map(|v| v.is_none()),
        };
        println!(
            "    assert match (try {name}<TestDecoder>(mut d)) {{ .Ok(v) => v.is_none() == {}, .Err(_) => false }}",
            expected.unwrap_or(false)
        );
    }
    println!(
        "    assert (more_images<TestDecoder>(d) is .MaybeMore) == {}",
        matches!(decoder.more_images(), SequenceControl::MaybeMore)
    );
    println!(
        "    assert animation_attributes<TestDecoder>(mut d).is_none() == {}",
        decoder.animation_attributes().is_none()
    );
    println!("    finish<TestDecoder>(mut d)?");
    for (case, width, height) in [(0, 4, 3), (1, 3, 3), (2, 4, 2)] {
        let mut limits = image::Limits::no_limits();
        limits.max_image_width = Some(width);
        limits.max_image_height = Some(height);
        let expected = decoder.set_limits(limits).is_ok();
        println!(
            "    let limits{case} = Limits {{ max_image_width: Option<u32>.Some({width}), max_image_height: Option<u32>.Some({height}), max_alloc: Option<u64>.None }}"
        );
        println!(
            "    assert match (try set_limits<TestDecoder>(mut d, move limits{case})) {{ .Ok(_) => {}, .Err(_) => {} }}",
            expected, !expected
        );
    }
    println!("}}");

    let mut boxed = Box::new(TestDecoder { reads: 0 });
    let prefix = "std__boxed__Box_T__";
    let size = ImageDecoder::prepare_image(&mut boxed).unwrap().total_bytes();
    println!("test \"boxed decoder delegation\" {{");
    println!("    let d = TestDecoder {{ reads: 0 }}");
    println!("    let prepared = {prefix}prepare_image<TestDecoder>(mut d)?");
    println!("    assert io__DecoderPreparedImage_total_bytes(prepared) == {size}u64");
    let attrs = ImageDecoder::format_attributes(&boxed);
    println!("    let attrs = {prefix}format_attributes<TestDecoder>(d)");
    println!("    assert attrs.supports_animation == {}", attrs.supports_animation);
    println!("    assert attrs.supports_sequence == {}", attrs.supports_sequence);
    for (field, hint) in [
        ("icc", attrs.icc), ("exif", attrs.exif), ("iptc", attrs.iptc), ("xmp", attrs.xmp),
    ] {
        println!("    assert attrs.{field} is .{hint:?}");
    }
    for (name, result) in [
        ("icc_profile", ImageDecoder::icc_profile(&mut boxed)),
        ("exif_metadata", ImageDecoder::exif_metadata(&mut boxed)),
        ("xmp_metadata", ImageDecoder::xmp_metadata(&mut boxed)),
        ("iptc_metadata", ImageDecoder::iptc_metadata(&mut boxed)),
    ] {
        println!("    let {name}_value = {prefix}{name}<TestDecoder>(mut d)?");
        println!("    assert {name}_value.is_none() == {}", result.unwrap().is_none());
    }
    println!("    assert ({prefix}more_images<TestDecoder>(d) is .MaybeMore) == {}",
        matches!(ImageDecoder::more_images(&boxed), SequenceControl::MaybeMore));
    println!("    assert {prefix}animation_attributes<TestDecoder>(mut d).is_none() == {}",
        ImageDecoder::animation_attributes(&mut boxed).is_none());
    for width in [3, 4] {
        let mut limits = image::Limits::no_limits();
        limits.max_image_width = Some(width);
        let expected = ImageDecoder::set_limits(&mut boxed, limits).is_ok();
        println!("    let cap{width} = Limits {{ max_image_width: .Some({width}), max_image_height: .None, max_alloc: .None }}");
        println!("    assert match (try {prefix}set_limits<TestDecoder>(mut d, move cap{width})) {{ .Ok(_) => {expected}, .Err(_) => {} }}", !expected);
    }
    for (case, marker) in [7, 255, 0].into_iter().enumerate() {
        let mut buf = [marker; 12];
        println!("    let bytes{case}: Vec<u8> = {buf:?}");
        let outcome = ImageDecoder::read_image(&mut boxed, &mut buf);
        println!("    let result{case} = try {prefix}read_image<TestDecoder>(mut d, mut bytes{case})");
        match outcome {
            Ok(attrs) => println!("    assert match result{case} {{ .Ok(a) => a.x == {} && a.y == {}, .Err(_) => false }}", attrs.x, attrs.y),
            Err(ImageError::Limits(e)) if matches!(e.kind(), image::error::LimitErrorKind::DimensionError) => {
                println!("    assert match result{case} {{ .Err(e) => match e.value {{ .Limits {{ field0 }} => field0.kind is .DimensionError, _ => false }}, _ => false }}");
            }
            other => panic!("unexpected decoder result {other:?}"),
        }
        println!("    assert bytes{case} == {buf:?}");
        println!("    assert d.reads == {}u8", boxed.reads);
    }
    ImageDecoder::finish(&mut boxed).unwrap();
    println!("    {prefix}finish<TestDecoder>(mut d)?");
    println!("}}");

    println!("@derive(Copy)\npub struct TestEncoder {{  }}");
    println!("impl BaTrait_io_encoder_ImageEncoder for TestEncoder {{}}");
    println!("test \"encoder default methods\" {{");
    println!("    let e = TestEncoder {{  }}");
    let mut encoder = TestEncoder;
    for (case, name, expected) in [
        (
            0,
            "set_icc_profile",
            encoder.set_icc_profile(vec![1, 2]).is_err(),
        ),
        (
            1,
            "set_exif_metadata",
            encoder.set_exif_metadata(vec![1, 2]).is_err(),
        ),
        (
            2,
            "set_xmp_metadata",
            encoder.set_xmp_metadata(vec![1, 2]).is_err(),
        ),
    ] {
        println!("    let bytes{case}: Vec<u8> = [1, 2]");
        println!(
            "    assert match (try {name}<TestEncoder>(mut e, move bytes{case})) {{ .Ok(_) => {}, .Err(_) => {} }}",
            !expected, expected
        );
    }
    let input = DynamicImage::new_luma8(1, 1);
    println!(
        "    let din = DynamicImage.ImageLuma8 {{ field0: ImageBuffer<Luma<u8>, Vec<u8>> {{ width: 1, height: 1, _phantom: (), color: CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}, data: [0] }} }}"
    );
    println!(
        "    assert make_compatible_img<TestEncoder>(e, MethodSealedToImage {{  }}, din).is_none() == {}",
        CopiedImageEncoder::make_compatible_img(&encoder, MethodSealedToImage, &input).is_none()
    );
    println!("}}");

    println!("fn sample_error() -> ImageError {{");
    println!(
        "    ImageError.Parameter {{ field0: ParameterError {{ kind: ParameterErrorKind.NoMoreData, underlying: Option<BaOpaqueError>.None }} }}"
    );
    println!("}}");
    println!(
        "@derive(Copy)\npub struct HeaderValues {{ values: [u32; 3], at: u32, fail_at: u32 }}"
    );
    println!("fn next_header_value(mut this: HeaderValues) -> std.Result<u32, ImageError> {{");
    println!("    if this.at == this.fail_at {{");
    println!("        std.Result<u32, ImageError>.Err(sample_error())");
    println!("    }} else {{");
    println!("        let i = this.at\n        this.at = this.at + 1");
    println!("        std.Result<u32, ImageError>.Ok(this.values[i])\n    }}\n}}");
    println!("impl BaTrait_codecs_pnm_decoder_HeaderReader for HeaderValues {{");
    println!("{UNUSED_HEADER_READS}");
    println!(
        "    fn read_next_u32(mut arg0: Self) -> std.Result<u32, ImageError> {{ next_header_value(mut arg0) }}"
    );
    println!("    fn read_bitmap_header(mut arg0: Self, move encoding: SampleEncoding) -> std.Result<BitmapHeader, ImageError> {{");
    println!("        match next_header_value(mut arg0) {{");
    println!("            .Err(e) => .Err(e),");
    println!("            .Ok(width) => match next_header_value(mut arg0) {{");
    println!("                .Err(e) => .Err(e),");
    println!("                .Ok(height) => .Ok(BitmapHeader {{ encoding: encoding, height: height, width: width }})");
    println!("            }}");
    println!("        }}\n    }}\n}}");
    println!("test \"pnm header default methods\" {{");
    for (case, encoding) in [(0, SampleEncoding::Binary), (1, SampleEncoding::Ascii)] {
        let mut input = HeaderValues {
            values: [7, 5, 255],
            at: 0,
            fail_at: 99,
        };
        let expected = input.read_bitmap_header(encoding).unwrap();
        println!("    let hb{case} = HeaderValues {{ values: [7, 5, 255], at: 0, fail_at: 99 }}");
        println!(
            "    let bitmap{case} = read_bitmap_header<HeaderValues>(mut hb{case}, SampleEncoding.{encoding:?})?"
        );
        println!(
            "    assert bitmap{case}.width == {} && bitmap{case}.height == {} && bitmap{case}.encoding is .{:?} && hb{case}.at == {}",
            expected.width, expected.height, expected.encoding, input.at
        );
    }
    for (case, encoding) in [(0, SampleEncoding::Binary), (1, SampleEncoding::Ascii)] {
        let mut input = HeaderValues {
            values: [7, 5, 255],
            at: 0,
            fail_at: 99,
        };
        let expected = input.read_pixmap_header(encoding).unwrap();
        println!("    let hp{case} = HeaderValues {{ values: [7, 5, 255], at: 0, fail_at: 99 }}");
        println!(
            "    let pixmap{case} = read_pixmap_header<HeaderValues>(mut hp{case}, SampleEncoding.{encoding:?})?"
        );
        println!(
            "    assert pixmap{case}.width == {} && pixmap{case}.height == {} && pixmap{case}.maxval == {} && pixmap{case}.encoding is .{:?} && hp{case}.at == {}",
            expected.width, expected.height, expected.maxval, expected.encoding, input.at
        );
    }
    for fail_at in [0, 1, 2] {
        let mut input = HeaderValues {
            values: [7, 5, 255],
            at: 0,
            fail_at,
        };
        let expected = input.read_pixmap_header(SampleEncoding::Ascii).is_err();
        println!(
            "    let hf{fail_at} = HeaderValues {{ values: [7, 5, 255], at: 0, fail_at: {fail_at} }}"
        );
        println!(
            "    assert match (try read_pixmap_header<HeaderValues>(mut hf{fail_at}, SampleEncoding.Ascii)) {{ .Ok(_) => {}, .Err(_) => hf{fail_at}.at == {} }}",
            !expected, input.at
        );
    }
    println!("}}");

    println!("test \"pnm decoder bitmap constructor\" {{");
    for (case, encoding) in [(0, SampleEncoding::Binary), (1, SampleEncoding::Ascii)] {
        let mut input = HeaderValues {
            values: [7, 5, 255],
            at: 0,
            fail_at: 99,
        };
        let header = input.read_bitmap_header(encoding).unwrap();
        println!("    let pdin{case} = HeaderValues {{ values: [7, 5, 255], at: 0, fail_at: 99 }}");
        println!(
            "    let pd{case} = codecs__pnm__decoder__PnmDecoder_R__read_bitmap_header<HeaderValues>(move pdin{case}, SampleEncoding.{encoding:?})?"
        );
        println!(
            "    assert pd{case}.reader.at == {} && pd{case}.tuple is .PbmBit",
            input.at
        );
        println!(
            "    assert match pd{case}.header.decoded {{ .Bitmap {{ field0: h }} => h.width == {} && h.height == {} && h.encoding is .{:?}, _ => false }}",
            header.width, header.height, header.encoding
        );
        println!("    assert pd{case}.header.encoded.is_none()");
    }
    for fail_at in [0, 1] {
        let mut input = HeaderValues {
            values: [7, 5, 255],
            at: 0,
            fail_at,
        };
        let expected = input.read_bitmap_header(SampleEncoding::Ascii).is_err();
        println!(
            "    let pdf{fail_at} = HeaderValues {{ values: [7, 5, 255], at: 0, fail_at: {fail_at} }}"
        );
        println!(
            "    assert match (try codecs__pnm__decoder__PnmDecoder_R__read_bitmap_header<HeaderValues>(move pdf{fail_at}, SampleEncoding.Ascii)) {{ .Ok(_) => {}, .Err(_) => {} }}",
            !expected, expected
        );
    }
    println!("}}");
}

// Record the callback chosen by the deserializer and the exact value it receives.
#[derive(Clone, Copy)]
struct Trace {
    reject: bool,
}

impl Trace {
    fn result<E: de::Error>(self, kind: u8, bits: u64) -> std::result::Result<(u8, u64), E> {
        if self.reject {
            Err(E::custom("rejected"))
        } else {
            Ok((kind, bits))
        }
    }
}

impl Visitor<'_> for Trace {
    type Value = (u8, u64);

    fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("a number")
    }

    fn visit_u64<E: de::Error>(self, n: u64) -> std::result::Result<Self::Value, E> {
        self.result(1, n)
    }

    fn visit_i64<E: de::Error>(self, n: i64) -> std::result::Result<Self::Value, E> {
        self.result(2, n as u64)
    }

    fn visit_f64<E: de::Error>(self, n: f64) -> std::result::Result<Self::Value, E> {
        self.result(3, n.to_bits())
    }

    fn visit_unit<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
        self.result(4, 0)
    }
}

fn check(call: &str, reject: bool, expected: Result<(u8, u64)>) {
    println!("    assert match (try {call}) {{");
    match expected {
        Ok((kind, bits)) => {
            println!("        .Ok(v) => v.kind == {kind} && v.bits == {bits}, .Err(_) => false")
        }
        Err(_) => println!("        .Ok(_) => false, .Err(e) => e.value.err.line == 7"),
    }
    println!("    }}");
    assert_eq!(reject, expected.is_err());
}

macro_rules! deserialize {
    ($($method:ident),*) => {
        [$((
            stringify!($method),
            (|n, v| n.$method(v)) as fn(Number, Trace) -> Result<(u8, u64)>,
            (|n, v| n.$method(v)) as fn(&Number, Trace) -> Result<(u8, u64)>,
        )),*]
    };
}


struct DisplayProbe;

impl std::fmt::Display for DisplayProbe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("display probe 水")
    }
}

// Exact private body: serde_json's map-key collect_str is `Ok(value.to_string())`.
fn copied_map_key_collect_str<T: std::fmt::Display + ?Sized>(value: &T) -> Result<String> {
    Ok(value.to_string())
}

pub fn json_collect_str() {
    println!("pub struct DisplayProbe {{  }}");
    println!("impl BaTrait_alloc_string_ToString for DisplayProbe {{");
    println!("    fn to_string(arg0: Self) -> str {{ \"display probe 水\" }}\n}}");
    println!("test \"json collect_str direct generic\" {{");
    let probe = DisplayProbe;
    let expected_value = serde_core::Serializer::collect_str(serde_json::value::Serializer, &probe).unwrap();
    let expected_text = match expected_value {
        Value::String(text) => text,
        _ => unreachable!(),
    };
    println!("    assert match (try value__ser__Serializer_collect_str<DisplayProbe>(move Serializer_2 {{}}, DisplayProbe {{}})) {{ .Ok(v) => match v {{ .String {{ field0: x }} => x == {expected_text:?}, _ => false }}, .Err(_) => false }}");
    let expected_key = copied_map_key_collect_str(&probe).unwrap();
    println!("    assert match (try value__ser__MapKeySerializer_collect_str<DisplayProbe>(move MapKeySerializer_2 {{}}, DisplayProbe {{}})) {{ .Ok(v) => v == {expected_key:?}, .Err(_) => false }}");
    println!("}}");
}

pub fn json() {
    println!("@derive(Copy)\npub struct Trace {{ reject: bool }}");
    println!("@derive(Copy)\npub struct Seen {{ kind: u8, bits: u64 }}");
    println!("fn traced(t: Trace, kind: u8, bits: u64) -> std.Result<Seen, Error> {{");
    println!(
        "    if t.reject {{ std.Result<Seen, Error>.Err(error__Error_syntax(ErrorCode.ExpectedSomeValue, 7, 2)) }}"
    );
    println!("    else {{ std.Result<Seen, Error>.Ok(Seen {{ kind: kind, bits: bits }}) }}\n}}");
    println!("impl BaTrait_serde_de_Visitor<Seen> for Trace {{");
    println!("    fn expecting(arg0: Self) -> str {{ \"a number\" }}");
    println!(r#"    fn visit_bytes_error__Error(move arg0: Self, arg1: [u8]) -> std.Result<Seen, Error> {{ .Err(error__Error_custom___str("invalid type: byte array, expected a number")) }}"#);
    println!(r#"    fn visit_borrowed_bytes_error__Error(move arg0: Self, arg1: [u8]) -> std.Result<Seen, Error> {{ .Err(error__Error_custom___str("invalid type: byte array, expected a number")) }}"#);
    println!("{}", r#"    fn visit_map_value__de__MapDeserializer(move arg0: Self, mut d: MapDeserializer) -> std.Result<Seen, Error> {traced(arg0, 7, value__de__MapDeserializer_size_hint(d).unwrap_or(0))}
    fn visit_map_value__de__MapRefDeserializer____(move arg0: Self, mut d: MapRefDeserializer) -> std.Result<Seen, Error> {traced(arg0, 7, value__de__MapRefDeserializer__de__size_hint(d).unwrap_or(0))}
    fn visit_bool_error__Error(move arg0: Self, move arg1: bool) -> std.Result<Seen, Error> {if arg1 { .Err(error__Error_syntax(ErrorCode.Message { field0: "invalid type: boolean `true`, expected a number" }, 0, 0)) } else { .Err(error__Error_syntax(ErrorCode.Message { field0: "invalid type: boolean `false`, expected a number" }, 0, 0)) }}
    fn visit_seq_value__de__SeqDeserializer(move arg0: Self, mut arg1: SeqDeserializer) -> std.Result<Seen, Error> {.Err(error__Error_syntax(ErrorCode.Message { field0: "invalid type: sequence, expected a number" }, 0, 0))}
    fn visit_seq_value__de__SeqRefDeserializer____(move arg0: Self, mut arg1: SeqRefDeserializer) -> std.Result<Seen, Error> {.Err(error__Error_syntax(ErrorCode.Message { field0: "invalid type: sequence, expected a number" }, 0, 0))}"#);
    for (name, arg, kind, bits) in [
        ("f64", ", move arg1: f64", 3, "arg1.to_bits()"),
        (
            "i64",
            ", move arg1: i64",
            2,
            "if arg1 < 0 { 18446744073709551615 - (0 - (arg1 + 1)).to_u64() } else { arg1.to_u64() }",
        ),
        ("u64", ", move arg1: u64", 1, "arg1"),
        ("i128", ", move arg1: (u64, u64)", 9, "arg1.0"),
        ("u128", ", move arg1: (u64, u64)", 10, "arg1.0"),
        ("unit", "", 4, "0"),
        ("borrowed_str", ", arg1: str", 5, "arg1.len()"),
        ("str", ", arg1: str", 11, "arg1.len()"),
        ("string", ", move arg1: str", 6, "arg1.len()"),
    ] {
        println!(
            "    fn visit_{name}_error__Error(move arg0: Self{arg}) -> std.Result<Seen, Error> {{ traced(arg0, {kind}, {bits}) }}"
        );
    }
    println!("    fn visit_enum_value__de__EnumDeserializer(move arg0: Self, move arg1: EnumDeserializer) -> std.Result<Seen, Error> {{ std.Result<Seen, Error>.Err(error__Error_syntax(ErrorCode.ExpectedSomeValue, 7, 2)) }}");
    println!("    fn visit_enum_value__de__EnumRefDeserializer____(move arg0: Self, move arg1: EnumRefDeserializer) -> std.Result<Seen, Error> {{ std.Result<Seen, Error>.Err(error__Error_syntax(ErrorCode.ExpectedSomeValue, 7, 2)) }}");
    println!("    fn visit_enum_Ext_serde__de__value__CowStrDeserializer_Error_(arg0: Self, arg1: Ext_serde__de__value__CowStrDeserializer<Error>) -> std.Result<Seen, Error> {{ .Err(error__Error_syntax(ErrorCode.ExpectedSomeValue, 7, 2)) }}");
    println!("    fn visit_enum_value__de__BorrowedCowStrDeserializer____(move arg0: Self, move arg1: BorrowedCowStrDeserializer) -> std.Result<Seen, Error> {{ std.Result<Seen, Error>.Err(error__Error_syntax(ErrorCode.ExpectedSomeValue, 7, 2)) }}");
    println!("    fn visit_newtype_struct__value__Value(move arg0: Self, arg1: Value) -> std.Result<Seen, Error> {{ std.Result<Seen, Error>.Err(error__Error_syntax(ErrorCode.ExpectedSomeValue, 7, 2)) }}");
    println!("    fn visit_newtype_struct_value__Value(move arg0: Self, move arg1: Value) -> std.Result<Seen, Error> {{ std.Result<Seen, Error>.Err(error__Error_syntax(ErrorCode.ExpectedSomeValue, 7, 2)) }}");
    println!("    fn visit_newtype_struct_value__de__MapKeyDeserializer____(move arg0: Self, move arg1: MapKeyDeserializer) -> std.Result<Seen, Error> {{ std.Result<Seen, Error>.Err(error__Error_syntax(ErrorCode.ExpectedSomeValue, 7, 2)) }}");
    println!("    fn visit_none_error__Error(move arg0: Self) -> std.Result<Seen, Error> {{ std.Result<Seen, Error>.Err(error__Error_syntax(ErrorCode.ExpectedSomeValue, 7, 2)) }}");
    println!("    fn visit_some__value__Value(move arg0: Self, arg1: Value) -> std.Result<Seen, Error> {{ std.Result<Seen, Error>.Err(error__Error_syntax(ErrorCode.ExpectedSomeValue, 7, 2)) }}");
    println!("    fn visit_some_value__Value(move arg0: Self, move arg1: Value) -> std.Result<Seen, Error> {{ std.Result<Seen, Error>.Err(error__Error_syntax(ErrorCode.ExpectedSomeValue, 7, 2)) }}");
    println!("    fn visit_some_value__de__MapKeyDeserializer____(move arg0: Self, move arg1: MapKeyDeserializer) -> std.Result<Seen, Error> {{ std.Result<Seen, Error>.Err(error__Error_syntax(ErrorCode.ExpectedSomeValue, 7, 2)) }}");
    println!("}}");

    let numbers = [
        (Number::from(0u64), "N.PosInt { field0: 0 }"),
        (
            Number::from(u64::MAX),
            "N.PosInt { field0: 18446744073709551615 }",
        ),
        (
            Number::from(i64::MIN),
            "N.NegInt { field0: -9223372036854775808 }",
        ),
        (
            Number::from_f64(-0.0).unwrap(),
            "N.Float { field0: -0.0f64 }",
        ),
        (Number::from_f64(1.5).unwrap(), "N.Float { field0: 1.5f64 }"),
    ];
    let extra_methods = [
        (
            "deserialize_unit_struct",
            (|n, v| n.deserialize_unit_struct("unit", v)) as fn(Number, Trace) -> Result<(u8, u64)>,
            (|n, v| n.deserialize_unit_struct("unit", v))
                as fn(&Number, Trace) -> Result<(u8, u64)>,
        ),
        (
            "deserialize_newtype_struct",
            (|n, v| n.deserialize_newtype_struct("newtype", v))
                as fn(Number, Trace) -> Result<(u8, u64)>,
            (|n, v| n.deserialize_newtype_struct("newtype", v))
                as fn(&Number, Trace) -> Result<(u8, u64)>,
        ),
        (
            "deserialize_tuple",
            (|n, v| n.deserialize_tuple(2, v)) as fn(Number, Trace) -> Result<(u8, u64)>,
            (|n, v| n.deserialize_tuple(2, v)) as fn(&Number, Trace) -> Result<(u8, u64)>,
        ),
        (
            "deserialize_tuple_struct",
            (|n, v| n.deserialize_tuple_struct("pair", 2, v))
                as fn(Number, Trace) -> Result<(u8, u64)>,
            (|n, v| n.deserialize_tuple_struct("pair", 2, v))
                as fn(&Number, Trace) -> Result<(u8, u64)>,
        ),
        (
            "deserialize_struct",
            (|n, v| n.deserialize_struct("object", &["field"], v))
                as fn(Number, Trace) -> Result<(u8, u64)>,
            (|n, v| n.deserialize_struct("object", &["field"], v))
                as fn(&Number, Trace) -> Result<(u8, u64)>,
        ),
        (
            "deserialize_enum",
            (|n, v| n.deserialize_enum("enum", &["variant"], v))
                as fn(Number, Trace) -> Result<(u8, u64)>,
            (|n, v| n.deserialize_enum("enum", &["variant"], v))
                as fn(&Number, Trace) -> Result<(u8, u64)>,
        ),
    ];
    for (method, owned, borrowed) in deserialize!(
        deserialize_any,
        deserialize_i8,
        deserialize_i16,
        deserialize_i32,
        deserialize_i64,
        deserialize_i128,
        deserialize_u8,
        deserialize_u16,
        deserialize_u32,
        deserialize_u64,
        deserialize_u128,
        deserialize_f32,
        deserialize_f64,
        deserialize_bool,
        deserialize_char,
        deserialize_str,
        deserialize_string,
        deserialize_bytes,
        deserialize_byte_buf,
        deserialize_option,
        deserialize_unit,
        deserialize_seq,
        deserialize_map,
        deserialize_identifier,
        deserialize_ignored_any
    )
    .into_iter()
    .chain(extra_methods)
    {
        println!("test \"JSON number {method}\" {{");
        for (number, input) in &numbers {
            for reject in [false, true] {
                let extras = match method {
                    "deserialize_unit_struct" => "\"unit\", ",
                    "deserialize_newtype_struct" => "\"newtype\", ",
                    "deserialize_tuple" => "2, ",
                    "deserialize_tuple_struct" => "\"pair\", 2, ",
                    "deserialize_struct" => "\"object\", [\"field\"], ",
                    "deserialize_enum" => "\"enum\", [\"variant\"], ",
                    _ => "",
                };
                let args = format!("Number {{ n: {input} }}, {extras}Trace {{ reject: {reject} }}");
                let trace = Trace { reject };
                check(
                    &format!("number__Number_{method}({args})"),
                    reject,
                    owned(number.clone(), trace),
                );
                check(
                    &format!("_number__Number_{method}({args})"),
                    reject,
                    borrowed(number, trace),
                );
            }
        }
        println!("}}");
    }
    println!("test \"JSON parser number and ignored values\" {{");
    for reject in [false, true] {
        let trace = Trace { reject };
        let visitor = format!("Trace {{ reject: {reject} }}");
        for (number, input) in [
            (parser::ParserNumber::F64(-0.0), "F64 { field0: -0.0f64 }"),
            (
                parser::ParserNumber::U64(u64::MAX),
                "U64 { field0: 18446744073709551615 }",
            ),
            (parser::ParserNumber::I64(-1), "I64 { field0: -1 }"),
        ] {
            let call = format!("de__ParserNumber_visit(ParserNumber.{input}, {visitor})");
            check(&call, reject, number.visit(trace));
        }
        check(
            &format!(
                "__de_value__Value_deserialize_ignored_any(Value.Bool {{ field0: true }}, {visitor})"
            ),
            reject,
            (&Value::Bool(true)).deserialize_ignored_any(trace),
        );
        check(
            &format!(
                "__de_map__Map_alloc__string__String__value__Value__deserialize_ignored_any(Map<str, Value> {{ map: [] }}, {visitor})"
            ),
            reject,
            (&Map::new()).deserialize_ignored_any(trace),
        );
    }
    println!("}}");
}


pub fn rust_generic_counting_sort() {
    println!("impl BaTrait_std_convert_From<u8> for u8 {{\n    fn from_T(move x: u8) -> u8 {{ x }}\n}}");
    println!("impl BaTrait_std_convert_Into<u64> for u8 {{\n    fn into_T(move x: u8) -> u64 {{ x.to_u64() }}\n}}");
    println!("impl BaTrait_std_convert_From<u8> for u16 {{\n    fn from_T(move x: u8) -> u16 {{ x.to_u16() }}\n}}");
    println!("impl BaTrait_std_convert_Into<u64> for u16 {{\n    fn into_T(move x: u16) -> u64 {{ x.to_u64() }}\n}}");
    println!("test \"direct generic counting sort\" {{");
    for (case, input, maxval) in [
        (0, vec![4u8, 1, 3, 1, 0], 4usize),
        (1, vec![120u8, 30, 60, 10, 20, 1], 120),
    ] {
        let mut data = input.clone();
        the_algorithms_rust::sorting::generic_counting_sort(&mut data, maxval);
        let blood: Vec<_> = input.iter().map(|x| format!("{x}u8")).collect();
        println!("    let a{case}: [u8; {}] = [{}]", input.len(), blood.join(", "));
        println!("    generic_counting_sort<u8>(mut a{case}, {maxval})");
        for (index, expected) in data.iter().enumerate() {
            println!("    assert a{case}[{index}] == {expected}u8");
        }
    }
    for (case, input, maxval) in [(2, vec![600u16, 1, 500, 2, 600], 600usize)] {
        let mut data = input.clone();
        the_algorithms_rust::sorting::generic_counting_sort(&mut data, maxval);
        let blood: Vec<_> = input.iter().map(|x| format!("{x}u16")).collect();
        println!("    let a{case}: [u16; {}] = [{}]", input.len(), blood.join(", "));
        println!("    generic_counting_sort<u16>(mut a{case}, {maxval})");
        for (index, expected) in data.iter().enumerate() {
            println!("    assert a{case}[{index}] == {expected}u16");
        }
    }
    println!("}}");
}

pub fn imageproc_weighted_channel_sum() {
    println!("impl BaTrait_std_convert_Into<f32> for u8 {{\n    fn into_T(move x: u8) -> f32 {{ x.to_f32() }}\n}}");
    println!("impl BaTrait_definitions_Clamp<f32> for u8 {{\n    fn clamp_T(move x: f32) -> u8 {{ u8_clamp_5(x) }}\n}}");
    println!("impl BaTrait_std_convert_Into<f32> for u16 {{\n    fn into_T(move x: u16) -> f32 {{ x.to_f32() }}\n}}");
    println!("impl BaTrait_definitions_Clamp<f32> for u16 {{\n    fn clamp_T(move x: f32) -> u16 {{ u16_clamp_2(x) }}\n}}");
    println!("test \"direct generic weighted channel sum\" {{");
    for (left, right, lw, rw) in [(10u8, 20u8, 0.5f32, 0.5f32), (150, 150, 1.8, 0.8), (0, 255, 0.0, 1.0)] {
        let expected: u8 = imageproc::definitions::Clamp::clamp(<u8 as Into<f32>>::into(left) * lw + <u8 as Into<f32>>::into(right) * rw);
        println!("    assert weighted_channel_sum<u8>({left}u8, {right}u8, {lw:?}f32, {rw:?}f32) == {expected}u8");
    }
    for (left, right, lw, rw) in [(10u16, 20u16, 0.5f32, 0.5f32), (60000, 60000, 1.8, 0.8), (0, 65535, 0.0, 1.0)] {
        let expected: u16 = imageproc::definitions::Clamp::clamp(<u16 as Into<f32>>::into(left) * lw + <u16 as Into<f32>>::into(right) * rw);
        println!("    assert weighted_channel_sum<u16>({left}u16, {right}u16, {lw:?}f32, {rw:?}f32) == {expected}u16");
    }
    println!("}}");
}

pub fn image_direct_generic_blend() {
    for ty in ["u8", "u16"] {
        println!("impl BaTrait_primitive_sealed_NearestFrom<f32> for {ty} {{");
        println!("    fn clamp_nearest_from_T(move x: f32) -> {ty} {{ {ty}_clamp_nearest_from(x) }}");
        println!("    fn nearest_from_T(move x: f32) -> {ty} {{ {ty}_nearest_from(x) }}");
        println!("}}");
        println!("impl BaTrait_num_traits_Zero for {ty} {{\n    fn is_zero(x: {ty}) -> bool {{ x == 0{ty} }}\n    fn zero() -> {ty} {{ 0{ty} }}\n}}");
    }
    println!("test \"direct generic image blend\" {{");
    for (case, bgv, fgv) in [
        (0, [100u8, 128], [200u8, 128]),
        (1, [0u8, 0], [255, 0]),
        (2, [20u8, 200], [250, 255]),
    ] {
        let mut bg = image::LumaA(bgv);
        let fg = image::LumaA(fgv);
        image::Pixel::blend(&mut bg, &fg);
        let bi: Vec<_> = bgv.iter().map(|x| format!("{x}u8")).collect();
        let fi: Vec<_> = fgv.iter().map(|x| format!("{x}u8")).collect();
        println!("    let la{case} = LumaA<u8> {{ field0: [{}] }}", bi.join(", "));
        println!("    color__LumaA_T__blend_2<u8>(mut la{case}, LumaA<u8> {{ field0: [{}] }})", fi.join(", "));
        println!("    assert la{case}.field0[0] == {}u8 && la{case}.field0[1] == {}u8", bg.0[0], bg.0[1]);
        println!("    let lg{case} = LumaA<u8> {{ field0: [{}] }}", bi.join(", "));
        println!("    color__LumaA_T__blend<u8>(mut lg{case}, LumaA<u8> {{ field0: [{}] }})", fi.join(", "));
        println!("    assert lg{case}.field0[0] == {}u8 && lg{case}.field0[1] == {}u8", bg.0[0], bg.0[1]);
    }
    for (case, bgv, fgv) in [
        (3, [100u8, 255, 0, 128], [200, 100, 255, 128]),
        (4, [0u8, 0, 0, 0], [255, 255, 255, 0]),
        (5, [20u8, 30, 40, 200], [250, 200, 100, 255]),
    ] {
        let mut bg = image::Rgba(bgv);
        let fg = image::Rgba(fgv);
        image::Pixel::blend(&mut bg, &fg);
        let bi: Vec<_> = bgv.iter().map(|x| format!("{x}u8")).collect();
        let fi: Vec<_> = fgv.iter().map(|x| format!("{x}u8")).collect();
        println!("    let ra{case} = Rgba<u8> {{ field0: [{}] }}", bi.join(", "));
        println!("    color__Rgba_T__blend_2<u8>(mut ra{case}, Rgba<u8> {{ field0: [{}] }})", fi.join(", "));
        println!("    assert ra{case}.field0[0] == {}u8 && ra{case}.field0[1] == {}u8 && ra{case}.field0[2] == {}u8 && ra{case}.field0[3] == {}u8", bg.0[0], bg.0[1], bg.0[2], bg.0[3]);
        println!("    let rg{case} = Rgba<u8> {{ field0: [{}] }}", bi.join(", "));
        println!("    color__Rgba_T__blend<u8>(mut rg{case}, Rgba<u8> {{ field0: [{}] }})", fi.join(", "));
        println!("    assert rg{case}.field0[0] == {}u8 && rg{case}.field0[1] == {}u8 && rg{case}.field0[2] == {}u8 && rg{case}.field0[3] == {}u8", bg.0[0], bg.0[1], bg.0[2], bg.0[3]);
    }
    for (case, bgv, fgv) in [(6, [1000u16, 32768], [60000u16, 32768])] {
        let mut bg = image::LumaA(bgv);
        let fg = image::LumaA(fgv);
        image::Pixel::blend(&mut bg, &fg);
        let bi: Vec<_> = bgv.iter().map(|x| format!("{x}u16")).collect();
        let fi: Vec<_> = fgv.iter().map(|x| format!("{x}u16")).collect();
        println!("    let lb{case} = LumaA<u16> {{ field0: [{}] }}", bi.join(", "));
        println!("    color__LumaA_T__blend_2<u16>(mut lb{case}, LumaA<u16> {{ field0: [{}] }})", fi.join(", "));
        println!("    assert lb{case}.field0[0] == {}u16 && lb{case}.field0[1] == {}u16", bg.0[0], bg.0[1]);
        println!("    let lh{case} = LumaA<u16> {{ field0: [{}] }}", bi.join(", "));
        println!("    color__LumaA_T__blend<u16>(mut lh{case}, LumaA<u16> {{ field0: [{}] }})", fi.join(", "));
        println!("    assert lh{case}.field0[0] == {}u16 && lh{case}.field0[1] == {}u16", bg.0[0], bg.0[1]);
    }
    println!("}}");
    println!("test \"direct generic image accumulator store\" {{");
    for (value, weight) in [(200.0f32, 0.5f32), (-2.0, 1.0), (700.0, 1.0), (12.75, 2.0)] {
        println!("    assert f32_to_store<u8>({value:?}f32, {weight:?}f32) == {}u8", <u8 as crate::typed_floats::original::NearestFrom<f32>>::clamp_nearest_from(value * weight));
        println!("    assert f32_to_store<u16>({value:?}f32, {weight:?}f32) == {}u16", <u16 as crate::typed_floats::original::NearestFrom<f32>>::clamp_nearest_from(value * weight));
    }
    println!("}}");
}

pub fn json_direct_generic_option_from() {
    println!("impl BaTrait_core_convert_Into<Value> for u64 {{\n    fn into_T(move x: u64) -> Value {{ Value.Number {{ field0: number__Number_from_5(x) }} }}\n}}");
    println!("impl BaTrait_core_convert_Into<Value> for str {{\n    fn into_T(move x: str) -> Value {{ value__Value_from_14(move x) }}\n}}");
    for input in [vec![], vec![""], vec!["first", "é", "中", "first"]] {
        let value = serde_json::Value::from(input.iter().copied().map(String::from).collect::<Vec<_>>());
        let items = value.as_array().unwrap();
        println!("test \"direct generic Value from Vec length {}\" {{", items.len());
        println!("    let values: Vec<str> = {input:?}");
        println!("    match value__Value_from_19<str>(move values) {{");
        println!("        .Array {{ field0: items }} => {{");
        println!("            assert items.len() == {}u64", items.len());
        for (index, item) in items.iter().enumerate() {
            println!("            assert match items[{index}] {{ .String {{ field0: s }} => s == {:?}, _ => false }}", item.as_str().unwrap());
        }
        println!("        }}\n        _ => assert false\n    }}\n}}");
    }
    println!("test \"direct generic Value from Option\" {{");
    println!("    assert match value__Value_from_23<bool>(.Some(true)) {{ .Bool {{ field0: x }} => x == true, _ => false }}");
    println!("    assert match value__Value_from_23<bool>(.None) {{ .Null => true, _ => false }}");
    println!("    assert match value__Value_from_23<u64>(.Some(7)) {{ .Number {{ field0: x }} => match number__Number_as_u64(x) {{ .Some(v) => v == 7, _ => false }}, _ => false }}");
    println!("    assert match value__Value_from_23<u64>(.None) {{ .Null => true, _ => false }}");
    println!("}}");
}

pub fn print_pixel_methods(pixel: &str, channel: &str) {
    println!("    fn map__move_Self_Subpixel_____Self_Subpixel(p: Self, f: (move {channel}) -> {channel}) -> Self {{");
    println!("        map<{channel}, {pixel}>(move p, {{ (x: {channel}) -> {channel} => f(move x) }})");
    println!("    }}");
    println!("    fn map_with_alpha__move_Self_Subpixel_____Self_Subpixel__move_Self_Subpixel_____Self_Subpixel(p: Self, f: (move {channel}) -> {channel}, g: (move {channel}) -> {channel}) -> Self {{");
    println!("        map_with_alpha<{channel}, {pixel}>(move p, {{ (x: {channel}) -> {channel} => f(move x) }}, {{ (x: {channel}) -> {channel} => g(move x) }})");
    println!("    }}");
    println!("    fn subpixel_bitxor(move a: {channel}, move b: {channel}) -> {channel} {{ a ^ b }}");
    println!("    fn subpixel_min_value() -> {channel} {{ 0{channel} }}");
    println!("    fn subpixel_into_u64(move a: {channel}) -> u64 {{ a.to_u64() }}");
    println!("    fn subpixel_to_f32(value: {channel}) -> Option<f32> {{ Option<f32>.Some(value.to_f32()) }}");
    println!("    fn subpixel_nearest_from_f32(move value: f32) -> {channel} {{ (value + 0.5f32).to_{channel}() }}");
    println!("    fn alpha(p: Self) -> {channel} {{");
    println!("        if BaTrait_traits_Pixel.HAS_ALPHA<{pixel}>() {{");
    println!("            let data = BaTrait_traits_Pixel.channels(p)");
    println!("            data[data.len() - 1]");
    println!("        }} else {{ BaTrait_traits_Pixel.subpixel_DEFAULT_MAX_VALUE<{pixel}>() }}");
    println!("    }}");
    // These fixture types have no borrowed channel-to-pixel cast in Blood.
    // Fail the test if a new caller starts requiring one.
    println!("    fn pixels_from_channels(data: [{channel}]) -> [Self] {{ assert false }}");
    println!("    fn map_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(p: Self, f: ({channel}) -> {channel}, g: (move {channel}) -> {channel}) -> Self {{");
    println!("        map_with_alpha<{channel}, {pixel}>(move p, f, {{ (x: {channel}) -> {channel} => g(move x) }})");
    println!("    }}");
}

pub fn image() {
    println!("@derive(Copy)\npub struct TestPixel {{ sample: [u8; 1] }}");
    println!("impl BaTrait_traits_Pixel<u8> for TestPixel {{");
    println!("    fn apply(mut p: Self, f: (u8) -> u8) {{ p.sample[0] = f(p.sample[0]) }}");
    println!("    fn apply2(mut p: Self, b: Self, f: (u8, u8) -> u8) {{ p.sample[0] = f(p.sample[0], b.sample[0]) }}");
    println!("    fn map2__move_Self_Subpixel__move_Self_Subpixel_____Self_Subpixel(p: Self, b: Self, f: (move u8, move u8) -> u8) -> Self {{ let out: Self = p.clone(); out.sample[0] = f(p.sample[0], b.sample[0]); out }}");
    println!("    fn apply_with_alpha(mut p: Self, f: (u8) -> u8, g: (u8) -> u8) {{ p.sample[0] = f(p.sample[0]) }}");
    println!("    fn apply_with_alpha_F__move_Self_Subpixel_____Self_Subpixel(mut p: Self, f: (u8) -> u8, g: (move u8) -> u8) {{ p.sample[0] = f(p.sample[0]) }}");
    println!("    fn channels(p: Self) -> [u8] {{ p.sample[..] }}");
    crate::typed_traits::print_pixel_methods("TestPixel", "u8");
    println!("    fn CHANNEL_COUNT() -> u8 {{ 1 }}");
    println!("    fn HAS_ALPHA() -> bool {{ false }}");
    println!("    fn from_slice(bytes: [u8]) -> Self {{ assert bytes.len() == 1u64; TestPixel {{ sample: [bytes[0]] }} }}");
    println!("    fn broadcast(move arg0: u8) -> Self {{ TestPixel {{ sample: [arg0] }} }}");
    println!("    fn subpixel_DEFAULT_MAX_VALUE() -> u8 {{ 255u8 }}");
    println!("    fn subpixel_zero() -> u8 {{ 0u8 }}");
    println!("    fn to_luma_alpha(arg0: Self) -> LumaA<u8> {{ assert false }}");
    println!("}}");
    println!("test \"image color space copy\" {{");
    for (i, (primaries, transfer)) in [
        (CicpColorPrimaries::SRgb, CicpTransferCharacteristics::SRgb),
        (
            CicpColorPrimaries::Rgb2020,
            CicpTransferCharacteristics::Linear,
        ),
        (
            CicpColorPrimaries::SmpteRp432,
            CicpTransferCharacteristics::Smpte2084,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let mut input = image::RgbImage::new(1, 1);
        input.set_rgb_primaries(primaries);
        input.set_transfer_function(transfer);
        let output = image::imageops::contrast(&input, 0.0).color_space();
        println!(
            "    let c{i} = CicpRgb {{ primaries: CicpColorPrimaries.{primaries:?}, transfer: CicpTransferCharacteristics.{transfer:?}, luminance: DerivedLuminance.NonConstant }}"
        );
        println!(
            "    let base{i} = CicpRgb {{ primaries: CicpColorPrimaries.Xyz, transfer: CicpTransferCharacteristics.Bt709, luminance: DerivedLuminance.Constant }}"
        );
        println!("    let a{i}: Vec<u8> = [9]\n    let b{i}: [u8; 2] = [4, 5]");
        println!(
            "    let to{i} = ImageBuffer<TestPixel, Vec<u8>> {{ width: 1, height: 1, _phantom: (), color: base{i}, data: move a{i} }}"
        );
        println!(
            "    let from{i} = ImageBuffer<TestPixel, [u8; 2]> {{ width: 2, height: 1, _phantom: (), color: c{i}, data: b{i} }}"
        );
        println!(
            "    images__buffer__ImageBuffer_P__std__vec__Vec__P_as_traits__Pixel___Subpixel___copy_color_space_from(mut to{i}, from{i})"
        );
        println!(
            "    assert to{i}.color.primaries is .{:?} && to{i}.color.transfer is .{:?} && to{i}.color.luminance is .NonConstant && to{i}.width == 1 && to{i}.data[0] == 9",
            output.primaries, output.transfer
        );
    }
    println!("}}");
}
