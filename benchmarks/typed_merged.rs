//! Runtime comparisons for mutable element views, serde visitors and wide fma.

pub fn image() {
    println!("fn merged_put(mut view: [u8], at: u64, value: u8) {{ view[at] = value }}");
    macro_rules! pixel {
        ($name:ident, $values:expr) => {{
            use image::Pixel;
            use std::ops::IndexMut;
            let mut pixel = image::$name($values);
            let count = $values.len();
            for at in 0..count {
                *pixel.index_mut(at) = 100 + at as u8;
            }
            let indexed = pixel.0;
            for (at, value) in pixel.channels_mut().iter_mut().enumerate() {
                *value = 200 + at as u8;
            }
            let name = stringify!($name);
            println!("test \"{name} mutable channel views\" {{");
            println!("    let p = {name}<u8> {{ field0: {:?} }}", $values);
            for at in 0..count {
                println!(
                    "    baWithMut_color__{name}_T__index_mut<u8, ()>(mut p, {at}, {{ (mut view: [u8]) -> () => merged_put(mut view, 0, {}) }})",
                    100 + at
                );
            }
            for (at, value) in indexed.iter().enumerate() {
                println!("    assert p.field0[{at}] == {value}");
                println!("    assert color__{name}_T__index_mut<u8>(mut p, {at})[0] == {value}");
            }
            for at in 0..count {
                println!(
                    "    baWithMut_color__{name}_T__channels_mut<u8, ()>(mut p, {{ (mut view: [u8]) -> () => merged_put(mut view, {at}, {}) }})",
                    200 + at
                );
            }
            for (at, value) in pixel.0.iter().enumerate() {
                println!("    assert p.field0[{at}] == {value}");
                println!("    assert color__{name}_T__channels_mut<u8>(mut p)[{at}] == {value}");
            }
            println!("}}");
        }};
    }
    pixel!(Luma, [1u8]);
    pixel!(LumaA, [1u8, 2]);
    pixel!(Rgb, [1u8, 2, 3]);
    pixel!(Rgba, [1u8, 2, 3, 4]);

    let mut rows: Vec<u8> = (0..12).collect();
    println!("test \"mutable row views\" {{\n    let rows: Vec<u8> = {rows:?}");
    for (row, stride, at, value) in [(0usize, 4usize, 3usize, 90u8), (2, 4, 0, 91), (1, 5, 4, 92)] {
        rows[row * stride..][..stride][at] = value;
        println!("    merged_put(mut get_row_mut(mut rows, {row}, {stride}), {at}, {value})");
    }
    println!("    assert get_row_mut(mut rows, 1, 5).len() == 5");
    for (at, value) in rows.iter().enumerate() {
        println!("    assert rows[{at}] == {value}");
    }
    println!("}}");

    println!("test \"tga image dimensions\" {{");
    for (case, (width, height)) in [(7u16, 9u16), (u16::MAX, 1)].into_iter().enumerate() {
        let mut header = [0u8; 18];
        header[2] = 2;
        header[12..14].copy_from_slice(&width.to_le_bytes());
        header[14..16].copy_from_slice(&height.to_le_bytes());
        header[16] = 24;
        let mut decoder = image::codecs::tga::TgaDecoder::new(&header[..]).unwrap();
        let layout = image::ImageDecoder::prepare_image(&mut decoder)
            .unwrap()
            .layout;
        tga(case, u64::from(width), u64::from(height));
        println!(
            "    assert match (try codecs__tga__decoder__TgaDecoder_R__prepare_image<u8>(mut d{case})) {{ .Ok(p) => p.layout.width == {} && p.layout.height == {} && p.layout.color is .{:?}, .Err(_) => false }}",
            layout.width, layout.height, layout.color
        );
    }
    for (case, (width, height)) in [(1u64 << 32, 1u64), (1, u64::MAX)].into_iter().enumerate() {
        assert!(u32::try_from(width).and(u32::try_from(height)).is_err());
        tga(case + 2, width, height);
        println!(
            "    assert match (try codecs__tga__decoder__TgaDecoder_R__prepare_image<u8>(mut d{})) {{ .Ok(_) => false, .Err(e) => e.value is .Limits }}",
            case + 2
        );
    }
    println!("}}");
}

