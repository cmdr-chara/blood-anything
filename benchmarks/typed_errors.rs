pub mod json_errors {
    use serde_json::error::Category;
    use std::io;
    include!("json_private.rs");

    fn error_code(error: &Error) -> &'static str {
        match error.err.code {
            ErrorCode::KeyMustBeAString => "KeyMustBeAString",
            ErrorCode::FloatKeyMustBeFinite => "FloatKeyMustBeFinite",
            _ => panic!("unexpected key error"),
        }
    }

    fn key(method: &str, args: &str, expected: Result<String, Error>) {
        let check = match expected {
            Ok(text) => format!(".Ok(v) => v == {text:?}"),
            Err(e) => format!(
                ".Err(e) => match e.value.err.code {{ .{} => true, _ => false }}",
                error_code(&e)
            ),
        };
        println!(
            "    assert match (try value__ser__MapKeySerializer_serialize_{method}(move MapKeySerializer_2 {{}}{args})) {{ {check}, _ => false }}"
        );
    }

    pub fn compare() {
        use ErrorCode::*;
        let cases = [
            (Message("data".into()), "Message { field0: \"data\" }"),
            (
                Io(io::Error::other("read")),
                "Io { field0: BaOpaqueIoError { handle: 42 } }",
            ),
            (ExpectedColon, "ExpectedColon"),
            (EofWhileParsingString, "EofWhileParsingString"),
            (EofWhileParsingObject, "EofWhileParsingObject"),
            (EofWhileParsingList, "EofWhileParsingList"),
            (EofWhileParsingValue, "EofWhileParsingValue"),
            (InvalidNumber, "InvalidNumber"),
            (TrailingCharacters, "TrailingCharacters"),
        ];
        for (i, (code, variant)) in cases.into_iter().enumerate() {
            let error = Error::syntax(code, i, 2 * i);
            println!("test \"JSON error {i}\" {{");
            println!(
                "    let err = error__Error_syntax(move ErrorCode.{variant}, {i}, {})",
                2 * i
            );
            println!(
                "    assert err.err.line == {} && err.err.column == {}",
                error.err.line, error.err.column
            );
            println!("    assert error__Error_line(err) == {}", error.line());
            println!("    assert error__Error_column(err) == {}", error.column());
            println!(
                "    assert match error__Error_classify(err) {{ .{:?} => true, _ => false }}",
                error.classify()
            );
            for (name, expected) in [
                ("io", error.is_io()),
                ("syntax", error.is_syntax()),
                ("data", error.is_data()),
                ("eof", error.is_eof()),
            ] {
                println!("    assert error__Error_is_{name}(err) == {expected}");
            }
            println!("}}");
        }
        println!("test \"JSON key errors\" {{");
        for (name, e) in [
            ("key_must_be_a_string", key_must_be_a_string()),
            ("float_key_must_be_finite", float_key_must_be_finite()),
            ("key_must_be_a_string_2", value::key_must_be_a_string()),
            (
                "float_key_must_be_finite_2",
                value::float_key_must_be_finite(),
            ),
        ] {
            println!("    let {name}_err = {name}()");
            println!(
                "    assert match {name}_err.err.code {{ .{} => true, _ => false }}",
                error_code(&e)
            );
            println!(
                "    assert {name}_err.err.line == {} && {name}_err.err.column == {}",
                e.line(),
                e.column()
            );
        }
        assert!(UnitOnly.unit_variant().is_ok());
        println!("    assert (try value__de__UnitOnly_unit_variant(move UnitOnly {{}})).is_ok()");
        println!("    let bytes: Vec<u8> = [1, 2]");
        key(
            "bytes",
            ", bytes",
            MapKeySerializer.serialize_bytes(&[1, 2]),
        );
        key("unit", "", MapKeySerializer.serialize_unit());
        key(
            "unit_struct",
            ", \"X\"",
            MapKeySerializer.serialize_unit_struct("X"),
        );
        key(
            "newtype_variant",
            ", \"X\", 3, \"Y\", 7i32",
            MapKeySerializer.serialize_newtype_variant("X", 3, "Y", &7),
        );
        key("none", "", MapKeySerializer.serialize_none());
        key("some", ", 3i32", MapKeySerializer.serialize_some(&3));
        println!("}}");
        println!("test \"JSON key strings\" {{");
        for b in [false, true] {
            key(
                "bool",
                &format!(", {b}"),
                MapKeySerializer.serialize_bool(b),
            );
        }
        for c in ['a', 'é', '水', '𝄞'] {
            key(
                "char",
                &format!(", {}", u32::from(c)),
                MapKeySerializer.serialize_char(c),
            );
        }
        for text in ["", "abc", "水é"] {
            key(
                "str",
                &format!(", {text:?}"),
                MapKeySerializer.serialize_str(text),
            );
            key(
                "unit_variant",
                &format!(", \"K\", 2, {text:?}"),
                MapKeySerializer.serialize_unit_variant("K", 2, text),
            );
        }
        println!("}}");
    }
}

