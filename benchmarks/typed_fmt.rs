//! Runtime comparison for translated fmt bodies: prints Blood tests whose
//! expected strings are computed by the original Rust code, extracted verbatim
//! from the pinned crates into fmt_sources.rs by typed_helpers.sh.
use crate::fmt_sources::*;
use std::fmt::Write as _;

fn esc(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '$' => out.push_str("$$"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\u{{{:x}}}", c as u32))
            }
            c => out.push(c),
        }
    }
    out
}

fn unit_enum_tests(
    out: &mut String,
    title: &str,
    port_fn: &str,
    instances: &[(&str, String)],
) {
    writeln!(out, "test \"fmt {title} byte exact\" {{").unwrap();
    for (variant, expected) in instances {
        writeln!(out, "    assert {port_fn}(.{variant}) == \"{}\"", esc(expected)).unwrap();
    }
    writeln!(out, "}}").unwrap();
}

macro_rules! variants {
    ($out:ident, $title:expr, $port_fn:expr, $ty:ty, [$($v:ident),+ $(,)?]) => {
        unit_enum_tests(&mut $out, $title, $port_fn, &[
            $((stringify!($v).to_string(), format!("{}", <$ty>::$v))),+
        ].iter().map(|(n, e)| (n.as_str(), e.clone())).collect::<Vec<_>>())
    };
}

pub fn algorithms() {
    let mut out = String::new();
    variants!(out, "PressureUnit", "conversions__pressure__PressureUnit_fmt", pressure::PressureUnit,
        [Pascal, Kilopascal, Megapascal, Gigapascal, Hectopascal, Atmosphere,
         TechnicalAtmosphere, TotalAtmosphere, Torr, Millitorr, Bar, Millibar,
         Psi, Ksi, OunceForcePerSquareInch, Barad, Pieze, MillimeterMercury,
         CentimeterMercury, InchMercury, MillimeterWater, CentimeterWater,
         InchWater, MeterSeawater, FootSeawater]);
    variants!(out, "SpeedUnit", "conversions__speed__SpeedUnit_fmt", speed::SpeedUnit,
        [KilometersPerHour, MetersPerSecond, MilesPerHour, Knot, FeetPerSecond, Mach, SpeedOfLight]);
    variants!(out, "WeightUnit", "conversions__weight__WeightUnit_fmt", weight::WeightUnit,
        [Gigatonne, Megatonne, MetricTon, Kilogram, Gram, Milligram, Microgram,
         Nanogram, Picogram, LongTon, ShortTon, Hundredweight, Quarter, Stone,
         Pound, Ounce, Dram, Grain, TroyPound, TroyOunce, Pennyweight, Carat, AtomicMassUnit]);
    variants!(out, "MetricLengthUnit", "conversions__order_of_magnitude_conversion__MetricLengthUnit_fmt", order::MetricLengthUnit,
        [Meter, Kilometer, Megameter, Gigameter, Terameter, Petameter, Exameter, Zettameter, Yottameter]);

    writeln!(out, "test \"fmt lz77 Token byte exact\" {{").unwrap();
    for (o, l) in [(0u64, 0u64), (1, 1), (u64::MAX, u64::MAX), (65535, 258), (u64::MAX - 1, 0)] {
        for ind in ['a', 'λ', '😀'] {
            let t = lz77::Token { offset: o as usize, length: l as usize, indicator: ind };
            writeln!(out, "    assert compression__lz77__Token_fmt(Token {{ offset: {o}u64, length: {l}u64, indicator: {}u32 }}) == \"{}\"", ind as u32, esc(&format!("{t}"))).unwrap();
        }
    }
    writeln!(out, "}}").unwrap();

    writeln!(out, "test \"fmt Ipv4Error byte exact\" {{").unwrap();
    writeln!(out, "    assert conversions__ipv4_conversion__Ipv4Error_fmt(.InvalidFormat) == \"{}\"", esc(&format!("{}", ipv4::Ipv4Error::InvalidFormat))).unwrap();
    for o in [0u32, 255, 256, u32::MAX] {
        writeln!(out, "    assert conversions__ipv4_conversion__Ipv4Error_fmt(.InvalidOctet {{ field0: {o}u32 }}) == \"{}\"", esc(&format!("{}", ipv4::Ipv4Error::InvalidOctet(o)))).unwrap();
    }
    writeln!(out, "    assert conversions__ipv4_conversion__Ipv4Error_fmt(.InvalidDecimal) == \"{}\"", esc(&format!("{}", ipv4::Ipv4Error::InvalidDecimal))).unwrap();
    writeln!(out, "}}").unwrap();

    variants!(out, "SVCError", "machine_learning__support_vector_classifier__SVCError_fmt", svc::SVCError,
        [InvalidGamma, InvalidRegularization, EmptyData, MismatchedDimensions]);

    writeln!(out, "test \"fmt NodeNotInGraph byte exact\" {{").unwrap();
    writeln!(out, "    assert data_structures__graph__NodeNotInGraph_fmt(NodeNotInGraph {{ }}) == \"{}\"", esc(&format!("{}", graph::NodeNotInGraph))).unwrap();
    writeln!(out, "}}").unwrap();

    writeln!(out, "test \"fmt all_rotations byte exact\" {{").unwrap();
    for inp in ["ab", "abc", "x"] {
        for (i, r) in all_rotations(inp).iter().enumerate() {
            writeln!(out, "    assert all_rotations(\"{inp}\")[{i}u64] == \"{}\"", esc(r)).unwrap();
        }
    }
    writeln!(out, "}}").unwrap();
    print!("{out}");
}

