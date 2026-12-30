//! Runtime comparisons for enum field patterns and standard Into conversions.
use image::codecs::pnm::{
    ArbitraryHeader, BitmapHeader, GraymapHeader, PixmapHeader, PnmDecoder, PnmHeader,
    SampleEncoding,
};
use image::imageops::{BiLevel, ColorMap};
use image::{ColorType, DynamicImage, ExtendedColorType, ImageDecoder, ImageError};
use serde_core::ser::{SerializeMap, Serializer};
use serde_json::Value;

#[allow(dead_code)]
mod original {
    use image::codecs::pnm::*;
    use image::error::{UnsupportedError, UnsupportedErrorKind};
    use image::{ColorType, ExtendedColorType, ImageError, ImageFormat};
    include!("pattern_helpers.rs");
}
use original::*;

fn number(value: &Value) -> String {
    let number = value.as_number().unwrap();
    match (number.as_u64(), number.as_i64()) {
        (Some(n), _) => format!(".PosInt {{ field0: n }} => n == {n}"),
        (None, Some(n)) => format!(".NegInt {{ field0: n }} => n == {n}"),
        _ => unreachable!(),
    }
}

fn is_number(call: String, value: &Value) {
    println!(
        "    assert match {call} {{ .Number {{ field0: v }} => match v.n {{ {}, _ => false }}, _ => false }}",
        number(value)
    );
}

pub fn json() {
    println!("test \"json integer conversions\" {{");
    macro_rules! check {
        ($($ty:ident $from:literal $method:ident),*) => {$(
            for n in [$ty::MIN, $ty::MAX, 0, 1, $ty::MAX / 3] {
                let literal = if (n as i128) == i64::MIN as i128 {
                    "(-9223372036854775807 - 1)".to_string()
                } else {
                    format!("({n})")
                };
                is_number(format!("value__Value_from{}({literal})", $from), &Value::from(n));
                let value = serde_json::value::Serializer.$method(n.try_into().unwrap()).unwrap();
                is_number(
                    format!("value__ser__Serializer_{}(Serializer_2 {{ }}, {literal})?", stringify!($method)),
                    &value,
                );
            }
        )*};
    }
    check!(i8 "" serialize_i8, i16 "_2" serialize_i16, i32 "_3" serialize_i32,
        i64 "_4" serialize_i64, isize "_5" serialize_i64, u8 "_6" serialize_u8,
        u16 "_7" serialize_u16, u32 "_8" serialize_u32, u64 "_9" serialize_u64,
        usize "_10" serialize_u64);
    println!("}}\ntest \"json bytes and map endings\" {{");
    for (case, bytes) in [vec![], vec![0u8], vec![255, 1, 0, 128]].iter().enumerate() {
        let value = serde_json::value::Serializer
            .serialize_bytes(bytes)
            .unwrap();
        let values = value.as_array().unwrap();
        println!("    let bytes{case}: [u8] = {bytes:?}");
        println!(
            "    match value__ser__Serializer_serialize_bytes(Serializer_2 {{ }}, bytes{case})? {{ .Array {{ field0: v }} => {{\n        assert v.len() == {}",
            values.len()
        );
        for (i, value) in values.iter().enumerate() {
            is_number(format!("v[{i}]"), value);
        }
        println!("    }}, _ => {{ let n: i64 = {case}\n        assert n < 0 }} }}");
    }
    let key = "\u{e9}";
    for (name, filled) in [
        ("end", false),
        ("end_2", true),
        ("end", true),
        ("end_2", false),
    ] {
        let mut map = serde_json::value::Serializer.serialize_map(None).unwrap();
        if filled {
            map.serialize_entry(key, &7).unwrap();
        }
        let value = if name == "end" {
            SerializeMap::end(map)
        } else {
            serde_core::ser::SerializeStruct::end(map)
        }
        .unwrap();
        let object = value.as_object().unwrap();
        let entries = if filled {
            format!("(\"{key}\".clone(), value__Value_from_4(7))")
        } else {
            String::new()
        };
        println!(
            "    match value__ser__SerializeMap_{name}(SerializeMap.Map {{ map: Map<str, Value> {{ map: [{entries}] }}, next_key: Option<str>.None }})? {{ .Object {{ field0: v }} => {{\n        assert v.map.len() == {}",
            object.len()
        );
        if let Some(value) = object.get(key) {
            println!("        assert v.map[0].0 == \"{key}\"");
            is_number("v.map[0].1".into(), value);
        }
        println!("    }}, _ => {{ let n: i64 = 1\n        assert n < 0 }} }}");
    }
    println!("}}");
}

