//! Runtime comparisons for external structural types, generated from pinned sources.
//! The oracle crate also needs the pinned versions of `either`, `num-bigint`,
//! `moxcms`, `pic-scale-safe`, `gif`, `jpeg-encoder` and `ravif` as direct
//! dependencies so private conversions can be extracted and executed unchanged.

include!("external_rust.rs");
include!("external_image.rs");
include!("external_imageproc.rs");

pub mod merge_original {
    use crate::size_hint::SizeHint;
    use either::Either;
    use itertools::EitherOrBoth;
    use std::cmp::Ordering;
    use std::marker::PhantomData;
    include!("external_itertools_merge.rs");
}

use black_white_original::{HasBlack, HasWhite};
use merge_original::{MergeFuncLR, OrderingOrBool};

fn blood_array<T: std::fmt::Debug>(values: &[T]) -> String {
    format!("{values:?}")
}

pub fn imageproc() {
    macro_rules! check {
        ($ty:ty, $label:literal, $blood:literal) => {{
            let black = <$ty as HasBlack>::black().0;
            let white = <$ty as HasWhite>::white().0;
            println!("test \"external {} black and white\" {{", $label);
            println!(
                "    assert image__{}__black().field0 == {}",
                $blood,
                blood_array(&black)
            );
            println!(
                "    assert image__{}__white().field0 == {}",
                $blood,
                blood_array(&white)
            );
            println!("}}");
        }};
    }
    check!(image::Luma<u8>, "Luma u8", "Luma_u8");
    check!(image::Luma<u16>, "Luma u16", "Luma_u16");
    check!(image::LumaA<u8>, "LumaA u8", "LumaA_u8");
    check!(image::LumaA<u16>, "LumaA u16", "LumaA_u16");
    check!(image::Rgb<u8>, "Rgb u8", "Rgb_u8");
    check!(image::Rgb<u16>, "Rgb u16", "Rgb_u16");
    check!(image::Rgba<u8>, "Rgba u8", "Rgba_u8");
    check!(image::Rgba<u16>, "Rgba u16", "Rgba_u16");

    let circles: [[i16; 16]; 4] = [
        [5; 16],
        [-2, 7, -2, 7, -2, 7, -2, 7, -2, 7, -2, 7, -2, 7, -2, 7],
        [9, 9, -1, -1, 9, 9, 9, -1, -1, -1, -1, -1, -1, -1, 9, 9],
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    ];
    for (index, circle) in circles.into_iter().enumerate() {
        for (length, threshold) in [(1u8, 4i16), (3, 4), (5, 8), (17, 0)] {
            let input = format!("{circle:?}");
            println!("test \"corner span {index} {length} {threshold}\" {{");
            println!("    let circle: [i16; 16] = {input}");
            println!(
                "    assert search_span(circle, {length}, {{ (x: i16) -> bool => x > {threshold} }}) == {}",
                search_span(&circle, length, |x| *x > threshold)
            );
            println!(
                "    assert has_bright_span(circle, {length}, {threshold}) == {}",
                has_bright_span(&circle, length, threshold)
            );
            println!(
                "    assert has_dark_span(circle, {length}, {threshold}) == {}",
                has_dark_span(&circle, length, threshold)
            );
            println!("}}");
        }
    }
}