pub fn image() {
    let mut out = String::new();
    variants!(out, "ChannelWidthError", "codecs__bmp__decoder__ChannelWidthError_fmt", image_types::ChannelWidthError,
        [Rgb, Rle8, Rle4, Rle24, Bitfields]);
    variants!(out, "LineType", "codecs__hdr__decoder__LineType_fmt", image_types::LineType,
        [Exposure, Pixaspect, Colorcorr, DimensionsHeight, DimensionsWidth]);
    variants!(out, "IcoEntryImageFormat", "codecs__ico__decoder__IcoEntryImageFormat_fmt", image_types::IcoEntryImageFormat,
        [Png, Bmp]);
    variants!(out, "PnmHeaderLine", "codecs__pnm__decoder__PnmHeaderLine_fmt", image_types::PnmHeaderLine,
        [Height, Width, Depth, Maxval]);

    writeln!(out, "test \"fmt bmp DecoderError byte exact\" {{").unwrap();
    use image_types::{ChannelWidthError as CW, DecoderError as DE};
    let fixed: [(String, DE); 6] = [
        ("CorruptRleData".into(), DE::CorruptRleData),
        ("BitfieldMaskNonContiguous".into(), DE::BitfieldMaskNonContiguous),
        ("BitfieldMaskInvalid".into(), DE::BitfieldMaskInvalid),
        ("BmpSignatureInvalid".into(), DE::BmpSignatureInvalid),
        ("MoreThanOnePlane".into(), DE::MoreThanOnePlane),
        ("InvalidHeight".into(), DE::InvalidHeight),
    ];
    for (name, v) in fixed {
        writeln!(out, "    assert codecs__bmp__decoder__DecoderError_fmt(.{name}) == \"{}\"", esc(&format!("{v}"))).unwrap();
    }
    for bb in [0u32, 16, 32, u32::MAX] {
        writeln!(out, "    assert codecs__bmp__decoder__DecoderError_fmt(.BitfieldMaskMissing {{ field0: {bb}u32 }}) == \"{}\"", esc(&format!("{}", DE::BitfieldMaskMissing(bb)))).unwrap();
        writeln!(out, "    assert codecs__bmp__decoder__DecoderError_fmt(.BitfieldMasksMissing {{ field0: {bb}u32 }}) == \"{}\"", esc(&format!("{}", DE::BitfieldMasksMissing(bb)))).unwrap();
    }
    for (tp, tpname) in [(CW::Rgb, "Rgb"), (CW::Bitfields, "Bitfields")] {
        for n in [0u16, 1, 16, u16::MAX] {
            writeln!(out, "    assert codecs__bmp__decoder__DecoderError_fmt(.InvalidChannelWidth {{ field0: ChannelWidthError.{tpname}, field1: {n}u16 }}) == \"{}\"", esc(&format!("{}", DE::InvalidChannelWidth(tp, n)))).unwrap();
        }
    }
    for w in [0i32, -1, i32::MIN] {
        writeln!(out, "    assert codecs__bmp__decoder__DecoderError_fmt(.NegativeWidth {{ field0: {w}i32 }}) == \"{}\"", esc(&format!("{}", DE::NegativeWidth(w)))).unwrap();
    }
    for (w, h) in [(0i32, 0i32), (i32::MAX, i32::MAX)] {
        writeln!(out, "    assert codecs__bmp__decoder__DecoderError_fmt(.ImageTooLarge {{ field0: {w}i32, field1: {h}i32 }}) == \"{}\"", esc(&format!("{}", DE::ImageTooLarge(w, h)))).unwrap();
    }
    for t in [0u32, 4, u32::MAX] {
        writeln!(out, "    assert codecs__bmp__decoder__DecoderError_fmt(.ImageTypeInvalidForTopDown {{ field0: {t}u32 }}) == \"{}\"", esc(&format!("{}", DE::ImageTypeInvalidForTopDown(t)))).unwrap();
        writeln!(out, "    assert codecs__bmp__decoder__DecoderError_fmt(.ImageTypeUnknown {{ field0: {t}u32 }}) == \"{}\"", esc(&format!("{}", DE::ImageTypeUnknown(t)))).unwrap();
        writeln!(out, "    assert codecs__bmp__decoder__DecoderError_fmt(.HeaderTooSmall {{ field0: {t}u32 }}) == \"{}\"", esc(&format!("{}", DE::HeaderTooSmall(t)))).unwrap();
    }
    for (c, b) in [(0u32, 0u16), (u32::MAX, u16::MAX)] {
        writeln!(out, "    assert codecs__bmp__decoder__DecoderError_fmt(.PaletteSizeExceeded {{ colors_used: {c}u32, bit_count: {b}u16 }}) == \"{}\"", esc(&format!("{}", DE::PaletteSizeExceeded { colors_used: c, bit_count: b }))).unwrap();
    }
    writeln!(out, "    assert codecs__bmp__decoder__DecoderError_fmt(.MetadataNotRead) == \"{}\"", esc(&format!("{}", DE::MetadataNotRead))).unwrap();
    writeln!(out, "}}").unwrap();

    writeln!(out, "test \"fmt jpeg EncoderError byte exact\" {{").unwrap();
    for (w, h) in [(0u32, 0u32), (1, 65535), (u32::MAX, u32::MAX)] {
        writeln!(out, "    assert codecs__jpeg__encoder__EncoderError_fmt(.InvalidSize {{ field0: {w}u32, field1: {h}u32 }}) == \"{}\"", esc(&format!("{}", image_types::JpegEncoderError::InvalidSize(w, h)))).unwrap();
    }
    writeln!(out, "}}").unwrap();

    writeln!(out, "test \"fmt tga EncoderError byte exact\" {{").unwrap();
    for s in [0u32, 1, u32::MAX] {
        writeln!(out, "    assert codecs__tga__encoder__EncoderError_fmt(.WidthInvalid {{ field0: {s}u32 }}) == \"{}\"", esc(&format!("{}", image_types::TgaEncoderError::WidthInvalid(s)))).unwrap();
        writeln!(out, "    assert codecs__tga__encoder__EncoderError_fmt(.HeightInvalid {{ field0: {s}u32 }}) == \"{}\"", esc(&format!("{}", image_types::TgaEncoderError::HeightInvalid(s)))).unwrap();
    }
    for (w, h) in [(0u32, 0u32), (u32::MAX, 1)] {
        writeln!(out, "    assert codecs__tga__encoder__EncoderError_fmt(.Empty {{ field0: {w}u32, field1: {h}u32 }}) == \"{}\"", esc(&format!("{}", image_types::TgaEncoderError::Empty(w, h)))).unwrap();
    }
    writeln!(out, "}}").unwrap();

    writeln!(out, "test \"fmt pnm ErrorDataSource byte exact\" {{").unwrap();
    for (line, lname) in [(image_types::PnmHeaderLine::Height, "Height"), (image_types::PnmHeaderLine::Maxval, "Maxval")] {
        writeln!(out, "    assert codecs__pnm__decoder__ErrorDataSource_fmt(.Line {{ field0: PnmHeaderLine.{lname} }}) == \"{}\"", esc(&format!("{}", image_types::ErrorDataSource::Line(line)))).unwrap();
    }
    writeln!(out, "    assert codecs__pnm__decoder__ErrorDataSource_fmt(.Preamble) == \"{}\"", esc(&format!("{}", image_types::ErrorDataSource::Preamble))).unwrap();
    writeln!(out, "    assert codecs__pnm__decoder__ErrorDataSource_fmt(.Sample) == \"{}\"", esc(&format!("{}", image_types::ErrorDataSource::Sample))).unwrap();
    writeln!(out, "}}").unwrap();

    writeln!(out, "test \"fmt LimitError byte exact\" {{").unwrap();
    for (kind, kn) in [(image_types::LimitErrorKind::InsufficientMemory, "InsufficientMemory"), (image_types::LimitErrorKind::DimensionError, "DimensionError")] {
        let v = image_types::LimitError { kind };
        writeln!(out, "    assert error__LimitError_fmt(LimitError {{ kind: LimitErrorKind.{kn} }}) == \"{}\"", esc(&format!("{v}"))).unwrap();
    }
    let unsup = image_types::LimitError { kind: image_types::LimitErrorKind::Unsupported { limits: image_types::Limits { max_image_width: Some(u32::MAX), max_image_height: None, max_alloc: Some(u64::MAX) }, supported: image_types::LimitSupport {} } };
    writeln!(out, "    assert error__LimitError_fmt(LimitError {{ kind: LimitErrorKind.Unsupported {{ limits: Limits {{ max_image_width: Option<u32>.Some(4294967295u32), max_image_height: Option<u32>.None, max_alloc: Option<u64>.Some(18446744073709551615u64) }}, supported: LimitSupport {{ }} }} }}) == \"{}\"", esc(&format!("{unsup}"))).unwrap();
    writeln!(out, "}}").unwrap();
    print!("{out}");
}

