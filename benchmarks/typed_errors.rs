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
                "Io { field0: BaIoError { kind: .Other, message: \"read\" } }",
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
        println!("test \"JSON io errors\" {{");
        for (i, (kind, text)) in [
            (io::ErrorKind::InvalidData, "bad data"),
            (io::ErrorKind::UnexpectedEof, "eof now"),
            (io::ErrorKind::Other, "plain"),
        ]
        .into_iter()
        .enumerate()
        {
            let raw = io::Error::new(kind, text);
            let error = Error::io(raw);
            let kindname = format!("{:?}", kind);
            println!("    let raw{i} = BaIoError {{ kind: .{kindname}, message: \"{text}\" }}");
            println!("    let err{i} = error__Error_io(move raw{i})");
            println!("    assert error__Error_is_io(err{i}) == {}", error.is_io());
            println!(
                "    let errb{i} = error__Error_io(move BaIoError {{ kind: .{kindname}, message: \"{text}\" }})"
            );
            let expect = error.io_error_kind() == Some(kind);
            println!(
                "    assert match error__Error_io_error_kind(errb{i}) {{ .Some(k) => (k == .{kindname}) == {expect}, .None => !{expect} }}"
            );
        }
        println!("}}");
        super::writers::json();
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
        super::writers::image();
        // io error conversion into ImageError, bitwise on kind and message.
        println!("test \"Image io error conversion\" {{");
        for (i, (kind, text)) in [
            (std::io::ErrorKind::InvalidData, "truncated"),
            (std::io::ErrorKind::UnexpectedEof, "eof"),
        ]
        .into_iter()
        .enumerate()
        {
            let err = ImageError::from(std::io::Error::new(kind, text));
            let kindname = format!("{:?}", kind);
            let (expect_kind, expect_msg) = match &err {
                ImageError::IoError(e) => (format!("{:?}", e.kind()), e.to_string()),
                _ => panic!("unexpected conversion"),
            };
            println!("    let raw{i} = BaIoError {{ kind: .{kindname}, message: \"{text}\" }}");
            println!("    let conv{i} = error__ImageError_from(move raw{i})");
            println!(
                "    assert match conv{i} {{ .IoError {{ field0: e }} => e.kind == .{expect_kind} && e.message == \"{expect_msg}\", _ => false }}"
            );
        }
        println!("}}");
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

// Bodies that only write through a generic writer: a hashing writer that can
// fail on a chosen call observes the bytes, the call count and the error.
mod writers {
    use image::error::{ImageError, ImageResult};
    use image::ExtendedColorType;
    use serde_json::ser::{CharEscape, CompactFormatter, Formatter, PrettyFormatter};
    use std::io::{self, Read, Seek, SeekFrom, Write};
    use byteorder_lite::{LittleEndian, WriteBytesExt};

    #[derive(Clone, Copy)]
    struct Sink {
        hash: u64,
        calls: u64,
        fail_at: u64,
    }