fn encoding(encoding: SampleEncoding) -> String {
    format!("SampleEncoding.{encoding:?}")
}

fn subtype(value: image::codecs::pnm::PnmSubtype) -> String {
    use image::codecs::pnm::PnmSubtype::*;
    match value {
        Bitmap(e) => format!(
            ".Bitmap {{ field0: e }} => match e {{ .{e:?} => true, _ => false }}, _ => false"
        ),
        Graymap(e) => format!(
            ".Graymap {{ field0: e }} => match e {{ .{e:?} => true, _ => false }}, _ => false"
        ),
        Pixmap(e) => format!(
            ".Pixmap {{ field0: e }} => match e {{ .{e:?} => true, _ => false }}, _ => false"
        ),
        ArbitraryMap => ".ArbitraryMap => true, _ => false".into(),
    }
}

fn pnm() {
    println!("test \"image PNM headers\" {{");
    let mut cases = Vec::new();
    for e in [SampleEncoding::Binary, SampleEncoding::Ascii] {
        for (width, height, max) in [(1, 2, 255), (u32::MAX, 0, 65535), (7, u32::MAX, 1)] {
            let (b, g, p) = (
                BitmapHeader {
                    encoding: e,
                    height,
                    width,
                },
                GraymapHeader {
                    encoding: e,
                    height,
                    width,
                    maxwhite: max,
                },
                PixmapHeader {
                    encoding: e,
                    height,
                    width,
                    maxval: max,
                },
            );
            let common = format!(
                "encoding: {}, height: {height}, width: {width}",
                encoding(e)
            );
            cases.push((
                PnmHeader::from(b),
                HeaderRecord::Bitmap(b),
                format!("Bitmap {{ field0: BitmapHeader {{ {common} }} }}"),
            ));
            cases.push((
                PnmHeader::from(g),
                HeaderRecord::Graymap(g),
                format!("Graymap {{ field0: GraymapHeader {{ {common}, maxwhite: {max} }} }}"),
            ));
            cases.push((
                PnmHeader::from(p),
                HeaderRecord::Pixmap(p),
                format!("Pixmap {{ field0: PixmapHeader {{ {common}, maxval: {max} }} }}"),
            ));
            let a = ArbitraryHeader {
                height,
                width,
                depth: 3,
                maxval: max,
                tupltype: None,
            };
            cases.push((PnmHeader::from(a.clone()), HeaderRecord::Arbitrary(a),
                format!("Arbitrary {{ field0: ArbitraryHeader {{ height: {height}, width: {width}, depth: 3, maxval: {max}, tupltype: Option<ArbitraryTuplType>.None }} }}")));
        }
    }
    println!("    let samples: [u8] = [3, 9]\n    let wide: [u16] = [500]");
    for (case, (header, record, text)) in cases.iter().enumerate() {
        println!(
            "    let header{case}: PnmHeader = PnmHeader {{ decoded: HeaderRecord.{text}, encoded: Option<Vec<u8>>.None }}"
        );
        for (name, value) in [
            ("width", header.width()),
            ("height", header.height()),
            ("maximal_sample", header.maximal_sample()),
        ] {
            println!("    assert codecs__pnm__header__PnmHeader_{name}(header{case}) == {value}");
        }
        println!(
            "    assert match codecs__pnm__header__PnmHeader_subtype(header{case}) {{ {} }}",
            subtype(header.subtype())
        );
        for (view, value) in [
            ("U8 { field0: samples }", FlatSamples::U8(&[3, 9])),
            ("U16 { field0: wide }", FlatSamples::U16(&[500])),
        ] {
            let samples = |samples: FlatSamples| match samples {
                FlatSamples::U8(v) => format!(
                    "match s {{ .U8 {{ field0: v }} => v.len() == {} && v[0] == {}, _ => false }}",
                    v.len(),
                    v[0]
                ),
                FlatSamples::U16(v) => format!(
                    "match s {{ .U16 {{ field0: v }} => v.len() == {} && v[0] == {}, _ => false }}",
                    v.len(),
                    v[0]
                ),
            };
            let expected = match value.encoding_for(record) {
                TupleEncoding::PbmBits { samples: s, width } => format!(
                    ".PbmBits {{ samples: s, width: w }} => w == {width} && {}",
                    samples(s)
                ),
                TupleEncoding::Ascii { samples: s } => {
                    format!(".Ascii {{ samples: s }} => {}", samples(s))
                }
                TupleEncoding::Bytes { samples: s } => {
                    format!(".Bytes {{ samples: s }} => {}", samples(s))
                }
            };
            println!(
                "    assert match codecs__pnm__encoder__FlatSamples__a__encoding_for(FlatSamples.{view}, header{case}.decoded) {{ {expected}, _ => false }}"
            );
        }
    }
    println!("}}\ntest \"image PNM decoder\" {{");
    for (case, (data, tuple, record)) in [
        ("P1 2 1 0 1", "PbmBit", "Bitmap { field0: BitmapHeader { encoding: .Ascii, height: 1, width: 2 } }"),
        ("P5 3 2 255 abcdef", "GrayU8", "Graymap { field0: GraymapHeader { encoding: .Binary, height: 2, width: 3, maxwhite: 255 } }"),
        ("P5 1 1 65535 ab", "GrayU16", "Graymap { field0: GraymapHeader { encoding: .Binary, height: 1, width: 1, maxwhite: 65535 } }"),
        ("P3 1 1 255 1 2 3", "RGBU8", "Pixmap { field0: PixmapHeader { encoding: .Ascii, height: 1, width: 1, maxval: 255 } }"),
        ("P7\nWIDTH 2\nHEIGHT 1\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n12345678", "RGBAlphaU8", "Arbitrary { field0: ArbitraryHeader { height: 1, width: 2, depth: 4, maxval: 255, tupltype: Option<ArbitraryTuplType>.Some(.RGBAlpha) } }"),
    ].iter().enumerate() {
        let mut decoder = PnmDecoder::new(std::io::Cursor::new(data.as_bytes())).unwrap();
        let layout = decoder.prepare_image().unwrap().layout;
        println!("    let decoder{case}: PnmDecoder<i64> = PnmDecoder<i64> {{ reader: 0, header: PnmHeader {{ decoded: HeaderRecord.{record}, encoded: Option<Vec<u8>>.None }}, tuple: TupleType.{tuple} }}");
        println!("    let layout{case}: DecoderPreparedImage = codecs__pnm__decoder__PnmDecoder_R__prepare_image(mut decoder{case})?");
        println!("    assert layout{case}.layout.width == {} && layout{case}.layout.height == {} && match layout{case}.layout.color {{ .{:?} => true, _ => false }}", layout.width, layout.height, layout.color);
        println!("    assert match codecs__pnm__decoder__PnmDecoder_R__subtype(decoder{case}) {{ {} }}", subtype(decoder.subtype()));
    }
    println!("}}");
}