pub fn json() {
    let mut out = String::new();
    writeln!(out, "test \"fmt serde expecting byte exact\" {{").unwrap();
    for (fnname, text) in serde_expecting_texts() {
        writeln!(out, "    assert {fnname} == \"{}\"", esc(&text)).unwrap();
    }
    writeln!(out, "}}").unwrap();
    print!("{out}");
}

pub fn imageproc() {
    let mut out = String::new();
    writeln!(out, "test \"fmt colored byte exact\" {{").unwrap();
    for (name, c) in [("Red", imageproc_types::Color::Red), ("Green", imageproc_types::Color::Green), ("Cyan", imageproc_types::Color::Cyan), ("Yellow", imageproc_types::Color::Yellow)] {
        writeln!(out, "    assert colored(\"hi\", Color.{name}) == \"{}\"", esc(&imageproc_types::colored("hi", c))).unwrap();
    }
    writeln!(out, "}}").unwrap();
    print!("{out}");
}

fn debug_unit_tests(
    out: &mut String,
    title: &str,
    port_fn: &str,
    instances: Vec<(&str, String)>,
) {
    writeln!(out, "test \"fmt debug {title} byte exact\" {{").unwrap();
    for (variant, expected) in instances {
        writeln!(out, "    assert {port_fn}(.{variant}) == \"{}\"", esc(&expected)).unwrap();
    }
    writeln!(out, "}}").unwrap();
}