pub fn rust() {
    let field = Rc::new(CustomFiniteField::new(17, 3));
    let rhs = CustomComplexNumber::new(2, 4, field.clone());
    let mut lhs = CustomComplexNumber::new(5, 6, field.clone());
    let constructor = "math__quadratic_residue__CustomComplexNumber";
    println!("test \"shared field after mutation and move\" {{");
    println!("    let field = math__quadratic_residue__CustomFiniteField_new(17, 3)");
    println!("    let lhs = {constructor}_new(5, 6, field.clone())");
    println!("    let rhs = {constructor}_new(2, 4, field.clone())");
    lhs.mult_other(&rhs);
    println!("    {constructor}_mult_other(mut lhs, rhs)");
    println!("    assert lhs.real == {}u64 && lhs.imag == {}u64", lhs.real, lhs.imag);
    lhs.mult_self();
    println!("    {constructor}_mult_self(mut lhs)");
    println!("    assert lhs.real == {}u64 && lhs.imag == {}u64", lhs.real, lhs.imag);
    for exponent in [0, 1, 6, 11] {
        let expected = CustomComplexNumber::fast_power(rhs.clone(), exponent);
        assert!(Rc::ptr_eq(&field, &expected.f));
        println!("    let result{exponent} = {constructor}_fast_power(rhs.clone(), {exponent})");
        println!("    assert result{exponent}.real == {}u64", expected.real);
        println!("    assert result{exponent}.imag == {}u64", expected.imag);
        println!("    assert result{exponent}.f.modulus == {}u64", expected.f.modulus);
    }
    println!("    assert rhs.real == {}u64 && rhs.imag == {}u64", rhs.real, rhs.imag);
    println!("}}");
    println!("test \"external Wrapping division\" {{");
    for n in [0u64, 1, u32::MAX as u64, u32::MAX as u64 + 1, u64::MAX] {
        let (low, high) = divide_u64(n);
        println!("    let d{n} = divide_u64({n})");
        println!(
            "    assert d{n}.0.field0 == {} && d{n}.1.field0 == {}",
            low.0, high.0
        );
    }
    println!("}}");

    let parse_error = "x".parse::<u32>().unwrap_err();
    let converted = <Ipv4Error as From<ParseIntError>>::from(parse_error);
    assert!(matches!(converted, Ipv4Error::ParseError));
    println!("test \"external ParseIntError conversion\" {{");
    println!(
        "    let pe = Ext_std__num__ParseIntError {{ kind: Ext_std__num__IntErrorKind.InvalidDigit }}"
    );
    println!("    assert conversions__ipv4_conversion__Ipv4Error_from(move pe) is .ParseError");
    println!("}}");

    let empty = MemTable::new();
    println!("test \"external BigUint memo table\" {{");
    println!(
        "    assert math__bell_numbers__MemTable_new().buffer.len() == {}",
        empty.buffer.len()
    );
    for (index, value) in [(0u64, 5u64), (1, u64::MAX)] {
        let mut table = MemTable {
            buffer: vec![BigUint::from(0u64), BigUint::from(1u64)],
        };
        table.set(index as usize, BigUint::from(value));
        assert_eq!(table.buffer[index as usize], BigUint::from(value));
        let inline = if value == 0 {
            "Option<u64>.None".to_string()
        } else {
            format!("Option<u64>.Some({value})")
        };
        println!(
            "    let zero{index} = Ext_math__binomial_coefficient__num_bigint__BigUint {{ data: Ext_math__binomial_coefficient__num_bigint__big_digit__BigDigits.Inline {{ field0: Option<u64>.None }} }}"
        );
        println!(
            "    let one{index} = Ext_math__binomial_coefficient__num_bigint__BigUint {{ data: Ext_math__binomial_coefficient__num_bigint__big_digit__BigDigits.Inline {{ field0: Option<u64>.Some(1) }} }}"
        );
        println!("    let table{index} = MemTable {{ buffer: [zero{index}, one{index}] }}");
        println!(
            "    let big{index} = Ext_math__binomial_coefficient__num_bigint__BigUint {{ data: Ext_math__binomial_coefficient__num_bigint__big_digit__BigDigits.Inline {{ field0: {inline} }} }}"
        );
        println!(
            "    math__bell_numbers__MemTable_set(mut table{index}, {index}, move big{index})"
        );
        println!(
            "    assert match table{index}.buffer[{index}].data {{ .Inline {{ field0: v }} => v.unwrap_or(0) == {value}, _ => false }}"
        );
    }
    println!("}}");
}

fn unit_variant<T: std::fmt::Debug>(value: T) -> String {
    format!("{value:?}")
}

fn filter_types() {
    use image::imageops::FilterType;
    use resize_original::convert_filter_type;
    println!("test \"external resampling conversion\" {{");
    for (input, blood) in [
        (FilterType::Nearest, "Nearest"),
        (FilterType::Triangle, "Triangle"),
        (FilterType::CatmullRom, "CatmullRom"),
        (FilterType::Gaussian, "Gaussian"),
        (FilterType::Lanczos3, "Lanczos3"),
    ] {
        let output = convert_filter_type(input);
        println!(
            "    assert convert_filter_type(FilterType.{blood}) is .{}",
            unit_variant(output)
        );
    }
    println!("}}");
}