fn tga(case: usize, width: u64, height: u64) {
    println!(
        "    let h{case} = Header {{ id_length: 0, map_type: 0, image_type: 2, map_origin: 0, map_length: 0, map_entry_size: 0, x_origin: 0, y_origin: 0, image_width: 0, image_height: 0, pixel_depth: 24, image_desc: 0 }}"
    );
    println!(
        "    let d{case} = TgaDecoder<u8> {{ r: 0, width: {width}, height: {height}, raw_bytes_per_pixel: 3, image_type: ImageType_2.RawTrueColor, color_type: ColorType.Rgb8, original_color_type: Option<ExtendedColorType>.None, header: h{case}, color_map: Option<ColorMap>.None }}"
    );
}

pub fn rust() {
    use the_algorithms_rust::math::Matrix;
    let mut matrix = Matrix::new(vec![1i32, 2, 3, 4, 5, 6], 2, 3);
    println!("fn merged_put(mut view: [i32], value: i32) {{ view[0] = value }}");
    println!("test \"matrix mutable index\" {{");
    println!("    let m = math__matrix_ops__Matrix_T__new<i32>(move [1, 2, 3, 4, 5, 6], 2, 3)");
    for (row, col, value) in [(0usize, 0usize, 10i32), (1, 2, -20), (0, 2, 30), (1, 0, 40)] {
        matrix[[row, col]] = value;
        println!(
            "    merged_put(mut math__matrix_ops__Matrix_T__index_mut<i32>(mut m, [{row}, {col}]), {value})"
        );
    }
    for row in 0..2 {
        for col in 0..3 {
            println!(
                "    assert m.data[{}] == {}",
                row * 3 + col,
                matrix[[row, col]]
            );
        }
    }
    println!("}}");
}

pub fn libm() {
    let mut cases = vec![
        (1.0f32, 1.0, 1.0),
        (f32::INFINITY, 0.0, 1.0),
        (f32::INFINITY, 1.0, f32::NEG_INFINITY),
        (f32::MAX, 2.0, -f32::MAX),
        (-0.0, 1.0, 0.0),
        (f32::from_bits(1), 0.5, 0.0),
        (f32::from_bits(1), 0.5, f32::MIN_POSITIVE),
        (
            f32::from_bits(0x3f80_0001),
            f32::from_bits(0x3f80_0001),
            f32::from_bits(1),
        ),
        (
            f32::from_bits(0x3f80_0800),
            f32::from_bits(0x3f80_0800),
            f32::from_bits(1),
        ),
        (
            f32::from_bits(0x3f80_0800),
            f32::from_bits(0x3f80_0800),
            -f32::from_bits(1),
        ),
        (
            f32::from_bits(0xbf80_0800),
            f32::from_bits(0x3f80_0800),
            f32::from_bits(1),
        ),
        (
            f32::from_bits(0xbf80_0800),
            f32::from_bits(0x3f80_0800),
            -f32::from_bits(1),
        ),
        (
            f32::from_bits(0x3f80_1800),
            f32::from_bits(0x3f80_0800),
            f32::from_bits(0x0080_0000),
        ),
    ];
    let mut state = 0x1234_5678u32;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        f32::from_bits(state)
    };
    for _ in 0..200 {
        cases.push((next(), next(), next()));
    }
    println!("test \"wide fma\" {{");
    for (x, y, z) in cases {
        let expected = libm::fmaf(x, y, z);
        let call = format!(
            "fma_wide_round<u32, i32, f32, u64, i64, f64>(f32.from_bits({}), f32.from_bits({}), f32.from_bits({}), Round.Nearest)",
            x.to_bits(),
            y.to_bits(),
            z.to_bits()
        );
        if expected.is_nan() {
            println!("    assert {call}.val.is_nan()");
        } else {
            println!("    assert {call}.val.to_bits() == {}", expected.to_bits());
        }
    }
    println!("}}");
}