macro_rules! dbg_list {
    ($ty:ty, [$($v:ident),+ $(,)?]) => {
        vec![
            $((stringify!($v), format!("{:?}", <$ty>::$v))),+
        ]
    };
}

pub fn debug_algorithms() {
    let mut out = String::new();
    debug_unit_tests(
        &mut out,
        "SVCError",
        "machine_learning__support_vector_classifier__SVCError_fmt_debug",
        dbg_list!(svc::SVCError, [InvalidGamma, InvalidRegularization, EmptyData, MismatchedDimensions]),
    );
    print!("{out}");
}

pub fn debug_log() {
    let mut out = String::new();
    use debug_types::{Level, LevelFilter};
    debug_unit_tests(&mut out, "Level", "Level_fmt_debug",
        dbg_list!(Level, [Error, Warn, Info, Debug, Trace]));
    debug_unit_tests(&mut out, "LevelFilter", "LevelFilter_fmt_debug",
        dbg_list!(LevelFilter, [Off, Error, Warn, Info, Debug, Trace]));
    print!("{out}");
}

pub fn debug_json() {
    let mut out = String::new();
    use debug_types::Category;
    debug_unit_tests(&mut out, "Category", "error__Category_fmt_debug",
        dbg_list!(Category, [Io, Syntax, Data, Eof]));
    print!("{out}");
}