fn bmp() {
    println!("test \"image BMP progress\" {{");
    let mut case = 0;
    for top_down in [false, true] {
        for (state, text) in [
            (
                DecoderState::ReadingMetadata {
                    progress: MetadataProgress::Complete,
                },
                "ReadingMetadata { progress: .Complete }",
            ),
            (
                DecoderState::ReadingRowData { rows_decoded: 17 },
                "ReadingRowData { rows_decoded: 17 }",
            ),
            (
                DecoderState::ReadingRleData {
                    progress: RleProgress::NotStarted,
                },
                "ReadingRleData { progress: .NotStarted }",
            ),
            (
                DecoderState::ReadingRleData {
                    progress: RleProgress::Checkpoint {
                        row: u32::MAX,
                        x: 2,
                        stream_pos: 3,
                    },
                },
                "ReadingRleData { progress: .Checkpoint { row: 4294967295, x: 2, stream_pos: 3 } }",
            ),
            (DecoderState::ImageDecoded, "ImageDecoded"),
        ] {
            for height in [0, 9, i32::MAX] {
                let decoded = BmpDecoder {
                    state,
                    height,
                    top_down,
                }
                .rows_decoded();
                let (name, rows) = match decoded {
                    RowsDecoded::TopDown { rows } => ("TopDown", rows),
                    RowsDecoded::BottomUp { rows } => ("BottomUp", rows),
                };
                println!(
                    "    let bmp{case}: BmpDecoder<i64> = BmpDecoder<i64> {{ reader: 0, bmp_header_type: .Info, indexed_color: false, width: 1, height: {height}, data_offset: 0, top_down: {top_down}, no_file_header: false, add_alpha_channel: false, image_type: .RGB24, bit_count: 24, colors_used: 0, palette: Option<Vec<[u8; 3]>>.None, bitfields: Option<Bitfields>.None, icc_profile: Option<Vec<u8>>.None, spec_strictness: .Strict, state: DecoderState.{text} }}"
                );
                println!(
                    "    let rows{case}: RowsDecoded = codecs__bmp__decoder__BmpDecoder_R__rows_decoded(bmp{case})"
                );
                println!(
                    "    assert match rows{case} {{ .{name} {{ rows: n }} => n == {rows}, _ => false }}"
                );
                println!(
                    "    assert codecs__bmp__decoder__RowsDecoded_rows(rows{case}) == {}",
                    decoded.rows()
                );
                case += 1;
            }
        }
    }
    println!("}}");
}