fn avif() {
    use avif_original::ColorSpace;
    println!("test \"external ravif color conversion\" {{");
    for (input, blood) in [(ColorSpace::Srgb, "Srgb"), (ColorSpace::Bt709, "Bt709")] {
        let output = input.to_ravif();
        println!(
            "    assert codecs__avif__encoder__ColorSpace_to_ravif(ColorSpace.{blood}) is .{}",
            unit_variant(output)
        );
    }
    println!("}}");
}

fn gif_repeat() {
    use gif_original::Repeat;
    println!("test \"external GIF repeat conversion\" {{");
    for n in [0u16, 7, u16::MAX] {
        let output = Repeat::Finite(n).to_gif_enum();
        let gif::Repeat::Finite(expected) = output else {
            panic!("finite repeat changed shape")
        };
        println!(
            "    assert match codecs__gif__Repeat_to_gif_enum(Repeat.Finite {{ field0: {n} }}) {{ .Finite {{ field0: v }} => v == {expected}, _ => false }}"
        );
    }
    assert!(matches!(
        Repeat::Infinite.to_gif_enum(),
        gif::Repeat::Infinite
    ));
    println!("    assert codecs__gif__Repeat_to_gif_enum(Repeat.Infinite) is .Infinite");
    println!("}}");
}

fn jpeg() {
    use jpeg_original::{ChromaSubsampling, PixelDensity, PixelDensityUnit};
    println!("test \"external JPEG representations\" {{");
    for (input, blood) in [
        (ChromaSubsampling::S444, "S444"),
        (ChromaSubsampling::S422, "S422"),
        (ChromaSubsampling::S420, "S420"),
    ] {
        let output = input.to_encoder_repr();
        println!(
            "    assert codecs__jpeg__encoder__ChromaSubsampling_to_encoder_repr(ChromaSubsampling.{blood}) is .{}",
            unit_variant(output)
        );
    }
    for (case, unit) in [
        PixelDensityUnit::PixelAspectRatio,
        PixelDensityUnit::Inches,
        PixelDensityUnit::Centimeters,
    ]
    .into_iter()
    .enumerate()
    {
        let input = PixelDensity {
            density: (300 + case as u16, 72),
            unit,
        };
        let output = input.to_encoder_repr();
        println!(
            "    let d{case} = PixelDensity {{ density: ({}, 72), unit: PixelDensityUnit.{unit:?} }}",
            input.density.0
        );
        println!("    let o{case} = codecs__jpeg__encoder__PixelDensity_to_encoder_repr(d{case})");
        println!(
            "    assert o{case}.density == ({}, {}) && o{case}.unit is .{:?}",
            output.density.0, output.density.1, output.unit
        );
    }
    println!("}}");
}

fn moxcms() {
    use moxcms_original::{
        CicpColorPrimaries as Primaries, CicpMatrixCoefficients as Matrix,
        CicpTransferCharacteristics as Transfer,
    };
    println!("test \"external moxcms enum conversions\" {{");
    for (case, input) in [
        Primaries::SRgb,
        Primaries::Unspecified,
        Primaries::RgbM,
        Primaries::RgbB,
        Primaries::Bt601,
        Primaries::Rgb240m,
        Primaries::GenericFilm,
        Primaries::Rgb2020,
        Primaries::Xyz,
        Primaries::SmpteRp431,
        Primaries::SmpteRp432,
        Primaries::Industry22,
    ]
    .into_iter()
    .enumerate()
    {
        println!(
            "    assert metadata__cicp__CicpColorPrimaries_to_moxcms(CicpColorPrimaries.{input:?}) is .{}",
            unit_variant(input.to_moxcms())
        );
        let _ = case;
    }
    for input in [
        Transfer::Bt709,
        Transfer::Unspecified,
        Transfer::Bt470M,
        Transfer::Bt470BG,
        Transfer::Bt601,
        Transfer::Smpte240m,
        Transfer::Linear,
        Transfer::Log100,
        Transfer::LogSqrt,
        Transfer::Iec61966_2_4,
        Transfer::Bt1361,
        Transfer::SRgb,
        Transfer::Bt2020_10bit,
        Transfer::Bt2020_12bit,
        Transfer::Smpte2084,
        Transfer::Smpte428,
        Transfer::Bt2100Hlg,
    ] {
        println!(
            "    assert metadata__cicp__CicpTransferCharacteristics_to_moxcms(CicpTransferCharacteristics.{input:?}) is .{}",
            unit_variant(input.to_moxcms())
        );
    }
    for input in [
        Matrix::Identity,
        Matrix::Unspecified,
        Matrix::Bt709,
        Matrix::UsFCC,
        Matrix::Bt470BG,
        Matrix::Smpte170m,
        Matrix::Smpte240m,
        Matrix::YCgCo,
        Matrix::Bt2020NonConstant,
        Matrix::Bt2020Constant,
        Matrix::Smpte2085,
        Matrix::ChromaticityDerivedNonConstant,
        Matrix::ChromaticityDerivedConstant,
        Matrix::Bt2100,
        Matrix::IptPqC2,
        Matrix::YCgCoRe,
        Matrix::YCgCoRo,
    ] {
        let call = format!(
            "metadata__cicp__CicpMatrixCoefficients_to_moxcms(CicpMatrixCoefficients.{input:?})"
        );
        match input.to_moxcms() {
            Some(output) => println!(
                "    assert match {call} {{ .Some(v) => v is .{output:?}, .None => false }}"
            ),
            None => println!("    assert {call}.is_none()"),
        }
    }
    println!("}}");
}

