use image::metadata::{CicpColorPrimaries, CicpTransferCharacteristics};
use serde_core::Deserializer;
use serde_core::de::{self, Visitor};
use serde_json::{Map, Number, Result, Value};

mod parser {
    use super::{Result, de};
    include!("parser_number.rs");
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
struct TestMap;

impl ColorMap for TestMap {
    type Color = u8;

    fn index_of(&self, color: &Self::Color) -> usize {
        *color as usize
    }

    fn map_color(&self, _color: &mut Self::Color) {}
}

#[derive(Clone, Copy)]
struct TestDecoder;

impl ImageDecoder for TestDecoder {
    fn prepare_image(&mut self) -> ImageResult<DecoderPreparedImage> {
        Ok(DecoderPreparedImage::new(4, 3, ColorType::L8))
    }

    fn read_image(&mut self, _buf: &mut [u8]) -> ImageResult<DecodedImageAttributes> {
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
    println!("@derive(Copy)\npub struct TestClosure {{ add: i32 }}");
    println!("@derive(Copy)\npub struct TestHasher {{ seed: u64 }}");
    println!("impl BaTrait_Itertools for TestIter {{  }}");
    println!("impl BaTrait_tuple_impl_HomogeneousTuple for (i32, i32) {{  }}");
    println!(
        "impl BaTrait_tuple_impl_TupleCollect<i32, [Option<i32>; 1]> for (i32, i32) {{  }}"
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
        println!("    let f{case} = TestClosure {{ add: {add} }}");
        println!("    let h{case} = TestHasher {{ seed: {seed} }}");
        for (name, call) in [
            (
                "batching",
                format!("batching_2<TestIter, i32, TestClosure>(it{case}, f{case})"),
            ),
            (
                "filter_ok",
                format!("filter_ok_2<TestIter, TestClosure, i32, bool>(it{case}, f{case})"),
            ),
            (
                "filter_map_ok",
                format!(
                    "filter_map_ok_2<TestIter, TestClosure, i32, i32, bool>(it{case}, f{case})"
                ),
            ),
            (
                "take_while_inclusive",
                format!("take_while_inclusive<TestIter, TestClosure>(it{case}, f{case})"),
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
        println!("    let tw{case} = tuple_windows_2<TestIter, i32, [Option<i32>; 1], (i32, i32)>(it{case})");
        println!(
            "    assert tw{case}.iter.values[0] == {} && tw{case}.iter.at == 0 && tw{case}.last.is_none()",
            values[0]
        );
        println!("    let ws{case} = while_some_2<TestIter, i32>(it{case})");
        println!(
            "    assert ws{case}.iter.values[0] == {} && ws{case}.iter.at == 0",
            values[0]
        );
        println!(
            "    let gm{case} = into_grouping_map_with_hasher<TestIter, i32, i32, u8, TestHasher>(it{case}, h{case})"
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
    println!("    fn dimensions(this: Self) -> (u32, u32) {{ test_canvas_dimensions(this) }}");
    println!("    fn width(this: Self) -> u32 {{ this.w }}");
    println!("    fn height(this: Self) -> u32 {{ this.h }}");
    println!(
        "    fn draw_pixel(mut this: Self, x: u32, y: u32, move pixel: u8) -> () {{ () }}\n}}"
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
    use libm::support::{DInt, Float};

    for (
        float,
        int,
        signed,
        sigbits,
        bias,
        signmask,
        sigmask,
        expmask,
        onebits,
        negonebits,
        negzerobits,
    ) in [
        (
            "f32",
            "u32",
            "i32",
            23,
            127,
            "0x8000_0000",
            "0x007f_ffff",
            "0x7f80_0000",
            "0x3f80_0000",
            "0xbf80_0000",
            "0x8000_0000",
        ),
        (
            "f64",
            "u64",
            "i64",
            52,
            1023,
            "0x8000_0000_0000_0000",
            "0x000f_ffff_ffff_ffff",
            "0x7ff0_0000_0000_0000",
            "0x3ff0_0000_0000_0000",
            "0xbff0_0000_0000_0000",
            "0x8000_0000_0000_0000",
        ),
    ] {
        let (bits, expmax, expmin, epsbits, expsat) = if int == "u32" {
            (32u32, 127i32, -126i32, 0x3400_0000u64, 0xffu32)
        } else {
            (64u32, 1023i32, -1022i32, 0x3cb0_0000_0000_0000u64, 0x7ffu32)
        };
        println!("impl BaTrait_math_support_float_traits_Float<{int}, {signed}> for {float} {{");
        println!("    fn BITS() -> u32 {{ {bits}u32 }}");
        println!("    fn EPSILON() -> Self {{ {float}_from_bits({epsbits}{int}) }}");
        println!("    fn EXP_BIAS() -> u32 {{ {bias}u32 }}");
        println!("    fn EXP_MAX() -> i32 {{ {expmax} }}");
        println!("    fn EXP_MIN() -> i32 {{ {expmin} }}");
        println!("    fn EXP_MASK() -> {int} {{ {expmask}{int} }}");
        println!("    fn NEG_ONE() -> Self {{ {float}_from_bits({negonebits}{int}) }}");
        println!("    fn NEG_ZERO() -> Self {{ {float}_from_bits({negzerobits}{int}) }}");
        println!("    fn ONE() -> Self {{ {float}_from_bits({onebits}{int}) }}");
        println!("    fn SIGN_MASK() -> {int} {{ {signmask}{int} }}");
        println!("    fn SIG_BITS() -> u32 {{ {sigbits}u32 }}");
        println!("    fn SIG_MASK() -> {int} {{ {sigmask}{int} }}");
        println!("    fn ZERO() -> Self {{ {float}_from_bits(0{int}) }}");
        println!(
            "    fn biteq(this: {float}, rhs: {float}) -> bool {{ {float}_to_bits(this) == {float}_to_bits(rhs) }}"
        );
        println!(
            "    fn copysign(x: {float}, y: {float}) -> {float} {{ {float}_from_bits(({float}_to_bits(x) & (~{signmask}{int})) | ({float}_to_bits(y) & {signmask}{int})) }}"
        );
        if int == "u32" {
            println!(
                "    fn ex(this: {float}) -> u32 {{ ({float}_to_bits(this) >> {sigbits}{int}) & {expsat}{int} }}"
            );
        } else {
            println!(
                "    fn ex(this: {float}) -> u32 {{ (({float}_to_bits(this) >> {sigbits}{int}).to_u32()) & {expsat}u32 }}"
            );
        }
        if int == "u32" {
            println!(
                "    fn exp_unbiased(this: {float}) -> i32 {{ (({float}_to_bits(this) >> {sigbits}{int}) & {expsat}{int}).to_i32() - {bias} }}"
            );
        } else {
            println!(
                "    fn exp_unbiased(this: {float}) -> i32 {{ ((({float}_to_bits(this) >> {sigbits}{int}).to_u32()) & {expsat}u32).to_i32() - {bias} }}"
            );
        }
        println!("    fn from_bits(move x: {int}) -> {float} {{ {float}_from_bits(x) }}");
        if int == "u32" {
            println!(
                "    fn from_parts(negative: bool, exponent: u32, move significand: {int}) -> {float} {{"
            );
            println!("        let sign: u32 = if negative {{ 1u32 }} else {{ 0u32 }}");
            println!(
                "        {float}_from_bits((sign << 31u32) | ((exponent & {expsat}u32) << {sigbits}u32) | (significand & {sigmask}{int}))"
            );
            println!("    }}");
        } else {
            println!(
                "    fn from_parts(negative: bool, exponent: u32, move significand: {int}) -> {float} {{"
            );
            println!("        let sign: u64 = if negative {{ 1u64 }} else {{ 0u64 }}");
            println!(
                "        {float}_from_bits((sign << 63u64) | (((exponent & {expsat}u32).to_u64()) << {sigbits}u64) | (significand & {sigmask}{int}))"
            );
            println!("    }}");
        }
        println!("    fn int_ZERO() -> {int} {{ 0{int} }}");
        println!("    fn int_add_assign(mut x: {int}, move y: {int}) -> () {{ x += y }}");
        println!("    fn int_bitand(move x: {int}, move y: {int}) -> {int} {{ (x & y) }}");
        println!("    fn int_bitand_assign(mut x: {int}, move y: {int}) -> () {{ x &= y }}");
        println!("    fn int_bitor_assign(mut x: {int}, move y: {int}) -> () {{ x |= y }}");
        println!("    fn int_eq(x: {int}, y: {int}) -> bool {{ (x == y) }}");
        println!("    fn int_ne(x: {int}, y: {int}) -> bool {{ (x != y) }}");
        println!("    fn int_not(move x: {int}) -> {int} {{ (~x) }}");
        println!("    fn int_shl_i32(move x: {int}, y: i32) -> {int} {{ x << y.to_u32() }}");
        println!("    fn int_shr_u32(move x: {int}, y: u32) -> {int} {{ x >> y }}");
        println!("    fn int_signed(move x: {int}) -> {signed} {{ x.to_{signed}() }}");
        println!("    fn is_nan(this: {float}) -> bool {{ {float}_is_nan(this) }}");
        println!(
            "    fn is_sign_negative(this: {float}) -> bool {{ {float}_is_sign_negative(this) }}"
        );
        println!(
            "    fn is_sign_positive(this: {float}) -> bool {{ !{float}_is_sign_negative(this) }}"
        );
        println!("    fn to_bits(this: {float}) -> {int} {{ {float}_to_bits(this) }}");
        println!("}}");
    }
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
    println!("impl BaTrait_images_generic_image_GenericImageView<Rgba<u8>> for TestView {{");
    println!("    fn dimensions(this: Self) -> (u32, u32) {{ test_view_dimensions(this) }}");
    println!("    fn get_pixel(this: Self, x: u32, y: u32) -> Rgba<u8> {{ test_view_pixel(this, x, y) }}\n}}");
    println!("test \"generic image view default methods\" {{");
    for (case, (w, h)) in [(7, 5), (0, 4), (3, 0)].into_iter().enumerate() {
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
    println!("impl BaTrait_imageops_colorops_ColorMap<u8> for TestMap {{}}");
    println!("test \"color map default methods\" {{");
    let map = TestMap;
    println!("    let m = TestMap {{  }}");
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

    println!("@derive(Copy)\npub struct TestDecoder {{  }}");
    println!(
        "fn test_prepare_image(mut this: TestDecoder) -> std.Result<DecoderPreparedImage, BaError0> {{"
    );
    println!(
        "    std.Result<DecoderPreparedImage, BaError0>.Ok(DecoderPreparedImage {{ layout: ImageLayout {{ color: ColorType.L8, width: 4, height: 3 }} }})"
    );
    println!("}}");
    println!("impl BaTrait_io_decoder_ImageDecoder for TestDecoder {{");
    println!(
        "    fn prepare_image(mut arg0: Self) -> std.Result<DecoderPreparedImage, BaError0> {{ test_prepare_image(mut arg0) }}\n}}"
    );
    println!("test \"decoder default methods\" {{");
    println!("    let d = TestDecoder {{  }}");
    let mut decoder = TestDecoder;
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

    println!("fn sample_error() -> BaError0 {{");
    println!(
        "    BaError0 {{ value: ImageError.Parameter {{ field0: ParameterError {{ kind: ParameterErrorKind.NoMoreData, underlying: Option<BaOpaqueError>.None }} }} }}"
    );
    println!("}}");
    println!(
        "@derive(Copy)\npub struct HeaderValues {{ values: [u32; 3], at: u32, fail_at: u32 }}"
    );
    println!("fn next_header_value(mut this: HeaderValues) -> std.Result<u32, BaError0> {{");
    println!("    if this.at == this.fail_at {{");
    println!("        std.Result<u32, BaError0>.Err(sample_error())");
    println!("    }} else {{");
    println!("        let i = this.at\n        this.at = this.at + 1");
    println!("        std.Result<u32, BaError0>.Ok(this.values[i])\n    }}\n}}");
    println!("impl BaTrait_codecs_pnm_decoder_HeaderReader for HeaderValues {{");
    println!(
        "    fn read_next_u32(mut arg0: Self) -> std.Result<u32, BaError0> {{ next_header_value(mut arg0) }}\n}}"
    );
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

pub fn json() {
    println!("@derive(Copy)\npub struct Trace {{ reject: bool }}");
    println!("@derive(Copy)\npub struct Seen {{ kind: u8, bits: u64 }}");
    println!("fn traced(t: Trace, kind: u8, bits: u64) -> std.Result<Seen, BaError0> {{");
    println!(
        "    if t.reject {{ std.Result<Seen, BaError0>.Err(BaError0 {{ value: error__Error_syntax(ErrorCode.ExpectedSomeValue, 7, 2) }}) }}"
    );
    println!("    else {{ std.Result<Seen, BaError0>.Ok(Seen {{ kind: kind, bits: bits }}) }}\n}}");
    println!("impl BaTrait_serde_de_Visitor<Seen> for Trace {{");
    for (name, arg, kind, bits) in [
        ("f64", ", arg1: f64", 3, "arg1.to_bits()"),
        (
            "i64",
            ", arg1: i64",
            2,
            "if arg1 < 0 { 18446744073709551615 - (0 - (arg1 + 1)).to_u64() } else { arg1.to_u64() }",
        ),
        ("u64", ", arg1: u64", 1, "arg1"),
        ("unit", "", 4, "0"),
    ] {
        println!(
            "    fn visit_{name}_error__Error(arg0: Self{arg}) -> std.Result<Seen, BaError0> {{ traced(arg0, {kind}, {bits}) }}"
        );
    }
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

pub fn image() {
    println!("@derive(Copy)\npub struct TestPixel {{ sample: u8 }}");
    println!("impl BaTrait_traits_Pixel<u8> for TestPixel {{ fn CHANNEL_COUNT() -> u8 {{ 1 }} }}");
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