pub fn debug_imageproc() {
    let mut out = String::new();
    use debug_types::{BorderType, Interpolation, Norm, Orientation};
    debug_unit_tests(&mut out, "Norm", "distance_transform__Norm_fmt_debug",
        dbg_list!(Norm, [L1, L2, LInf]));
    debug_unit_tests(&mut out, "BorderType", "contours__BorderType_fmt_debug",
        dbg_list!(BorderType, [Outer, Hole]));
    debug_unit_tests(&mut out, "Interpolation", "geometric_transformations__Interpolation_fmt_debug",
        dbg_list!(Interpolation, [Nearest, Bilinear, Bicubic]));
    debug_unit_tests(&mut out, "Orientation", "geometry__Orientation_fmt_debug",
        dbg_list!(Orientation, [Collinear, Clockwise, CounterClockwise]));
    writeln!(out, "test \"fmt debug TestPair byte exact\" {{").unwrap();
    for (x, y) in [(0u32, 0u32), (u32::MAX, 1u32), (7u32, 13u32)] {
        let pair = debug_types::TestPair {
            p0: debug_types::Point { x, y },
            p1: debug_types::Point { x: y, y: x },
        };
        writeln!(
            out,
            "    assert binary_descriptors__brief__TestPair_fmt_debug(TestPair {{ p0: Point {{ x: {x}u32, y: {y}u32 }}, p1: Point {{ x: {y}u32, y: {x}u32 }} }}) == \"{}\"",
            esc(&format!("{:?}", pair))
        )
        .unwrap();
    }
    writeln!(out, "}}").unwrap();
    print!("{out}");
}

pub fn debug_libm() {
    let mut out = String::new();
    use debug_types::Round;
    debug_unit_tests(&mut out, "Round", "math__support__env__Round_fmt_debug",
        dbg_list!(Round, [Nearest, Negative, Positive, Zero]));
    writeln!(out, "test \"fmt debug Status byte exact\" {{").unwrap();
    for bits in [0u8, 1u8, 63u8, u8::MAX] {
        let status = debug_types::Status(bits);
        writeln!(
            out,
            "    assert math__support__env__Status_fmt_debug(Status {{ field0: {bits}u8 }}) == \"{}\"",
            esc(&format!("{:?}", status))
        )
        .unwrap();
    }
    writeln!(out, "}}").unwrap();
    print!("{out}");
}

pub fn debug_image() {
    let mut out = String::new();
    use debug_types::ChromaSubsampling;
    debug_unit_tests(&mut out, "ChromaSubsampling", "codecs__jpeg__encoder__ChromaSubsampling_fmt_debug",
        dbg_list!(ChromaSubsampling, [S444, S422, S420]));
    print!("{out}");
}
pub fn debug_itertools() {
    let mut out = String::new();
    use itertools_debug::{DedupEq, DedupKey, DedupPred2CoalescePred, NoCount, WithCount};
    writeln!(out, "test \"fmt debug itertools byte exact\" {{").unwrap();
    let dedup_eq = format!("{:?}", DedupEq);
    writeln!(out, "    assert adaptors__coalesce__DedupEq_fmt_debug(DedupEq {{  }}) == \"{}\"", esc(&dedup_eq)).unwrap();
    let no_count = format!("{:?}", NoCount);
    writeln!(out, "    assert adaptors__coalesce__NoCount_fmt_debug(NoCount {{  }}) == \"{}\"", esc(&no_count)).unwrap();
    let with_count = format!("{:?}", WithCount);
    writeln!(out, "    assert adaptors__coalesce__WithCount_fmt_debug(WithCount {{  }}) == \"{}\"", esc(&with_count)).unwrap();
    let key = format!("{:?}", DedupKey(3i32));
    writeln!(out, "    assert adaptors__coalesce__DedupKey_F__fmt_debug(DedupKey {{ field0: 3i32 }}) == \"{}\"", esc(&key)).unwrap();
    let pred = format!("{:?}", DedupPred2CoalescePred(7i32));
    writeln!(out, "    assert adaptors__coalesce__DedupPred2CoalescePred_DP__fmt_debug(DedupPred2CoalescePred {{ field0: 7i32 }}) == \"{}\"", esc(&pred)).unwrap();
    use itertools_debug::{ByFn, GroupingMapFn, MapSpecialCaseFnOk, MapSpecialCaseFnUpdate};
    let msok = format!("{:?}", MapSpecialCaseFnOk(11i32));
    writeln!(out, "    assert adaptors__map__MapSpecialCaseFnOk_F__fmt_debug(MapSpecialCaseFnOk {{ field0: 11i32 }}) == \"{}\"", esc(&msok)).unwrap();
    let msu = format!("{:?}", MapSpecialCaseFnUpdate(13i32));
    writeln!(out, "    assert adaptors__map__MapSpecialCaseFnUpdate_U__fmt_debug(MapSpecialCaseFnUpdate {{ field0: 13i32 }}) == \"{}\"", esc(&msu)).unwrap();
    let byfn = format!("{:?}", ByFn(17i32));
    writeln!(out, "    assert duplicates_impl__private__ByFn_F__fmt_debug(ByFn {{ field0: 17i32 }}) == \"{}\"", esc(&byfn)).unwrap();
    let gmf = format!("{:?}", GroupingMapFn(19i32));
    writeln!(out, "    assert grouping_map__GroupingMapFn_F__fmt_debug(GroupingMapFn {{ field0: 19i32 }}) == \"{}\"", esc(&gmf)).unwrap();
    writeln!(out, "}}").unwrap();
    print!("{out}");
}