    impl Sink {
        fn new(fail_at: u64) -> Self {
            Sink {
                hash: 7,
                calls: 0,
                fail_at,
            }
        }
        fn step(&mut self) -> io::Result<()> {
            self.calls += 1;
            if self.calls == self.fail_at {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "stop"));
            }
            Ok(())
        }
    }

    impl Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.write_all(bytes)?;
            Ok(bytes.len())
        }
        fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
            self.step()?;
            for &b in bytes {
                self.hash = self
                    .hash
                    .wrapping_mul(1099511628211)
                    .wrapping_add(b as u64 + 1);
            }
            Ok(())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Read for Sink {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Ok(0)
        }
    }

    impl Seek for Sink {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.step()?;
            let SeekFrom::Start(at) = to else {
                return Ok(0);
            };
            self.hash = self.hash.wrapping_mul(31).wrapping_add(at);
            Ok(at.wrapping_mul(3))
        }
    }

    fn blood_sink(write: Option<(&str, &str)>, seek: Option<(&str, &str)>) {
        println!("@derive(Copy)\nstruct Sink {{ hash: u64, calls: u64, fail_at: u64 }}");
        let step = |wrapper: &str| {
            println!("        s.calls += 1");
            println!(
                "        if s.calls == s.fail_at {{ return .Err(BaIoError {{ kind: .BrokenPipe, message: \"stop\" }}) }}"
            );
        };
        if let Some((tr, wrapper)) = write {
            println!("impl {tr} for Sink {{");
            if tr == "BaTrait_std_io_Write" {
                println!("    fn flush(mut s: Self) -> std.Result<(), {wrapper}> {{ .Ok(()) }}");
                println!("    fn write(mut s: Self, bytes: [u8]) -> std.Result<u64, {wrapper}> {{");
                println!("        match s.write_all(bytes) {{ .Ok(_) => .Ok(bytes.len()), .Err(e) => .Err(e) }}");
                println!("    }}");
            }
            println!("    fn write_all(mut s: Self, bytes: [u8]) -> std.Result<(), {wrapper}> {{");
            step(wrapper);
            println!(
                "        for b in bytes {{ s.hash = s.hash.wrapping_mul(1099511628211).wrapping_add(b.to_u64() + 1) }}"
            );
            println!("        .Ok(())\n    }}\n}}");
        }
        if let Some((tr, wrapper)) = seek {
            // Seek's default stream_position calls seek(Current(0)).
            // Sink counts that call and returns zero for non-Start seeks.
            println!("impl {tr} for Sink {{");
            println!("    fn seek_relative(mut s: Self, move offset: i64) -> std.Result<(), {wrapper}> {{");
            println!("        match s.seek(move Ext_std__io__SeekFrom.Current {{ field0: offset }}) {{ .Ok(_) => .Ok(()), .Err(e) => .Err(e) }}");
            println!("    }}");
            println!("    fn stream_position(mut s: Self) -> std.Result<u64, {wrapper}> {{");
            step(wrapper);
            println!("        .Ok(0)\n    }}");
            println!(
                "    fn seek(mut s: Self, move to: Ext_std__io__SeekFrom) -> std.Result<u64, {wrapper}> {{"
            );
            step(wrapper);
            println!(
                "        match to {{ .Start {{ field0: at }} => {{\n            s.hash = s.hash.wrapping_mul(31).wrapping_add(at)\n            .Ok(at.wrapping_mul(3))\n        }}, _ => .Ok(0) }}\n    }}\n}}"
            );
        }
    }

    // `outcome` is "ok", or the kind and text of the error.
    fn case(
        n: usize,
        fail_at: u64,
        call: &str,
        value: &str,
        error: &str,
        after: Sink,
        outcome: Result<u64, String>,
    ) {
        println!("    let s{n} = Sink {{ hash: 7, calls: 0, fail_at: {fail_at} }}");
        let expected = match &outcome {
            Ok(v) => v.to_string(),
            Err(_) => "0".into(),
        };
        let failed = outcome.as_ref().err().cloned().unwrap_or_default();
        println!(
            "    let r{n} = match (try {call}) {{ .Ok(v) => ({value}, \"\"), .Err(e) => (0u64, {error}) }}",
            call = call.replace("$", &format!("mut s{n}"))
        );
        println!("    assert r{n}.0 == {expected}");
        println!("    assert r{n}.1 == {failed:?}");
        println!(
            "    assert s{n}.hash == {} && s{n}.calls == {}",
            after.hash, after.calls
        );
    }

    fn text(e: &io::Error) -> String {
        e.to_string()
    }

    // Private body of `serde_json`, with its `tri!` expanded.
    fn indent<W: ?Sized + Write>(wr: &mut W, n: usize, s: &[u8]) -> io::Result<()> {
        for _ in 0..n {
            match wr.write_all(s) {
                Ok(val) => val,
                Err(err) => return Err(err),
            }
        }
        Ok(())
    }

    pub fn json() {
        blood_sink(Some(("BaTrait_core_io_Write", "BaIoError")), None);
        println!("@derive(Copy)\nstruct Plain {{}}\nimpl BaTrait_ser_Formatter for Plain {{}}");
        println!("test \"JSON formatter writers\" {{\n    let fmt = Plain {{}}");
        let mut n = 0;
        let mut chunk = 0;
        let mut emit = |pre: &str, fail: u64, call: String, run: &dyn Fn(&mut Sink) -> io::Result<()>| {
            // blood's resolver depth grows with every `let` in a block, so a
            // single test cannot hold all the cases: chunk them.
            if n > 0 && n % 12 == 0 {
                chunk += 1;
                println!("}}\ntest \"JSON formatter writers {chunk}\" {{\n    let fmt = Plain {{}}");
            }
            if !pre.is_empty() {
                println!("{pre}");
            }
            let mut sink = Sink::new(fail);
            let result = run(&mut sink).map(|()| 1).map_err(|e| text(&e));
            case(n, fail, &call, "1u64", "e.value.message", sink, result);
            n += 1;
        };
        for fail in [0, 1] {
            for t in ["", "12.5e3", "h\u{e9}llo"] {
                emit("", fail, format!("write_number_str(mut fmt, $, {t:?})"), &|w| {
                    CompactFormatter.write_number_str(w, t)
                });
                emit(
                    "",
                    fail,
                    format!("write_raw_fragment(mut fmt, $, {t:?})"),
                    &|w| CompactFormatter.write_raw_fragment(w, t),
                );
                emit(
                    "",
                    fail,
                    format!("write_string_fragment(mut fmt, $, {t:?})"),
                    &|w| CompactFormatter.write_string_fragment(w, t),
                );
            }
            for (name, make) in [
                ("Quote", (|| CharEscape::Quote) as fn() -> CharEscape),
                ("ReverseSolidus", || CharEscape::ReverseSolidus),
                ("Solidus", || CharEscape::Solidus),
                ("Backspace", || CharEscape::Backspace),
                ("FormFeed", || CharEscape::FormFeed),
                ("LineFeed", || CharEscape::LineFeed),
                ("CarriageReturn", || CharEscape::CarriageReturn),
                ("Tab", || CharEscape::Tab),
            ] {
                emit(
                    "",
                    fail,
                    format!("write_char_escape(mut fmt, $, CharEscape.{name})"),
                    &|w| CompactFormatter.write_char_escape(w, make()),
                );
            }
            for b in [0u8, 9, 31, 127, 171, 255] {
                emit(
                    "",
                    fail,
                    format!(
                        "write_char_escape(mut fmt, $, CharEscape.AsciiControl {{ field0: {b} }})"
                    ),
                    &|w| CompactFormatter.write_char_escape(w, CharEscape::AsciiControl(b)),
                );
            }
            for first in [true, false] {
                emit("", fail, format!("begin_array_value(mut fmt, $, {first})"), &|w| {
                    CompactFormatter.begin_array_value(w, first)
                });
                emit("", fail, format!("begin_object_key(mut fmt, $, {first})"), &|w| {
                    CompactFormatter.begin_object_key(w, first)
                });
            }
            emit("", fail, "begin_object_value(mut fmt, $)".into(), &|w| {
                CompactFormatter.begin_object_value(w)
            });
            emit("", fail, "end_array_value(mut fmt, $)".into(), &|w| {
                CompactFormatter.end_array_value(w)
            });
            emit("", fail, "end_object_key(mut fmt, $)".into(), &|w| {
                CompactFormatter.end_object_key(w)
            });
            emit("", fail, "end_object_value(mut fmt, $)".into(), &|w| {
                CompactFormatter.end_object_value(w)
            });
            emit("", fail, "write_null(mut fmt, $)".into(), &|w| {
                CompactFormatter.write_null(w)
            });
            emit("", fail, "write_bool(mut fmt, $, true)".into(), &|w| {
                CompactFormatter.write_bool(w, true)
            });
            emit("", fail, "write_bool(mut fmt, $, false)".into(), &|w| {
                CompactFormatter.write_bool(w, false)
            });
            emit("", fail, "begin_string(mut fmt, $)".into(), &|w| {
                CompactFormatter.begin_string(w)
            });
            emit("", fail, "end_string(mut fmt, $)".into(), &|w| {
                CompactFormatter.end_string(w)
            });
            emit("", fail, "begin_array(mut fmt, $)".into(), &|w| {
                CompactFormatter.begin_array(w)
            });
            emit("", fail, "end_array(mut fmt, $)".into(), &|w| {
                CompactFormatter.end_array(w)
            });
            emit("", fail, "begin_object(mut fmt, $)".into(), &|w| {
                CompactFormatter.begin_object(w)
            });
            emit("", fail, "end_object(mut fmt, $)".into(), &|w| {
                CompactFormatter.end_object(w)
            });
        }
        // PrettyFormatter bodies unlocked by byte-string literals: the
        // oracle runs the same method on a fresh formatter per case.
        for fail in [0, 1] {
            let pretty_cases: Vec<(&str, String, Box<dyn Fn(&mut Sink) -> io::Result<()>>)> = vec![
                ("begin_array", "".into(), Box::new(|w| PrettyFormatter::new().begin_array(w))),
                ("begin_object", "".into(), Box::new(|w| PrettyFormatter::new().begin_object(w))),
                ("begin_array_value", ", true".into(), Box::new(|w| PrettyFormatter::new().begin_array_value(w, true))),
                ("begin_array_value", ", false".into(), Box::new(|w| PrettyFormatter::new().begin_array_value(w, false))),
                ("begin_object_key", ", true".into(), Box::new(|w| PrettyFormatter::new().begin_object_key(w, true))),
                ("begin_object_key", ", false".into(), Box::new(|w| PrettyFormatter::new().begin_object_key(w, false))),
                ("begin_object_value", "".into(), Box::new(|w| PrettyFormatter::new().begin_object_value(w))),
            ];
            for (ctor, ctorname) in [("ser__PrettyFormatter__a__new()", "new"), ("ser__PrettyFormatter__a__default()", "default")] {
                for (seq, (leaf, args, oracle)) in pretty_cases.iter().enumerate() {
                    // try only covers the outermost call, so the formatter
                    // is constructed in a local ahead of the case lines. The
                    // slot is unique per case: shadowed names deepen blood's
                    // resolution chain past its limit.
                    let slot = format!("pf_{leaf}_{ctorname}_{fail}_{seq}");
                    emit(
                        &format!("    let {slot} = {ctor}"),
                        fail,
                        format!("ser__PrettyFormatter__a__{leaf}(mut {slot}, ${args})"),
                        oracle.as_ref(),
                    );
                }
            }
        }
        for fail in [0, 1, 3] {
            for (count, unit) in [(0usize, "  "), (1, ""), (4, "\t ")] {
                emit("", fail, format!("indent($, {count}, {unit:?})"), &|w| {
                    indent(w, count, unit.as_bytes())
                });
            }
        }
        // serde_json `Serializer` method bodies, logic copied verbatim: bool
        // writes through the formatter, unit/none/unit_struct write null, and
        // an io error becomes `Error::io` with line and column zero.
        fn ser_oracle_bool<W: Write>(w: &mut W, value: bool) -> io::Result<()> {
            CompactFormatter.write_bool(w, value)
        }
        fn ser_oracle_null<W: Write>(w: &mut W) -> io::Result<()> {
            CompactFormatter.write_null(w)
        }
        {
            let mut serial = 0;
            let mut ser_emit = |fail: u64, method: &str, args: &str, run: &dyn Fn(&mut Sink) -> io::Result<()>| {
                let n = format!("ser{serial}");
                serial += 1;
                println!("    let s{n} = Sink {{ hash: 7, calls: 0, fail_at: {fail} }}");
                println!("    let v{n} = ser__Serializer_W__F__with_formatter<Sink, Plain>(s{n}, fmt)");
                let call = format!("__a_mut_ser__Serializer_W__F__{method}<Sink, Plain>(mut v{n}{args})");
                println!(
                    "    let r{n} = match (try {call}) {{ .Ok(_) => (1u64, false), .Err(e) => (0u64, match e.value.err.code {{ .Io(io) => io.message == \"stop\", _ => false }}) }}"
                );
                let mut sink = Sink::new(fail);
                let result = run(&mut sink);
                println!("    assert r{n}.0 == {}", if result.is_ok() { 1 } else { 0 });
                println!("    assert r{n}.1 == {}", result.is_err());
                println!("    let back{n} = ser__Serializer_W__F__into_inner<Sink, Plain>(move v{n})");
                println!("    assert back{n}.hash == {} && back{n}.calls == {}", sink.hash, sink.calls);
            };
            for fail in [0, 1] {
                for value in [true, false] {
                    ser_emit(fail, "serialize_bool", &format!(", {value}"), &move |w| ser_oracle_bool(w, value));
                }
                ser_emit(fail, "serialize_unit", "", &|w| ser_oracle_null(w));
                ser_emit(fail, "serialize_unit_struct", ", \"Unit\"", &|w| ser_oracle_null(w));
                ser_emit(fail, "serialize_none", "", &|w| ser_oracle_null(w));
            }
        }
        for name in ["array", "object"] {
            println!("    let pretty_{name} = ser__PrettyFormatter__a__with_indent(\"  \")");
            println!("    let sink_{name} = Sink {{ hash: 7, calls: 0, fail_at: 0 }}");
            println!(
                "    ser__PrettyFormatter__a__end_{name}_value(mut pretty_{name}, mut sink_{name}) catch {{ _ => {{ assert false }} }}"
            );
            println!("    assert pretty_{name}.has_value && sink_{name}.calls == 0");
        }
        let fmt = io::Error::new(io::ErrorKind::Other, "fmt error");
        println!("    let io = io_error(Ext_core__fmt__Error {{}})");
        println!(
            "    assert io.kind == .{:?} && io.message == {:?}",
            fmt.kind(),
            fmt.to_string()
        );
        println!("}}");
    }

    // Private bodies of `image`, copied verbatim apart from receivers.
    struct Rgbe8Pixel {
        c: [u8; 3],
        e: u8,
    }

    fn write_rgbe8<W: Write>(w: &mut W, v: Rgbe8Pixel) -> io::Result<()> {
        w.write_all(&[v.c[0], v.c[1], v.c[2], v.e])
    }

    fn seek_start_with_offset<R: Read + Seek>(
        r: &mut R,
        reader_offset: u64,
        offset: u64,
    ) -> io::Result<u64> {
        let Some(offset) = reader_offset.checked_add(offset) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "offset overflow",
            ));
        };
        r.seek(SeekFrom::Start(offset))
    }

    fn seek_to_start<R: Read + Seek>(
        image_offset: u32,
        r: &mut R,
        reader_offset: u64,
    ) -> ImageResult<()> {
        seek_start_with_offset(r, reader_offset, u64::from(image_offset))?;
        Ok(())
    }


    fn blood_byteorder_sink() {
        println!("impl BaTrait_byteorder_lite_WriteBytesExt for Sink {{");
        println!("    fn write_i32_byteorder_lite__LittleEndian(mut s: Self, move value: i32) -> std.Result<(), BaIoError> {{");
        println!("        assert value >= 0");
        println!("        BaTrait_byteorder_lite_WriteBytesExt.write_u32_byteorder_lite__LittleEndian(mut s, move value.to_u32())");
        println!("    }}");
        println!("    fn write_u8(mut s: Self, move byte: u8) -> std.Result<(), BaIoError> {{");
        println!("        s.calls += 1");
        println!("        if s.calls == s.fail_at {{ return .Err(BaIoError {{ kind: .BrokenPipe, message: \"stop\" }}) }}");
        println!("        s.hash = s.hash.wrapping_mul(1099511628211).wrapping_add(byte.to_u64() + 1)");
        println!("        .Ok(())\n    }}");
        println!("    fn write_u16_byteorder_lite__LittleEndian(mut s: Self, move value: u16) -> std.Result<(), BaIoError> {{");
        println!("        s.calls += 1");
        println!("        if s.calls == s.fail_at {{ return .Err(BaIoError {{ kind: .BrokenPipe, message: \"stop\" }}) }}");
        println!("        for byte in [(value % 256u16).to_u8(), (value / 256u16).to_u8()] {{ s.hash = s.hash.wrapping_mul(1099511628211).wrapping_add(byte.to_u64() + 1) }}");
        println!("        .Ok(())\n    }}");
        println!("    fn write_u32_byteorder_lite__LittleEndian(mut s: Self, move value: u32) -> std.Result<(), BaIoError> {{");
        println!("        s.calls += 1");
        println!("        if s.calls == s.fail_at {{ return .Err(BaIoError {{ kind: .BrokenPipe, message: \"stop\" }}) }}");
        println!("        for byte in [(value % 256u32).to_u8(), ((value / 256u32) % 256u32).to_u8(), ((value / 65536u32) % 256u32).to_u8(), (value / 16777216u32).to_u8()] {{ s.hash = s.hash.wrapping_mul(1099511628211).wrapping_add(byte.to_u64() + 1) }}");
        println!("        .Ok(())\n    }}\n}}");
    }

    fn write_icondir_original<W: Write>(w: &mut W, num_images: u16) -> io::Result<()> {
        w.write_u16::<LittleEndian>(0)?;
        w.write_u16::<LittleEndian>(1)?;
        w.write_u16::<LittleEndian>(num_images)?;
        Ok(())
    }

    fn write_direntry_original<W: Write>(
        w: &mut W,
        width: u8,
        height: u8,
        color: ExtendedColorType,
        data_start: u32,
        data_size: u32,
    ) -> io::Result<()> {
        w.write_u8(width)?;
        w.write_u8(height)?;
        w.write_u8(0)?;
        w.write_u8(0)?;
        w.write_u16::<LittleEndian>(1)?;
        w.write_u16::<LittleEndian>(color.bits_per_pixel())?;
        w.write_u32::<LittleEndian>(data_size)?;
        w.write_u32::<LittleEndian>(data_start)?;
        Ok(())
    }

    struct BmpProbe<W> {
        writer: W,
    }

    impl<W: Write> BmpProbe<W> {
        fn encode_rgb(
            &mut self,
            image: &[u8],
            width: u32,
            height: u32,
            row_padding: u32,
            bytes_per_pixel: u32,
        ) -> io::Result<()> {
            let width = width as usize;
            let height = height as usize;
            let x_stride = bytes_per_pixel as usize;
            let y_stride = width * x_stride;
            for row in (0..height).rev() {
                let row_start = row * y_stride;
                for px in image[row_start..][..y_stride].chunks_exact(x_stride) {
                    let r = px[0];
                    let g = px[1];
                    let b = px[2];
                    self.writer.write_all(&[b, g, r])?;
                }
                self.write_row_pad(row_padding)?;
            }
            Ok(())
        }

        fn encode_rgba(
            &mut self,
            image: &[u8],
            width: u32,
            height: u32,
            row_padding: u32,
            bytes_per_pixel: u32,
        ) -> io::Result<()> {
            let width = width as usize;
            let height = height as usize;
            let x_stride = bytes_per_pixel as usize;
            let y_stride = width * x_stride;
            for row in (0..height).rev() {
                let row_start = row * y_stride;
                for px in image[row_start..][..y_stride].chunks_exact(x_stride) {
                    let r = px[0];
                    let g = px[1];
                    let b = px[2];
                    let a = px[3];
                    self.writer.write_all(&[b, g, r, a])?;
                }
                self.write_row_pad(row_padding)?;
            }
            Ok(())
        }

        fn encode_gray(
            &mut self,
            image: &[u8],
            width: u32,
            height: u32,
            row_padding: u32,
            bytes_per_pixel: u32,
            palette: Option<&[[u8; 3]]>,
        ) -> io::Result<()> {
            if let Some(palette) = palette {
                for item in palette {
                    self.writer.write_all(&[item[2], item[1], item[0], 0])?;
                }
            } else {
                for val in 0u8..=255 {
                    self.writer.write_all(&[val, val, val, 0])?;
                }
            }
            let x_stride = bytes_per_pixel;
            let y_stride = width * x_stride;
            for row in (0..height).rev() {
                let row_start = row * y_stride;
                if x_stride == 1 {
                    self.writer.write_all(&image[row_start as usize..][..y_stride as usize])?;
                } else {
                    for col in 0..width {
                        let pixel_start = (row_start + (col * x_stride)) as usize;
                        self.writer.write_u8(image[pixel_start])?;
                    }
                }
                self.write_row_pad(row_padding)?;
            }
            Ok(())
        }

        fn encode_1bit_palette(
            &mut self,
            image: &[u8],
            width: u32,
            _height: u32,
            row_padding: u32,
            palette: Option<&[[u8; 3]]>,
        ) -> io::Result<()> {
            if let Some(palette) = palette {
                for item in palette.iter().take(2) {
                    self.writer.write_all(&[item[2], item[1], item[0], 0])?;
                }
                for _ in palette.len()..2 {
                    self.writer.write_all(&[0, 0, 0, 0])?;
                }
            } else {
                self.writer.write_all(&[0, 0, 0, 0])?;
                self.writer.write_all(&[255, 255, 255, 0])?;
            }
            let bytes_per_row = width.div_ceil(8) as usize;
            for row in image.chunks_exact(bytes_per_row).rev() {
                self.writer.write_all(row)?;
                self.write_row_pad(row_padding)?;
            }
            Ok(())
        }

        fn write_row_pad(&mut self, row_pad_size: u32) -> io::Result<()> {
            for _ in 0..row_pad_size {
                self.writer.write_u8(0)?;
            }
            Ok(())
        }
    }

    fn encoder_case(
        n: usize,
        fail_at: u64,
        call: &str,
        after: &BmpProbe<Sink>,
        outcome: Result<u64, String>,
    ) {
        println!("    let e{n} = BmpEncoder<Sink> {{ writer: Sink {{ hash: 7, calls: 0, fail_at: {fail_at} }} }}");
        let expected = match &outcome {
            Ok(v) => v.to_string(),
            Err(_) => "0".into(),
        };
        let failed = outcome.as_ref().err().cloned().unwrap_or_default();
        println!(
            "    let er{n} = match (try {call}) {{ .Ok(_) => (1u64, \"\"), .Err(e) => (0u64, e.value.message) }}",
            call = call.replace("$", &format!("mut e{n}"))
        );
        println!("    assert er{n}.0 == {expected}");
        println!("    assert er{n}.1 == {failed:?}");
        println!(
            "    assert e{n}.writer.hash == {} && e{n}.writer.calls == {}",
            after.writer.hash, after.writer.calls
        );
    }

    pub fn image() {
        blood_sink(
            Some(("BaTrait_std_io_Write", "BaIoError")),
            Some(("BaTrait_std_io_Seek", "BaIoError")),
        );
        blood_byteorder_sink();
        println!("test \"Image generic writers\" {{");
        let mut n = 0;
        for fail in [0, 1] {
            for (c, e) in [([0, 0, 0], 0), ([1, 128, 255], 129)] {
                let mut sink = Sink::new(fail);
                let result = write_rgbe8(&mut sink, Rgbe8Pixel { c, e })
                    .map(|()| 1)
                    .map_err(|e| text(&e));
                case(
                    n,
                    fail,
                    &format!("write_rgbe8($, Rgbe8Pixel {{ c: {c:?}, e: {e} }})"),
                    "1u64",
                    "e.value.message",
                    sink,
                    result,
                );
                n += 1;
            }
            for (base, offset) in [
                (0, 0),
                (5, 9),
                (u64::MAX - 1, 1),
                (u64::MAX, 1),
                (1, u32::MAX),
            ] {
                let mut sink = Sink::new(fail);
                let result =
                    seek_start_with_offset(&mut sink, base, offset as u64).map_err(|e| text(&e));
                case(
                    n,
                    fail,
                    &format!("seek_start_with_offset($, {base}, {offset})"),
                    "v",
                    "e.value.message",
                    sink,
                    result,
                );
                n += 1;
                let mut sink = Sink::new(fail);
                let result =
                    seek_to_start(offset, &mut sink, base)
                        .map(|()| 1)
                        .map_err(|e| match e {
                            ImageError::IoError(e) => text(&e),
                            _ => unreachable!(),
                        });
                case(
                    n,
                    fail,
                    &format!(
                        "codecs__ico__decoder__DirEntry_seek_to_start(DirEntry {{ width: 1, height: 1, color_count: 0, reserved: 0, num_color_planes: 1, bits_per_pixel: 8, image_length: 4, image_offset: {offset} }}, $, {base})"
                    ),
                    "1u64",
                    "match e.value { .IoError { field0: io } => io.message, _ => \"other\" }",
                    sink,
                    result,
                );
                n += 1;
            }
        }

        for fail in [0, 2] {
            let mut sink = Sink::new(fail);
            let result = write_icondir_original(&mut sink, 3)
                .map(|()| 1)
                .map_err(|e| text(&e));
            case(
                n,
                fail,
                "write_icondir<Sink>($, 3)",
                "1u64",
                "e.value.message",
                sink,
                result,
            );
            n += 1;
            let mut sink = Sink::new(fail);
            let result = write_direntry_original(
                &mut sink,
                255,
                254,
                ExtendedColorType::Rgb8,
                123456,
                789,
            )
            .map(|()| 1)
            .map_err(|e| text(&e));
            case(
                n,
                fail,
                "write_direntry<Sink>($, 255, 254, ExtendedColorType.Rgb8, 123456, 789)",
                "1u64",
                "e.value.message",
                sink,
                result,
            );
            n += 1;
        }

        println!("    let rgb_image: [u8] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]");
        println!("    let rgba_image: [u8] = [1, 2, 3, 4, 5, 6, 7, 8]");
        println!("    let gray_image: [u8] = [9, 10]");
        println!("    let packed_image: [u8] = [169, 66, 24, 129]");
        let mut emit_encoder = |fail: u64, call: String, run: &dyn Fn(&mut BmpProbe<Sink>) -> io::Result<()>| {
            let mut encoder = BmpProbe { writer: Sink::new(fail) };
            let result = run(&mut encoder).map(|()| 1).map_err(|e| text(&e));
            encoder_case(n, fail, &call, &encoder, result);
            n += 1;
        };
        for fail in [0, 1] {
            emit_encoder(
                fail,
                "codecs__bmp__encoder__BmpEncoder_W__write_row_pad<Sink>($, 3)".into(),
                &|encoder| encoder.write_row_pad(3),
            );
        }
        for fail in [0, 5] {
            emit_encoder(
                fail,
                "codecs__bmp__encoder__BmpEncoder_W__encode_rgb<Sink>($, rgb_image, 2, 2, 2, 3)".into(),
                &|encoder| encoder.encode_rgb(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12], 2, 2, 2, 3),
            );
        }
        for fail in [0, 2] {
            emit_encoder(
                fail,
                "codecs__bmp__encoder__BmpEncoder_W__encode_rgba<Sink>($, rgba_image, 1, 2, 0, 4)".into(),
                &|encoder| encoder.encode_rgba(&[1, 2, 3, 4, 5, 6, 7, 8], 1, 2, 0, 4),
            );
        }
        for fail in [0, 258] {
            emit_encoder(
                fail,
                "codecs__bmp__encoder__BmpEncoder_W__encode_gray<Sink>($, gray_image, 2, 1, 2, 1, Option<[[u8; 3]]>.None)".into(),
                &|encoder| encoder.encode_gray(&[9, 10], 2, 1, 2, 1, None),
            );
        }
        for fail in [0, 6] {
            emit_encoder(
                fail,
                "codecs__bmp__encoder__BmpEncoder_W__encode_1bit_palette<Sink>($, packed_image, 9, 2, 2, Option<[[u8; 3]]>.None)".into(),
                &|encoder| encoder.encode_1bit_palette(&[169, 66, 24, 129], 9, 2, 2, None),
            );
        }
        println!("}}");
    }
}