pub mod image_errors {
    use image::error::{
        ImageFormatHint, LimitError, LimitErrorKind, UnsupportedError, UnsupportedErrorKind,
    };
    use image::io::DecoderPreparedImage;
    use image::{
        ColorType, ExtendedColorType, ImageError, ImageFormat, ImageResult, LimitSupport, Limits,
    };
    struct Bmp {
        indexed_color: bool,
        add_alpha_channel: bool,
        width: i32,
        height: i32,
    }
    #[derive(Default)]
    struct Png {
        icc_profile: Vec<u8>,
        exif_metadata: Vec<u8>,
    }
    #[derive(Default)]
    struct Tiff {
        icc: Option<Vec<u8>>,
        xmp: Option<Vec<u8>>,
    }
    struct BitmapHeader;
    struct LayoutLimits(Limits);
    impl std::ops::Deref for LayoutLimits {
        type Target = Limits;
        fn deref(&self) -> &Limits {
            &self.0
        }
    }
    include!("image_private.rs");

    fn result<T>(call: &str, expected: ImageResult<T>, ok: impl FnOnce(T) -> String) {
        let arm = match expected {
            Ok(v) => format!(".Ok(v) => {}", ok(v)),
            Err(ImageError::Limits(e)) if matches!(e.kind(), LimitErrorKind::DimensionError) =>
                ".Err(e) => match e.value { .Limits { field0: err } => match err.kind { .DimensionError => true, _ => false }, _ => false }".into(),
            Err(ImageError::Limits(e)) if matches!(e.kind(), LimitErrorKind::InsufficientMemory) =>
                ".Err(e) => match e.value { .Limits { field0: err } => match err.kind { .InsufficientMemory => true, _ => false }, _ => false }".into(),
            _ => panic!("unexpected image error"),
        };
        println!("    assert match (try {call}) {{ {arm}, _ => false }}");
    }

    fn dimensions() {
        let mut limits = Limits::no_limits();
        limits.max_image_width = Some(3);
        limits.max_image_height = Some(2);
        let limits = LayoutLimits(limits);
        println!("test \"Image dimensions and limits\" {{");
        println!(
            "    let limits = Limits {{ max_image_width: .Some(3), max_image_height: .Some(2), max_alloc: .None }}"
        );
        result(
            "io__limits__Limits_check_support(limits, LimitSupport {})",
            limits.check_support(&LimitSupport::default()),
            |_| "true".into(),
        );
        for (w, h) in [(0, 0), (3, 2), (4, 1), (2, 3), (u32::MAX, u32::MAX)] {
            let layout = DecoderPreparedImage::new(w, h, ColorType::L8);
            result(
                &format!("io__limits__Limits_check_dimensions(limits, {w}, {h})"),
                limits.check_dimensions(w, h),
                |_| "true".into(),
            );
            result(
                &format!(
                    "io__limits__Limits_check_layout_dimensions(limits, io__DecoderPreparedImage_new({w}, {h}, .L8))"
                ),
                limits.check_layout_dimensions(&layout),
                |_| "true".into(),
            );
        }
        for (a, b) in [
            (0usize, 0),
            (2, 3),
            (usize::MAX, 0),
            (usize::MAX, 1),
            (usize::MAX, 2),
        ] {
            result(&format!("usize_safe_mul({a}, {b})"), a.safe_mul(b), |n| {
                format!("v == {n}")
            });
            result(&format!("usize_safe_add({a}, {b})"), a.safe_add(b), |n| {
                format!("v == {n}")
            });
            if a.checked_add(b).is_some() {
                test_radius_size(a, b);
                println!("    test_radius_size({a}, {b})");
            }
        }
        println!("}}");
    }