pub fn debug_image_errors() {
    let mut out = String::new();
    use image_errors_debug::{ExtendedColorType, NormalForm, NormalFormRequiredError, TryFromExtendedColorError};
    writeln!(out, "test \"fmt debug image errors byte exact\" {{").unwrap();
    for variant in [
        ("A8", ExtendedColorType::A8),
        ("Rgb8", ExtendedColorType::Rgb8),
        ("YCbCr8", ExtendedColorType::YCbCr8),
    ] {
        let err = TryFromExtendedColorError { was: variant.1 };
        let display = format!("{}", err);
        let debug = format!("{:?}", err);
        writeln!(
            out,
            "    assert error__TryFromExtendedColorError_fmt(TryFromExtendedColorError {{ was: .{} }}) == \"{}\"",
            variant.0,
            esc(&display)
        )
        .unwrap();
        writeln!(
            out,
            "    assert error__TryFromExtendedColorError_fmt_debug(TryFromExtendedColorError {{ was: .{} }}) == \"{}\"",
            variant.0,
            esc(&debug)
        )
        .unwrap();
    }
    for (name, form) in [
        ("Unaliased", NormalForm::Unaliased),
        ("RowMajorPacked", NormalForm::RowMajorPacked),
    ] {
        let err = NormalFormRequiredError(form);
        let display = format!("{}", err);
        writeln!(
            out,
            "    assert images__flat___impl_std__convert__From_images__flat__Error__for_error__ImageError___from__NormalFormRequiredError_fmt(NormalFormRequiredError {{ field0: .{name} }}) == \"{}\"",
            esc(&display)
        )
        .unwrap();
    }
    use image_errors_debug::{ColorType, Error as FlatError};
    let flat_cases: [(String, String); 4] = [
        ("TooLarge".to_string(), format!("{}", FlatError::TooLarge)),
        (
            "NormalFormRequired { field0: .ColumnMajorPacked }".to_string(),
            format!("{}", FlatError::NormalFormRequired(NormalForm::ColumnMajorPacked)),
        ),
        (
            "ChannelCountMismatch { field0: 3u8, field1: 4u8 }".to_string(),
            format!("{}", FlatError::ChannelCountMismatch(3u8, 4u8)),
        ),
        (
            "WrongColor { field0: .Rgb8 }".to_string(),
            format!("{}", FlatError::WrongColor(ColorType::Rgb8)),
        ),
    ];
    for (construct, display) in flat_cases {
        writeln!(
            out,
            "    assert images__flat__Error_fmt(Error.{}) == \"{}\"",
            construct,
            esc(&display)
        )
        .unwrap();
    }
    writeln!(out, "}}").unwrap();
    print!("{out}");
}
pub fn forward_pad_log() {
    let mut out = String::new();
    use fmt_forward_types::{Level, LevelFilter};
    writeln!(out, "test \"fmt forward pad log byte exact\" {{").unwrap();
    for (name, text) in [
        ("Error", format!("{}", Level::Error)),
        ("Warn", format!("{}", Level::Warn)),
        ("Info", format!("{}", Level::Info)),
        ("Debug", format!("{}", Level::Debug)),
        ("Trace", format!("{}", Level::Trace)),
    ] {
        writeln!(out, "    assert Level_fmt(Level.{name}) == \"{}\"", esc(&text)).unwrap();
    }
    for (name, text) in [
        ("Off", format!("{}", LevelFilter::Off)),
        ("Error", format!("{}", LevelFilter::Error)),
        ("Info", format!("{}", LevelFilter::Info)),
        ("Trace", format!("{}", LevelFilter::Trace)),
    ] {
        writeln!(out, "    assert LevelFilter_fmt(LevelFilter.{name}) == \"{}\"", esc(&text)).unwrap();
    }
    writeln!(out, "}}").unwrap();
    print!("{out}");
}