fn moxcms_layout() {
    use moxcms_original::{ColorProfile, LayoutWithColor};
    let xyz = |p: moxcms::Xyzd| {
        format!(
            "Ext_moxcms__Xyzd {{ x: {:?}, y: {:?}, z: {:?} }}",
            p.x, p.y, p.z
        )
    };
    let curve = |c: &Option<moxcms::ToneReprCurve>| match c {
        Some(moxcms::ToneReprCurve::Parametric(values)) => values.clone(),
        _ => unreachable!(),
    };
    println!("test \"external moxcms layout mapping\" {{");
    println!("    let none: Option<Ext_moxcms__LutWarehouse> = .None");
    println!("    let text: Option<Ext_moxcms__ProfileText> = .None");
    println!("    let point: Option<Ext_moxcms__Xyzd> = .None");
    for (case, (rgb, layout)) in [
        (moxcms::ColorProfile::new_srgb(), LayoutWithColor::Rgb),
        (
            moxcms::ColorProfile::new_display_p3(),
            LayoutWithColor::Rgba,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let profile = ColorProfile { rgb };
        let (output, mapped) = profile.map_layout(layout);
        let input = &profile.rgb;
        println!("    let trc{case}: Vec<f32> = {:?}", curve(&input.red_trc));
        println!(
            "    let p{case} = ColorProfile {{ rgb: Ext_moxcms__ColorProfile {{ pcs: .{:?}, color_space: .{:?}, profile_class: .{:?}, rendering_intent: .{:?}, red_colorant: {}, green_colorant: {}, blue_colorant: {}, white_point: {}, black_point: point, media_white_point: point, luminance: point, measurement: .None, red_trc: .Some(Ext_moxcms__ToneReprCurve.Parametric {{ field0: trc{case} }}), green_trc: .None, blue_trc: .None, gray_trc: .None, cicp: .None, chromatic_adaptation: .None, lut_a_to_b_perceptual: none.clone(), lut_a_to_b_colorimetric: none.clone(), lut_a_to_b_saturation: none.clone(), lut_b_to_a_perceptual: none.clone(), lut_b_to_a_colorimetric: none.clone(), lut_b_to_a_saturation: none.clone(), gamut: none.clone(), copyright: text.clone(), description: text.clone(), device_manufacturer: text.clone(), device_model: text.clone(), char_target: text.clone(), viewing_conditions: .None, viewing_conditions_description: text.clone(), technology: .None, calibration_date: .None, creation_date_time: Ext_moxcms__ColorDateTime {{ year: 2024, month: 1, day_of_the_month: 2, hours: 3, minutes: 4, seconds: 5 }}, version_internal: .V4_3 }} }}",
            input.pcs,
            input.color_space,
            input.profile_class,
            input.rendering_intent,
            xyz(input.red_colorant),
            xyz(input.green_colorant),
            xyz(input.blue_colorant),
            xyz(input.white_point),
        );
        println!(
            "    let (q{case}, l{case}) = metadata__moxcms__ColorProfile_map_layout(p{case}, .{layout:?})"
        );
        println!("    assert l{case} is .{mapped:?}");
        println!(
            "    assert q{case}.pcs is .{:?} && q{case}.color_space is .{:?}",
            output.pcs, output.color_space
        );
        for (name, value) in [
            ("red_colorant", output.red_colorant),
            ("green_colorant", output.green_colorant),
            ("blue_colorant", output.blue_colorant),
            ("white_point", output.white_point),
        ] {
            for (axis, value) in [("x", value.x), ("y", value.y), ("z", value.z)] {
                println!(
                    "    assert q{case}.{name}.{axis}.to_bits() == {}",
                    value.to_bits()
                );
            }
        }
        for (i, value) in curve(&output.red_trc).into_iter().enumerate() {
            println!(
                "    assert match q{case}.red_trc {{ .Some(.Parametric {{ field0: v }}) => v[{i}].to_bits() == {}, _ => false }}",
                value.to_bits()
            );
        }
    }
    println!("}}");
}

fn image_error_conversion() {
    let mut allocation = Vec::<u8>::new();
    let error = allocation.try_reserve(usize::MAX).unwrap_err();
    let converted = image::ImageError::from(error);
    assert!(matches!(converted, image::ImageError::Limits(_)));
    println!("test \"external allocation error conversion\" {{");
    println!(
        "    let e = Ext_std__collections__TryReserveError {{ kind: Ext_std__collections__TryReserveErrorKind.CapacityOverflow }}"
    );
    println!("    let converted = error__ImageError_from_2(move e)");
    println!(
        "    assert match converted {{ .Limits {{ field0: err }} => err.kind is .InsufficientMemory, _ => false }}"
    );
    println!("}}");
}

use reader_original::{
    Format as MirrorFormat, ImageReaderOptions as OptionsMirror, SpecCompliance as MirrorSpec,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CopyReader(u8);

fn reader_options() {
    let mut custom = image::Limits::no_limits();
    custom.max_image_width = Some(11);
    custom.max_image_height = Some(13);
    custom.max_alloc = Some(17);
    let mut mirror = OptionsMirror {
        inner: CopyReader(7),
        format: None,
        limits: {
            let mut limits = image::Limits::no_limits();
            limits.max_image_width = Some(3);
            limits.max_image_height = Some(5);
            limits.max_alloc = Some(9);
            limits
        },
        spec_compliance: MirrorSpec::Lenient,
    };
    assert!(matches!(mirror.require_format(), Err(image::ImageError::Unsupported(_))));
    mirror.set_format(image::ImageFormat::Png);
    assert!(matches!(
        mirror.require_format(),
        Ok(MirrorFormat::BuiltIn(image::ImageFormat::Png))
    ));
    mirror.clear_format();
    assert!(mirror.format.is_none());
    mirror.limits(custom.clone());
    assert_eq!(mirror.limits.max_image_width, Some(11));
    mirror.no_limits();
    assert_eq!(mirror.limits.max_alloc, None);
    mirror.set_spec_compliance(MirrorSpec::Strict);
    assert_eq!(mirror.spec_compliance, MirrorSpec::Strict);
    assert_eq!(mirror.into_inner(), CopyReader(7));

    println!("@derive(Copy)\npub struct CopyReader {{ field0: u8 }}");
    println!("test \"external reader option updates\" {{");
    println!("    let o = ImageReaderOptions<CopyReader> {{");
    println!("        inner: CopyReader {{ field0: 7 }},");
    println!("        format: Option<Format>.None,");
    println!(
        "        limits: Limits {{ max_image_width: Option<u32>.Some(3), max_image_height: Option<u32>.Some(5), max_alloc: Option<u64>.Some(9) }},"
    );
    println!("        spec_compliance: SpecCompliance.Lenient");
    println!("    }}");
    let require = "try io__image_reader_type__ImageReaderOptions_R__require_format<CopyReader>(mut o)";
    println!("    assert match ({require}) {{ .Err(e) => e.value is .Unsupported, _ => false }}");
    println!(
        "    io__image_reader_type__ImageReaderOptions_R__set_format<CopyReader>(mut o, ImageFormat.Png)"
    );
    println!("    assert match ({require}) {{ .Ok(f) => match f {{ .BuiltIn {{ field0: kind }} => kind is .Png, _ => false }}, _ => false }}");
    println!(
        "    assert match o.format {{ .Some(f) => match f {{ .BuiltIn {{ field0: format }} => format is .Png, _ => false }}, .None => false }}"
    );
    println!("    io__image_reader_type__ImageReaderOptions_R__clear_format<CopyReader>(mut o)");
    println!("    assert o.format.is_none()");
    println!(
        "    io__image_reader_type__ImageReaderOptions_R__limits<CopyReader>(mut o, move Limits {{ max_image_width: Option<u32>.Some(11), max_image_height: Option<u32>.Some(13), max_alloc: Option<u64>.Some(17) }})"
    );
    println!(
        "    assert o.limits.max_image_width.unwrap_or(0) == 11 && o.limits.max_image_height.unwrap_or(0) == 13 && o.limits.max_alloc.unwrap_or(0) == 17"
    );
    println!("    io__image_reader_type__ImageReaderOptions_R__no_limits<CopyReader>(mut o)");
    println!(
        "    assert o.limits.max_image_width.is_none() && o.limits.max_image_height.is_none() && o.limits.max_alloc.is_none()"
    );
    println!(
        "    io__image_reader_type__ImageReaderOptions_R__set_spec_compliance<CopyReader>(mut o, SpecCompliance.Strict)"
    );
    println!("    assert o.spec_compliance is .Strict");
    println!(
        "    assert io__image_reader_type__ImageReaderOptions_R__into_inner<CopyReader>(move o).field0 == 7"
    );
    println!("}}");
}

pub fn image() {
    filter_types();
    avif();
    gif_repeat();
    jpeg();
    moxcms();
    moxcms_layout();
    image_error_conversion();
    reader_options();
}

#[derive(Clone, Copy, Debug)]
struct ExternalIter {
    values: [i32; 3],
    at: usize,
}

impl Iterator for ExternalIter {
    type Item = i32;
    fn next(&mut self) -> Option<Self::Item> {
        let value = *self.values.get(self.at)?;
        self.at += 1;
        Some(value)
    }
}

pub fn itertools() {
    println!("test \"external Either conversion\" {{");
    for (case, input) in [either::Either::Left(-5i32), either::Either::Right(9u32)]
        .into_iter()
        .enumerate()
    {
        let converted = itertools::EitherOrBoth::from(input);
        let blood_input = match input {
            either::Either::Left(x) => {
                format!("Ext_either__Either<i32, u32>.Left {{ field0: {x} }}")
            }
            either::Either::Right(y) => {
                format!("Ext_either__Either<i32, u32>.Right {{ field0: {y} }}")
            }
        };
        let check = match converted {
            itertools::EitherOrBoth::Left(x) => format!(".Left {{ field0: v }} => v == {x}"),
            itertools::EitherOrBoth::Right(y) => format!(".Right {{ field0: v }} => v == {y}"),
            itertools::EitherOrBoth::Both(..) => "_ => false".into(),
        };
        println!("    let e{case} = {blood_input}");
        println!(
            "    assert match either_or_both__EitherOrBoth_A__B__from<i32, u32>(e{case}) {{ {check}, _ => false }}"
        );
    }
    println!("}}");

    type Cmp = fn(&i32, &u32) -> bool;
    let left = <MergeFuncLR<Cmp, bool> as OrderingOrBool<i32, u32>>::left(-6);
    let right = <MergeFuncLR<Cmp, bool> as OrderingOrBool<i32, u32>>::right(8);
    assert!(matches!(left, either::Either::Left(-6)));
    assert!(matches!(right, either::Either::Right(8)));
    println!("test \"external merge constructors\" {{");
    println!(
        "    assert match merge_join__MergeFuncLR_F__bool__left<i32, u32, i32>(-6) {{ .Left {{ field0: v }} => v == -6, _ => false }}"
    );
    println!(
        "    assert match merge_join__MergeFuncLR_F__bool__right<i32, u32, i32>(8) {{ .Right {{ field0: v }} => v == 8, _ => false }}"
    );
    println!("}}");

    use itertools::traits::IteratorIndex;
    let iter = ExternalIter {
        values: [3, 5, 8],
        at: 0,
    };
    let returned = (..).index(iter);
    assert_eq!(returned.values, [3, 5, 8]);
    assert_eq!(returned.at, 0);
    println!("@derive(Copy)\npub struct ExternalIter {{ values: [i32; 3], at: u64 }}");
    println!("test \"external RangeFull index\" {{");
    println!("    let it = ExternalIter {{ values: [3, 5, 8], at: 0 }}");
    println!(
        "    let out = std__ops__RangeFull_index<ExternalIter>(Ext_std__ops__RangeFull {{ }}, it)"
    );
    println!("    assert out.values[0] == 3 && out.values[2] == 8 && out.at == 0");
    println!("}}");
}