pub fn image() {
    pnm();
    bmp();
    println!("test \"image color conversions\" {{");
    for index in [0, 1, 2, usize::MAX] {
        match BiLevel.lookup(index) {
            Some(color) => println!(
                "    assert match imageops__colorops__BiLevel_lookup(BiLevel {{ }}, {index}) {{ .Some(c) => c.field0[0] == {}, .None => false }}",
                color.0[0]
            ),
            None => println!(
                "    assert match imageops__colorops__BiLevel_lookup(BiLevel {{ }}, {index}) {{ .Some(_) => false, .None => true }}"
            ),
        }
    }
    use ColorType::*;
    for color in [
        L8, La8, Rgb8, Rgba8, L16, La16, Rgb16, Rgba16, L32F, La32F, Rgb32F, Rgba32F,
    ] {
        println!(
            "    assert color__ColorType_channel_count(.{color:?}) == {}",
            color.channel_count()
        );
        for (width, height) in [
            (0, 0),
            (1, u32::MAX),
            (u32::MAX, u32::MAX),
            (1 << 31, 1 << 31),
            (1 << 30, 1 << 30),
            (1 << 31, 1 << 30),
        ] {
            let layout = ImageLayout {
                color,
                width,
                height,
            };
            println!(
                "    assert io__ImageLayout_total_bytes_overflows_u64(ImageLayout {{ color: .{color:?}, width: {width}, height: {height} }}) == {}",
                layout.total_bytes_overflows_u64()
            );
        }
    }
    for color in [
        ExtendedColorType::L1,
        ExtendedColorType::Rgba32F,
        ExtendedColorType::Bgr8,
    ] {
        let ImageError::Unsupported(error) = unsupported_color(color) else {
            unreachable!()
        };
        assert_eq!(error.format_hint(), image::ImageFormat::Png.into());
        let image::error::UnsupportedErrorKind::Color(kind) = error.kind() else {
            unreachable!()
        };
        println!(
            "    assert match unsupported_color(.{color:?}) {{ .Unsupported {{ field0: e }} => match e.format {{ .Exact {{ field0: f }} => match f {{ .Png => true, _ => false }}, _ => false }} && match e.kind {{ .Color {{ field0: c }} => match c {{ .{kind:?} => true, _ => false }}, _ => false }}, _ => false }}"
        );
    }
    for color in [
        ExtendedColorType::L1,
        ExtendedColorType::La2,
        ExtendedColorType::Rgb4,
        ExtendedColorType::Rgb5x1,
        ExtendedColorType::Rgb8,
        ExtendedColorType::Rgba32F,
        ExtendedColorType::Cmyk16,
    ] {
        for (width, height) in [(0, 9), (1, 1), (7, 3), (8, 2), (9, 1), (u32::MAX, u32::MAX)] {
            println!(
                "    assert color__ExtendedColorType_buffer_size(.{color:?}, {width}, {height}) == {}",
                color.buffer_size(width, height)
            );
        }
    }
    println!("}}\ntest \"image palette and TGA header\" {{");
    for value in [0, 1, 126, 127, 128, 255] {
        let mut color = image::Luma([value]);
        BiLevel.map_color(&mut color);
        println!(
            "    let color{value}: Luma<u8> = Luma<u8> {{ field0: [{value}] }}\n    imageops__colorops__BiLevel_map_color(BiLevel {{ }}, mut color{value})\n    assert color{value}.field0[0] == {}",
            color.0[0]
        );
    }
    let mut case = 0;
    for color in [
        ExtendedColorType::Rgba8,
        ExtendedColorType::Rgb8,
        ExtendedColorType::La8,
        ExtendedColorType::L8,
        ExtendedColorType::L16,
    ] {
        for rle in [false, true] {
            for (width, height) in [(0, 5), (5, 0), (1, 2), (u16::MAX, 300)] {
                let call = format!(
                    "codecs__tga__header__Header_from_pixel_info(.{color:?}, {width}, {height}, {rle})"
                );
                let Ok(h) = tga::Header::from_pixel_info(color, width, height, rle) else {
                    println!("    assert (try {call}).is_err()");
                    continue;
                };
                println!("    let tga{case}: Header = {call}?");
                macro_rules! fields {
                    ($($field:ident),*) => {$(println!("    assert tga{case}.{} == {}", stringify!($field), h.$field);)*};
                }
                fields!(
                    id_length,
                    map_type,
                    image_type,
                    map_origin,
                    map_length,
                    map_entry_size,
                    x_origin,
                    y_origin,
                    image_width,
                    image_height,
                    pixel_depth,
                    image_desc
                );
                case += 1;
            }
        }
    }
    println!("}}\ntest \"image color spaces\" {{");
    use image::metadata::{CicpColorPrimaries as P, CicpTransferCharacteristics as T};
    let mut case = 0;
    for color in [
        L8, La8, Rgb8, Rgba8, L16, La16, Rgb16, Rgba16, Rgb32F, Rgba32F,
    ] {
        for (primaries, transfer) in [
            (P::SRgb, T::SRgb),
            (P::SmpteRp432, T::Linear),
            (P::Rgb2020, T::Smpte2084),
        ] {
            let mut image = DynamicImage::new(1, 1, color);
            image.set_rgb_primaries(primaries);
            image.set_transfer_function(transfer);
            let cicp = image.color_space();
            let (ty, base) = match color {
                Rgb32F | Rgba32F => ("f32", format!("{color:?}")),
                L16 | La16 | Rgb16 | Rgba16 => ("u16", format!("{color:?}")),
                _ => ("u8", format!("{color:?}")),
            };
            let base = base
                .trim_end_matches("32F")
                .trim_end_matches("16")
                .trim_end_matches('8')
                .to_string();
            let (variant, pixel) = match base.as_str() {
                "L" => ("Luma", "Luma"),
                "La" => ("LumaA", "LumaA"),
                "Rgb" => ("Rgb", "Rgb"),
                _ => ("Rgba", "Rgba"),
            };
            let bits = match ty {
                "u8" => "8",
                "u16" => "16",
                _ => "32F",
            };
            let data =
                vec![if ty == "f32" { "0.0f32" } else { "0" }; color.channel_count() as usize]
                    .join(", ");
            let rgb = format!(
                "CicpRgb {{ primaries: .{primaries:?}, transfer: .{transfer:?}, luminance: .NonConstant }}"
            );
            println!(
                "    let space{case}: Cicp = images__dynimage__DynamicImage_color_space(DynamicImage.Image{variant}{bits} {{ field0: ImageBuffer<{pixel}<{ty}>, Vec<{ty}>> {{ width: 1, height: 1, _phantom: (), color: {rgb}, data: [{data}] }} }})"
            );
            println!(
                "    let buffer{case}: Cicp = images__buffer__ImageBuffer_P__Container__color_space(ImageBuffer<i64, i64> {{ width: 1, height: 1, _phantom: (), color: {rgb}, data: 0 }})"
            );
            for name in ["space", "buffer"] {
                println!(
                    "    assert match {name}{case}.primaries {{ .{:?} => true, _ => false }} && match {name}{case}.transfer {{ .{:?} => true, _ => false }} && match {name}{case}.matrix {{ .{:?} => true, _ => false }} && match {name}{case}.full_range {{ .{:?} => true, _ => false }}",
                    cicp.primaries, cicp.transfer, cicp.matrix, cicp.full_range
                );
            }
            case += 1;
        }
    }
    println!("}}");
}

