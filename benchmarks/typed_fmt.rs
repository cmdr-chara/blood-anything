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