const VALUE: &str =
    "value__de___impl_serde__Deserialize__de__for_value__Value___deserialize__ValueVisitor_visit";
const NUMBER: &str =
    "_number__Number_as_serde__Deserialize__de____deserialize__NumberVisitor_visit";
const OBJECT: &str = "_map__Map_alloc__string__String__value__Value__as_serde__Deserialize__de____deserialize__Visitor_visit";
const KEY: &str = "value__de__KeyClassifier_visit";

pub fn json() {
    use serde_json::{Map, Number, Value};
    println!(
        "@derive(Copy)\npub enum MergedInput {{ Nothing, Unit, Bool {{ v: bool }}, Signed {{ v: i64 }}, Unsigned {{ v: u64 }}, Text {{ v: u32 }}, Refused, Some {{ v: u32 }} }}"
    );
    println!("pub struct MergedDe {{ input: MergedInput, text: str }}");
    println!("impl BaTrait_serde_Deserializer<i32> for MergedDe {{");
    println!(
        "    fn deserialize_any_value__de___impl_serde__Deserialize__de__for_value__Value___deserialize__ValueVisitor(move arg0: Self, move arg1: ValueVisitor) -> std.Result<Value, i32> {{"
    );
    println!("        match arg0.input {{");
    println!("            .Nothing => {VALUE}_none<i32>(move arg1),");
    println!("            .Unit => {VALUE}_unit<i32>(move arg1),");
    println!("            .Bool {{ v: v }} => {VALUE}_bool<i32>(move arg1, v),");
    println!("            .Signed {{ v: v }} => {VALUE}_i64<i32>(move arg1, v),");
    println!("            .Unsigned {{ v: v }} => {VALUE}_u64<i32>(move arg1, v),");
    println!("            .Text => {VALUE}_str<i32>(move arg1, arg0.text),");
    println!(
        "            .Some {{ v: v }} => {VALUE}_some<i32, MergedDe>(move arg1, move MergedDe {{ input: MergedInput.Signed {{ v: v.to_i64() }}, text: \"\" }}),"
    );
    println!("            .Refused => .Err(17),\n        }}\n    }}");
    println!(
        "    fn deserialize_any__number__Number_as_serde__Deserialize__de____deserialize__NumberVisitor(move arg0: Self, move arg1: NumberVisitor) -> std.Result<Number, i32> {{"
    );
    println!(
        "        match arg0.input {{ .Signed {{ v: v }} => {NUMBER}_i64<i32>(move arg1, v), .Unsigned {{ v: v }} => {NUMBER}_u64<i32>(move arg1, v), _ => .Err(18) }}\n    }}"
    );
    println!(
        "    fn deserialize_map__map__Map_alloc__string__String__value__Value__as_serde__Deserialize__de____deserialize__Visitor(move arg0: Self, move arg1: Visitor) -> std.Result<Map<str, Value>, i32> {{"
    );
    println!(
        "        match arg0.input {{ .Unit => {OBJECT}_unit<i32>(move arg1), _ => .Err(19) }}\n    }}"
    );
    println!(
        "    fn deserialize_str_value__de__KeyClassifier(move arg0: Self, move arg1: KeyClassifier) -> std.Result<KeyClass, i32> {{"
    );
    println!(
        "        match arg0.input {{ .Text => {KEY}_str<i32>(move arg1, arg0.text), .Some => {KEY}_string<i32>(move arg1, move arg0.text), _ => .Err(20) }}\n    }}\n}}"
    );

    println!("test \"serde value visitors\" {{");
    let mut case = 0;
    let mut value = |input: String, text: &str, expected: Result<Value, i32>| {
        println!(
            "    let r{case} = value__Value_deserialize<i32, MergedDe>(move MergedDe {{ input: MergedInput.{input}, text: {text:?} }})"
        );
        println!(
            "    assert match r{case} {{ .Ok(v) => {}, .Err(e) => {} }}",
            expected.as_ref().map_or("false".into(), |v| check("v", v)),
            expected
                .as_ref()
                .err()
                .map_or("false".into(), |e| format!("e == {e}"))
        );
        case += 1;
    };
    let parse = |text: &str| Ok(serde_json::from_str::<Value>(text).unwrap());
    value("Nothing".into(), "", parse("null"));
    value("Unit".into(), "", parse("null"));
    value("Refused".into(), "", Err(17));
    value("Some { v: 5 }".into(), "", parse("5"));
    for flag in [true, false] {
        value(
            format!("Bool {{ v: {flag} }}"),
            "",
            parse(&flag.to_string()),
        );
    }
    for number in [i64::MIN, -5, -1, 0, 1, i64::MAX] {
        value(
            format!("Signed {{ v: {number} }}"),
            "",
            parse(&number.to_string()),
        );
    }
    for number in [0, 7, u64::MAX] {
        value(
            format!("Unsigned {{ v: {number} }}"),
            "",
            parse(&number.to_string()),
        );
    }
    for text in ["", "ciao", "è🙂"] {
        value(
            "Text { v: 0 }".into(),
            text,
            parse(&serde_json::to_string(text).unwrap()),
        );
    }
    println!("}}");

    println!("test \"serde number, object and key visitors\" {{");
    for (case, number) in [i64::MIN, -1, 0, i64::MAX].into_iter().enumerate() {
        let expected: Number = serde_json::from_str(&number.to_string()).unwrap();
        println!(
            "    assert match number__Number_deserialize<i32, MergedDe>(move MergedDe {{ input: MergedInput.Signed {{ v: {number} }}, text: \"\" }}) {{ .Ok(v) => {}, .Err(_) => false }}",
            check_number("v", &expected)
        );
        println!("    let n{case} = Number {{ n: {} }}", n(&expected));
        println!(
            "    assert merged_tag(number__Number_serialize<i64, MergedError, MergedPart, MergedPart, MergedPart, MergedPart, MergedPart, MergedPart, MergedPart, MergedSer>(n{case}, move MergedSer {{ }})) == {}",
            if number < 0 { 2 } else { 1 }
        );
    }
    println!("    let nf = Number {{ n: N.Float {{ field0: 1.5 }} }}");
    println!(
        "    assert merged_tag(number__Number_serialize<i64, MergedError, MergedPart, MergedPart, MergedPart, MergedPart, MergedPart, MergedPart, MergedPart, MergedSer>(nf, move MergedSer {{ }})) == 3"
    );
    let expected: Number = serde_json::from_str("18446744073709551615").unwrap();
    println!(
        "    assert match number__Number_deserialize<i32, MergedDe>(move MergedDe {{ input: MergedInput.Unsigned {{ v: 18446744073709551615 }}, text: \"\" }}) {{ .Ok(v) => {}, .Err(_) => false }}",
        check_number("v", &expected)
    );
    let empty = <Map<String, Value> as serde_core::Deserialize>::deserialize(
        serde_core::de::value::UnitDeserializer::<serde_json::Error>::new(),
    )
    .unwrap();
    println!(
        "    assert match map__Map_alloc__string__String__value__Value__deserialize<i32, MergedDe>(move MergedDe {{ input: MergedInput.Unit, text: \"\" }}) {{ .Ok(v) => v.map.len() == {}, .Err(_) => false }}",
        empty.len()
    );
    println!(
        "    assert match map__Map_alloc__string__String__value__Value__deserialize<i32, MergedDe>(move MergedDe {{ input: MergedInput.Refused, text: \"\" }}) {{ .Ok(_) => false, .Err(e) => e == 19 }}"
    );
    for text in ["", "k", "è"] {
        let object: Map<String, Value> =
            serde_json::from_str(&format!("{{{:?}:null}}", text)).unwrap();
        let key = object.keys().next().unwrap();
        for input in ["Text", "Some"] {
            println!(
                "    assert match value__de__KeyClassifier_deserialize<i32, MergedDe>(move KeyClassifier {{ }}, move MergedDe {{ input: MergedInput.{input} {{ v: 0 }}, text: {text:?} }}) {{ .Ok(.Map {{ field0: k }}) => k == {key:?}, .Err(_) => false }}"
            );
        }
    }
    println!("}}");

    println!(
        "pub struct MergedError {{ }}\npub struct MergedPart {{ remaining: u64, text: str }}\npub struct MergedSer {{ }}"
    );
    println!("impl BaTrait_serde_ser_Error for MergedError {{ }}");
    for part in [
        "Seq",
        "Tuple",
        "TupleStruct",
        "TupleVariant",
        "Map",
        "Struct",
        "StructVariant",
    ] {
        println!("impl BaTrait_serde_ser_Serialize{part}<i64, MergedError> for MergedPart {{ }}");
    }
    println!(
        "impl BaTrait_serde_Serializer<i64, MergedError, MergedPart, MergedPart, MergedPart, MergedPart, MergedPart, MergedPart, MergedPart> for MergedSer {{"
    );
    for (kind, tag) in [("u64", 1), ("i64", 2), ("f64", 3), ("bool", 4)] {
        println!(
            "    fn serialize_{kind}(move arg0: Self, move arg1: {kind}) -> std.Result<i64, MergedError> {{ .Ok({tag}) }}"
        );
    }
    let mut object = Map::new();
    object.insert("z".into(), Value::Bool(false));
    object.insert("a".into(), Value::Bool(true));
    let encoded = serde_json::to_string(&object).unwrap();
    println!("{}", r#"
    fn collect_seq_Vec_Value_(arg0: Self, arg1: Vec<Value>) -> std.Result<i64, MergedError> { .Ok(5) }
    fn serialize_str(move arg0: Self, arg1: str) -> std.Result<i64, MergedError> { .Ok(6) }
    fn serialize_unit(move arg0: Self) -> std.Result<i64, MergedError> { .Ok(7) }
    fn serialize_map(move arg0: Self, move arg1: Option<u64>) -> std.Result<MergedPart, MergedError> {
        match arg1 {
            .Some(n) => .Ok(MergedPart { remaining: n, text: "{".clone() }),
            .None => .Err(MergedError {})
        }
    }
    fn serialize_map_serialize_entry_alloc__string__String_value__Value(mut arg0: MergedPart, arg1: str, arg2: Value) -> std.Result<(), MergedError> {
        if arg0.remaining == 0 { return .Err(MergedError {}) }
        arg0.remaining -= 1
        if arg0.text.len() > 1 { arg0.text.push(",") }
        arg0.text.push("\"")
        arg0.text.push(arg1)
        arg0.text.push("\":")
        match arg2 {
            .Bool { field0: v } => arg0.text.push(if v { "true" } else { "false" }),
            _ => return .Err(MergedError {})
        }
        .Ok(())
    }
    fn serialize_map_end(move arg0: MergedPart) -> std.Result<i64, MergedError> {
        if arg0.remaining != 0 { return .Err(MergedError {}) }
        let text = arg0.text.clone()
        text.push("}")
        if text == "{}" { return .Ok(0) }"#);
    println!("        if text == {encoded:?} {{ return .Ok(2) }}");
    println!("{}", r#"        .Err(MergedError {})
    }
}
fn merged_tag(move r: std.Result<i64, MergedError>) -> i64 { match r { .Ok(v) => v, .Err(_) => -1 } }"#);
    let map = "map__Map_alloc__string__String__value__Value__";
    let call = format!("{map}serialize<i64, MergedError, MergedPart, MergedPart, MergedPart, MergedPart, MergedPart, MergedPart, MergedPart, MergedSer>(m, move MergedSer {{ }})");
    println!("test \"serialize a JSON map through its borrowed iterator\" {{");
    println!("    let m = {map}new()");
    println!("    assert merged_tag({call}) == 0");
    println!("    let _ = {map}insert(mut m, \"z\", Value.Bool {{ field0: false }})");
    println!("    let _ = {map}insert(mut m, \"a\", Value.Bool {{ field0: true }})");
    println!("    assert merged_tag({call}) == {}", object.len());
    println!("    let shared = value__de__MapRefDeserializer__de__new(m)");
    println!("    assert value__de__MapRefDeserializer__de__size_hint(shared).unwrap_or(99) == {}", object.iter().len());
    println!("    let _ = {map}insert(mut m, \"b\", Value.Null)");
    println!("    assert merged_tag({call}) == -1");
    object.insert("b".into(), Value::Null);
    println!("    let owned = value__de__MapDeserializer_new(move m)");
    println!("    assert value__de__MapDeserializer_size_hint(owned).unwrap_or(99) == {}", object.into_iter().len());
    println!("}}");

    println!(
        "pub struct MergedVisitor {{ refuse: bool }}\nimpl BaTrait_serde_de_Visitor<i64> for MergedVisitor {{"
    );
    println!("    fn expecting(arg0: Self) -> str {{ \"a JSON value\" }}");
    println!(r#"    fn visit_bytes_error__Error(move arg0: Self, arg1: [u8]) -> std.Result<i64, Error> {{ .Err(error__Error_custom___str("invalid type: byte array, expected a JSON value")) }}"#);
    println!(r#"    fn visit_borrowed_bytes_error__Error(move arg0: Self, arg1: [u8]) -> std.Result<i64, Error> {{ .Err(error__Error_custom___str("invalid type: byte array, expected a JSON value")) }}"#);
    println!("    fn visit_enum_Ext_serde__de__value__CowStrDeserializer_Error_(arg0: Self, arg1: Ext_serde__de__value__CowStrDeserializer<Error>) -> std.Result<i64, Error> {{ .Err(error__Error_syntax(ErrorCode.ExpectedSomeValue, 0, 0)) }}");
    println!("{}", r#"    fn visit_bool_error__Error(move arg0: Self, move arg1: bool) -> std.Result<i64, Error> { .Ok(if arg1 { 7 } else { 8 }) }
    fn visit_seq_value__de__SeqDeserializer(move arg0: Self, mut arg1: SeqDeserializer) -> std.Result<i64, Error> { .Ok(value__de__SeqDeserializer_size_hint(arg1).unwrap_or(0).to_i64()) }
    fn visit_seq_value__de__SeqRefDeserializer____(move arg0: Self, mut arg1: SeqRefDeserializer) -> std.Result<i64, Error> { .Ok(value__de__SeqRefDeserializer__de__size_hint(arg1).unwrap_or(0).to_i64()) }"#);
    println!("{}", r#"    fn visit_map_value__de__MapDeserializer(move arg0: Self, mut d: MapDeserializer) -> std.Result<i64, Error> {if arg0.refuse { .Err(make_error(move "visitor refused")) } else { .Ok(4) }}
    fn visit_map_value__de__MapRefDeserializer____(move arg0: Self, mut d: MapRefDeserializer) -> std.Result<i64, Error> {if arg0.refuse { .Err(make_error(move "visitor refused")) } else { .Ok(4) }}"#);
    println!(
        "    fn visit_f64_error__Error(move arg0: Self, move arg1: f64) -> std.Result<i64, Error> {{ .Ok(1) }}"
    );
    println!(
        "    fn visit_i64_error__Error(move arg0: Self, move arg1: i64) -> std.Result<i64, Error> {{ .Ok(2) }}"
    );
    println!(
        "    fn visit_u64_error__Error(move arg0: Self, move arg1: u64) -> std.Result<i64, Error> {{ .Ok(3) }}"
    );
    println!(
        "    fn visit_i128_error__Error(move arg0: Self, move arg1: (u64, u64)) -> std.Result<i64, Error> {{ .Ok(9) }}"
    );
    println!(
        "    fn visit_u128_error__Error(move arg0: Self, move arg1: (u64, u64)) -> std.Result<i64, Error> {{ .Ok(10) }}"
    );
    println!(
        "    fn visit_borrowed_str_error__Error(move arg0: Self, arg1: str) -> std.Result<i64, Error> {{ .Ok(5) }}"
    );
    println!(
        "    fn visit_str_error__Error(move arg0: Self, arg1: str) -> std.Result<i64, Error> {{ .Ok(11) }}"
    );
    println!(
        "    fn visit_string_error__Error(move arg0: Self, move arg1: str) -> std.Result<i64, Error> {{ .Ok(6) }}"
    );
    println!(
        "    fn visit_unit_error__Error(move arg0: Self) -> std.Result<i64, Error> {{ if arg0.refuse {{ .Err(Error {{ err: ErrorImpl {{ code: ErrorCode.ExpectedColon, line: 3, column: 4 }} }}) }} else {{ .Ok(4) }} }}"
    );
    println!("    fn visit_enum_value__de__EnumDeserializer(move arg0: Self, move arg1: EnumDeserializer) -> std.Result<i64, Error> {{ std.Result<i64, Error>.Err(Error {{ err: ErrorImpl {{ code: ErrorCode.ExpectedSomeValue, line: 0, column: 0 }} }}) }}");
    println!("    fn visit_enum_value__de__EnumRefDeserializer____(move arg0: Self, move arg1: EnumRefDeserializer) -> std.Result<i64, Error> {{ std.Result<i64, Error>.Err(Error {{ err: ErrorImpl {{ code: ErrorCode.ExpectedSomeValue, line: 0, column: 0 }} }}) }}");
    println!("    fn visit_enum_value__de__BorrowedCowStrDeserializer____(move arg0: Self, move arg1: BorrowedCowStrDeserializer) -> std.Result<i64, Error> {{ std.Result<i64, Error>.Err(Error {{ err: ErrorImpl {{ code: ErrorCode.ExpectedSomeValue, line: 0, column: 0 }} }}) }}");
    println!("    fn visit_newtype_struct__value__Value(move arg0: Self, arg1: Value) -> std.Result<i64, Error> {{ std.Result<i64, Error>.Err(Error {{ err: ErrorImpl {{ code: ErrorCode.ExpectedSomeValue, line: 0, column: 0 }} }}) }}");
    println!("    fn visit_newtype_struct_value__Value(move arg0: Self, move arg1: Value) -> std.Result<i64, Error> {{ std.Result<i64, Error>.Err(Error {{ err: ErrorImpl {{ code: ErrorCode.ExpectedSomeValue, line: 0, column: 0 }} }}) }}");
    println!("    fn visit_newtype_struct_value__de__MapKeyDeserializer____(move arg0: Self, move arg1: MapKeyDeserializer) -> std.Result<i64, Error> {{ std.Result<i64, Error>.Err(Error {{ err: ErrorImpl {{ code: ErrorCode.ExpectedSomeValue, line: 0, column: 0 }} }}) }}");
    println!("    fn visit_none_error__Error(move arg0: Self) -> std.Result<i64, Error> {{ std.Result<i64, Error>.Err(Error {{ err: ErrorImpl {{ code: ErrorCode.ExpectedSomeValue, line: 0, column: 0 }} }}) }}");
    println!("    fn visit_some__value__Value(move arg0: Self, arg1: Value) -> std.Result<i64, Error> {{ std.Result<i64, Error>.Err(Error {{ err: ErrorImpl {{ code: ErrorCode.ExpectedSomeValue, line: 0, column: 0 }} }}) }}");
    println!("    fn visit_some_value__Value(move arg0: Self, move arg1: Value) -> std.Result<i64, Error> {{ std.Result<i64, Error>.Err(Error {{ err: ErrorImpl {{ code: ErrorCode.ExpectedSomeValue, line: 0, column: 0 }} }}) }}");
    println!("    fn visit_some_value__de__MapKeyDeserializer____(move arg0: Self, move arg1: MapKeyDeserializer) -> std.Result<i64, Error> {{ std.Result<i64, Error>.Err(Error {{ err: ErrorImpl {{ code: ErrorCode.ExpectedSomeValue, line: 0, column: 0 }} }}) }}");
    println!("}}");
    println!("test \"ignored values visit unit\" {{");
    for (name, make) in [
        ("value__Value", "Value.Bool { field0: true }"),
        (
            "map__Map_alloc__string__String__value__Value_",
            "map__Map_alloc__string__String__value__Value__new()",
        ),
    ] {
        println!(
            "    assert match (try {name}_deserialize_ignored_any<i64, MergedVisitor>(move {make}, move MergedVisitor {{ refuse: false }})) {{ .Ok(v) => v == 4, .Err(_) => false }}"
        );
        println!(
            "    assert match (try {name}_deserialize_ignored_any<i64, MergedVisitor>(move {make}, move MergedVisitor {{ refuse: true }})) {{ .Ok(_) => false, .Err(e) => e.value.err.line == 3 }}"
        );
    }
    println!("}}");

    println!("test \"value take\" {{");
    for (case, mut value) in [
        Value::Null,
        Value::Bool(true),
        serde_json::json!("abc"),
        serde_json::json!(-3),
    ]
    .into_iter()
    .enumerate()
    {
        println!("    let v{case} = {}", build(&value));
        let taken = value.take();
        println!(
            "    let t{case} = value__Value_take(mut v{case})\n    assert {}\n    assert {}",
            check(&format!("t{case}"), &taken),
            check(&format!("v{case}"), &value)
        );
    }
    println!("}}");
}

fn n(number: &serde_json::Number) -> String {
    match (number.as_u64(), number.as_i64()) {
        (Some(v), _) => format!("N.PosInt {{ field0: {v} }}"),
        (_, Some(v)) => format!("N.NegInt {{ field0: {v} }}"),
        _ => unreachable!(),
    }
}

fn check_number(name: &str, number: &serde_json::Number) -> String {
    let (kind, value) = match (number.as_u64(), number.as_i64()) {
        (Some(v), _) => ("PosInt", v.to_string()),
        (_, Some(v)) => ("NegInt", v.to_string()),
        _ => unreachable!(),
    };
    format!("(match {name}.n {{ .{kind} {{ field0: x }} => x == {value}, _ => false }})")
}

fn check(name: &str, value: &serde_json::Value) -> String {
    use serde_json::Value;
    match value {
        Value::Null => format!("(match {name} {{ .Null => true, _ => false }})"),
        Value::Bool(v) => {
            format!("(match {name} {{ .Bool {{ field0: b }} => b == {v}, _ => false }})")
        }
        Value::Number(v) => format!(
            "(match {name} {{ .Number {{ field0: q }} => {}, _ => false }})",
            check_number("q", v)
        ),
        Value::String(v) => {
            format!("(match {name} {{ .String {{ field0: s }} => s == {v:?}, _ => false }})")
        }
        _ => unreachable!(),
    }
}

fn build(value: &serde_json::Value) -> String {
    use serde_json::Value;
    match value {
        Value::Null => "Value.Null".into(),
        Value::Bool(v) => format!("Value.Bool {{ field0: {v} }}"),
        Value::Number(v) => format!("Value.Number {{ field0: Number {{ n: {} }} }}", n(v)),
        Value::String(v) => format!("Value.String {{ field0: {v:?} }}"),
        _ => unreachable!(),
    }
}