pub fn algorithms() {
    println!("test \"graph neighbors keep edge order\" {{");
    let edges = [(1, 2), (2, 1), (1, 1), (1, 9), (3, 1), (1, 2)];
    let text = edges
        .map(|(a, b)| format!("Edge {{ field0: {a}, field1: {b} }}"))
        .join(", ");
    println!("    let graph: Graph_2 = Graph_2 {{ nodes: [], edges: [{text}] }}");
    let graph = Graph {
        nodes: vec![],
        edges: edges.iter().map(|&(a, b)| Edge(a, b)).collect(),
    };
    for node in 0..4 {
        let found = Node(node).neighbors(&graph);
        println!(
            "    let near{node}: Vec<Node_6> = graph__breadth_first_search__Node_neighbors(Node_6 {{ field0: {node} }}, graph)\n    assert near{node}.len() == {}",
            found.len()
        );
        for (i, value) in found.iter().enumerate() {
            println!("    assert near{node}[{i}].field0 == {}", value.0);
        }
    }
    for (case, (root, target)) in [(1, 1), (3, 9), (1, 3), (0, 2), (2, 9)].into_iter().enumerate() {
        println!("    let path{case} = breadth_first_search(graph, Node_6 {{ field0: {root} }}, Node_6 {{ field0: {target} }})");
        if let Some(history) = breadth_first_search(&graph, Node(root), Node(target)) {
            println!("    let visited{case}: Vec<u32> = {history:?}");
            println!("    assert match path{case} {{ .Some(v) => v == visited{case}, .None => false }}");
        } else {
            println!("    assert path{case} is .None");
        }
    }
    println!("}}\ntest \"AES byte substitution\" {{");
    for mode in [AesMode::Encryption, AesMode::Decryption] {
        let bytes: Vec<u8> = (0..=255).collect();
        let mut result = bytes.clone();
        sub_bytes(&mut result, mode);
        println!(
            "    let bytes{mode:?}: Vec<u8> = {bytes:?}\n    sub_bytes(mut bytes{mode:?}, .{mode:?})\n    let expected{mode:?}: Vec<u8> = {result:?}\n    assert bytes{mode:?} == expected{mode:?}"
        );
    }
    println!("}}\ntest \"sorting and missing numbers\" {{");
    let cases: [&[i32]; 7] = [
        &[],
        &[4],
        &[3, 3, 3],
        &[9, 0, 7, 2, 7, 1],
        &[-4, 5, -4, 0],
        &[5, 4, 2, 1],
        &[-1, 1, 2],
    ];
    for (case, values) in cases.iter().enumerate() {
        let mut sorted = values.to_vec();
        the_algorithms_rust::sorting::pigeonhole_sort(&mut sorted);
        println!(
            "    let holes{case}: Vec<i32> = {values:?}\n    pigeonhole_sort(mut holes{case})\n    assert holes{case}.len() == {}",
            sorted.len()
        );
        for (i, value) in sorted.iter().enumerate() {
            println!("    assert holes{case}[{i}] == {value}");
        }
        if values.iter().all(|&value| value >= 0) {
            let values: Vec<usize> = values.iter().map(|&value| value as usize).collect();
            let sorted = the_algorithms_rust::sorting::bucket_sort(&values);
            println!(
                "    let bucket{case}: Vec<u64> = {values:?}\n    let sorted{case}: Vec<u64> = bucket_sort(bucket{case})\n    assert sorted{case}.len() == {}",
                sorted.len()
            );
            for (i, value) in sorted.iter().enumerate() {
                println!("    assert sorted{case}[{i}] == {value}");
            }
        }
    }
    let cases: [&[i32]; 7] = [
        &[],
        &[4],
        &[1, 3],
        &[5, 4, 2, 1],
        &[-1, 1, 2],
        &[0, -3, -1],
        &[7, 8],
    ];
    for (case, values) in cases.iter().enumerate() {
        println!("    let nums{case}: Vec<i32> = {values:?}");
        match the_algorithms_rust::bit_manipulation::find_missing_number(values) {
            Ok(value) => println!("    assert find_missing_number(nums{case})? == {value}"),
            Err(_) => println!("    assert (try find_missing_number(nums{case})).is_err()"),
        }
    }
    println!("}}");
}