pub fn forward_regex() {
    let mut out = String::new();
    use fmt_forward_types::RegexError;
    writeln!(out, "test \"fmt forward regex byte exact\" {{").unwrap();
    for (construct, text) in [
        (
            "CompiledTooBig { field0: 18446744073709551615u64 }".to_string(),
            format!("{}", RegexError::CompiledTooBig(usize::MAX)),
        ),
        (
            "CompiledTooBig { field0: 0u64 }".to_string(),
            format!("{}", RegexError::CompiledTooBig(0)),
        ),
        (
            "Syntax { field0: \"unclosed group near 3\".clone() }".to_string(),
            format!("{}", RegexError::Syntax("unclosed group near 3".to_string())),
        ),
        (
            "Syntax { field0: \"\".clone() }".to_string(),
            format!("{}", RegexError::Syntax(String::new())),
        ),
    ] {
        writeln!(out, "    assert error__Error_fmt(Error.{}) == \"{}\"", construct, esc(&text)).unwrap();
    }
    writeln!(out, "}}").unwrap();
    print!("{out}");
}

pub fn forward_image_ico() {
    let mut out = String::new();
    use fmt_forward_types::IcoDecoderError;
    use image_types::IcoEntryImageFormat;
    writeln!(out, "test \"fmt forward image ico byte exact\" {{").unwrap();
    let mut cases: Vec<(String, String)> = vec![
        ("NoEntries".to_string(), format!("{}", IcoDecoderError::NoEntries)),
        (
            "IcoEntryTooManyPlanesOrHotspot".to_string(),
            format!("{}", IcoDecoderError::IcoEntryTooManyPlanesOrHotspot),
        ),
        (
            "IcoEntryTooManyBitsPerPixelOrHotspot".to_string(),
            format!("{}", IcoDecoderError::IcoEntryTooManyBitsPerPixelOrHotspot),
        ),
        ("PngShorterThanHeader".to_string(), format!("{}", IcoDecoderError::PngShorterThanHeader)),
        ("PngNotRgba".to_string(), format!("{}", IcoDecoderError::PngNotRgba)),
        ("InvalidDataSize".to_string(), format!("{}", IcoDecoderError::InvalidDataSize)),
    ];
    for (format, entry, image) in [
        (IcoEntryImageFormat::Png, (0u16, 0u16), (0u32, 0u32)),
        (IcoEntryImageFormat::Bmp, (65535u16, 1u16), (4294967295u32, 7u32)),
    ] {
        let fname = match format {
            IcoEntryImageFormat::Png => "Png",
            _ => "Bmp",
        };
        let err = IcoDecoderError::ImageEntryDimensionMismatch { format, entry, image };
        cases.push((
            format!(
                "ImageEntryDimensionMismatch {{ format: IcoEntryImageFormat.{}, entry: ({}u16, {}u16), image: ({}u32, {}u32) }}",
                fname, entry.0, entry.1, image.0, image.1
            ),
            format!("{}", err),
        ));
    }
    for (construct, text) in cases {
        writeln!(
            out,
            "    assert codecs__ico__decoder__DecoderError_fmt(DecoderError_3.{}) == \"{}\"",
            construct,
            esc(&text)
        )
        .unwrap();
    }
    writeln!(out, "}}").unwrap();
    print!("{out}");
}