    fn allocation_limits() {
        fn option(value: Option<u64>) -> String {
            value.map_or(".None".into(), |n| format!(".Some({n})"))
        }
        fn assert_option(name: &str, value: Option<u64>) -> String {
            value.map_or(format!("    assert {name}.is_none()"), |n| {
                format!("    assert match {name} {{ .Some(v) => v == {n}, .None => false }}")
            })
        }
        println!("test \"Image allocation reserve writeback\" {{");
        for (initial, amount) in [
            (None, 10u64),
            (Some(0), 0),
            (Some(10), 10),
            (Some(10), 11),
            (Some(50), 20),
        ] {
            let mut rust_limits = Limits::no_limits();
            rust_limits.max_alloc = initial;
            let expected = rust_limits.reserve(amount);
            let remaining = rust_limits.max_alloc;
            println!(
                "    let limits = Limits {{ max_image_width: .None, max_image_height: .None, max_alloc: {} }}",
                option(initial)
            );
            result(
                &format!("io__limits__Limits_reserve(mut limits, {amount})"),
                expected,
                |_| "true".into(),
            );
            println!("{}", assert_option("limits.max_alloc", remaining));
        }
        println!("}}");

        println!("test \"Image allocation free writeback\" {{");
        for (initial, amount) in [
            (None, 10u64),
            (Some(0), 0),
            (Some(10), 15),
            (Some(u64::MAX - 2), 10),
        ] {
            let mut rust_limits = Limits::no_limits();
            rust_limits.max_alloc = initial;
            rust_limits.free(amount);
            let remaining = rust_limits.max_alloc;
            println!(
                "    let limits = Limits {{ max_image_width: .None, max_image_height: .None, max_alloc: {} }}",
                option(initial)
            );
            println!("    io__limits__Limits_free(mut limits, {amount})");
            println!("{}", assert_option("limits.max_alloc", remaining));
        }
        println!("}}");

        println!("test \"Image allocation reserve buffer\" {{");
        for (width, height, color, initial) in [
            (2u32, 3u32, ColorType::L8, Some(6u64)),
            (2, 3, ColorType::Rgb8, Some(18)),
            (2, 3, ColorType::Rgb8, Some(17)),
            (4, 3, ColorType::L8, Some(100)),
        ] {
            let mut rust_limits = Limits::no_limits();
            rust_limits.max_image_width = Some(3);
            rust_limits.max_image_height = Some(3);
            rust_limits.max_alloc = initial;
            let expected = rust_limits.reserve_buffer(width, height, color);
            let remaining = rust_limits.max_alloc;
            println!(
                "    let limits = Limits {{ max_image_width: .Some(3), max_image_height: .Some(3), max_alloc: {} }}",
                option(initial)
            );
            result(
                &format!(
                    "io__limits__Limits_reserve_buffer(mut limits, {width}, {height}, .{color:?})"
                ),
                expected,
                |_| "true".into(),
            );
            println!("{}", assert_option("limits.max_alloc", remaining));
        }
        println!("}}");
    }

    fn metadata() {
        for (i, bytes) in [vec![], vec![0, 255, 31]].into_iter().enumerate() {
            let mut png = Png::default();
            let mut tiff = Tiff::default();
            png.set_icc_profile(bytes.clone()).unwrap();
            png.set_exif_metadata(bytes.clone()).unwrap();
            tiff.set_icc_profile(bytes.clone()).unwrap();
            tiff.set_xmp_metadata(bytes.clone()).unwrap();
            println!("test \"Encoder metadata {i}\" {{");
            println!(
                "    let png = PngEncoder<u8> {{ w: 0, compression: .Fast, filter: .Adaptive, icc_profile: [4], exif_metadata: [5], xmp_metadata: .None }}"
            );
            println!("    let tiff = TiffEncoder<u8> {{ w: 0, icc: .None, xmp: .None }}");
            for (codec, prefix, setter, field, expected) in [
                ("png", "Png", "icc_profile", "icc_profile", png.icc_profile),
                (
                    "png",
                    "Png",
                    "exif_metadata",
                    "exif_metadata",
                    png.exif_metadata,
                ),
                ("tiff", "Tiff", "icc_profile", "icc", tiff.icc.unwrap()),
                ("tiff", "Tiff", "xmp_metadata", "xmp", tiff.xmp.unwrap()),
            ] {
                let name = format!("{codec}_{field}");
                println!("    let {name}_input: Vec<u8> = {bytes:?}");
                println!(
                    "    assert (try codecs__{codec}__{prefix}Encoder_W__set_{setter}(mut {codec}, move {name}_input)).is_ok()"
                );
                let data = if codec == "tiff" {
                    println!(
                        "    let {name} = match tiff.{field} {{ .Some(v) => v, .None => {{ assert false }} }}"
                    );
                    name
                } else {
                    format!("png.{field}")
                };
                println!("    assert {data}.len() == {}", expected.len());
                for (index, byte) in expected.iter().enumerate() {
                    println!("    assert {data}[{index}] == {byte}");
                }
            }
            println!("}}");
        }
        println!("test \"Metadata variants\" {{");
        for (variant, value) in [
            ("None", MetadataBlock::None),
            ("ErrorTaken", MetadataBlock::ErrorTaken),
            ("Ok { field0: [1] }", MetadataBlock::Ok(vec![1])),
            (
                "Unsupported { field0: .Unknown }",
                MetadataBlock::Unsupported(ImageFormatHint::Unknown),
            ),
        ] {
            println!(
                "    assert io__image_reader_type__MetadataBlock_is_not_none(MetadataBlock.{variant}) == {}",
                value.is_not_none()
            );
        }
        println!("}}");
    }

