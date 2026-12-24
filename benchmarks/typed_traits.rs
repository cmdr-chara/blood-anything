use image::metadata::{CicpColorPrimaries, CicpTransferCharacteristics};
use serde_core::Deserializer;
use serde_core::de::{self, Visitor};
use serde_json::{Map, Number, Result, Value};

mod parser {
    use super::{Result, de};
    include!("parser_number.rs");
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
    println!("impl BaTrait_traits_Pixel<u8> for TestPixel {{}}");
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