    pub fn compare() {
        dimensions();
        allocation_limits();
        metadata();
        println!("test \"Image format errors\" {{");
        for format in [ImageFormat::Png, ImageFormat::Tiff, ImageFormat::Jpeg] {
            let hint = ImageFormatHint::from(format);
            let ImageFormatHint::Exact(expected) = hint else {
                panic!()
            };
            println!("    let hint{format:?} = error__ImageFormatHint_from(.{format:?})");
            println!(
                "    assert match hint{format:?} {{ .Exact {{ field0: .{expected:?} }} => true, _ => false }}"
            );
            let error = UnsupportedError::from_format_and_kind(
                hint,
                UnsupportedErrorKind::Color(ExtendedColorType::A8),
            );
            let ImageFormatHint::Exact(source) = error.format_hint() else {
                panic!()
            };
            let UnsupportedErrorKind::Color(color) = error.kind() else {
                panic!()
            };
            println!(
                "    let error{format:?} = error__UnsupportedError_from_format_and_kind(move ImageFormatHint.Exact {{ field0: .{format:?} }}, move UnsupportedErrorKind.Color {{ field0: .A8 }})"
            );
            println!(
                "    assert match error{format:?}.format {{ .Exact {{ field0: .{source:?} }} => true, _ => false }}"
            );
            println!(
                "    assert match error{format:?}.kind {{ .Color {{ field0: .{color:?} }} => true, _ => false }}"
            );
        }
        for color in [
            ExtendedColorType::A8,
            ExtendedColorType::L1,
            ExtendedColorType::Rgb4,
        ] {
            let ImageError::Unsupported(error) =
                ImageError::from(ColorType::try_from(color).unwrap_err())
            else {
                panic!()
            };
            let UnsupportedErrorKind::Color(was) = error.kind() else {
                panic!()
            };
            assert!(matches!(error.format_hint(), ImageFormatHint::Unknown));
            println!(
                "    let err{color:?} = error__ImageError_from_3(move TryFromExtendedColorError {{ was: .{color:?} }})"
            );
            println!(
                "    assert match err{color:?} {{ .Unsupported {{ field0: e }} => match e.format {{ .Unknown => match e.kind {{ .Color {{ field0: .{was:?} }} => true, _ => false }}, _ => false }}, _ => false }}"
            );
        }
        let tuple = BitmapHeader.tuple_type().unwrap();
        println!(
            "    assert match (try codecs__pnm__header__BitmapHeader_tuple_type(BitmapHeader {{ encoding: .Binary, height: 2, width: 3 }})) {{ .Ok(.{tuple:?}) => true, _ => false }}"
        );
        println!("}}");
        for (indexed, alpha) in [(true, true), (true, false), (false, true), (false, false)] {
            let mut bmp = Bmp {
                indexed_color: indexed,
                add_alpha_channel: alpha,
                width: 3,
                height: 2,
            };
            let layout = bmp.prepare_image().unwrap().layout;
            println!("test \"BMP indexed {indexed} alpha {alpha}\" {{");
            println!(
                "    let bmp = BmpDecoder<u8> {{ reader: 0, bmp_header_type: .Info, indexed_color: {indexed}, width: 3, height: 2, data_offset: 0, top_down: false, no_file_header: false, add_alpha_channel: {alpha}, image_type: .RGB24, bit_count: 24, colors_used: 0, palette: .None, bitfields: .None, icc_profile: .None, spec_strictness: .Strict, state: .ImageDecoded }}"
            );
            println!(
                "    assert match (try codecs__bmp__decoder__BmpDecoder_R__prepare_image(mut bmp)) {{ .Ok(v) => v.layout.width == {} && v.layout.height == {} && (match v.layout.color {{ .{:?} => true, _ => false }}), _ => false }}",
                layout.width, layout.height, layout.color
            );
            println!("}}");
        }
    }
}
