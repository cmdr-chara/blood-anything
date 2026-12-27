//! Differential proofs for pz-core Java float formatting callers.

mod extracted_core {
    include!("decimal_digits_extracted.rs");

    pub fn digits(v: f64, single: bool) -> (Vec<u8>, i32) {
        decimal_digits(v, single)
    }
}

use pz_core::core::ColorInfo;
use pz_core::debug::{self, FmtArg};
use std::fmt::Write;

fn f32_expr(value: f32) -> String {
    format!("f32.from_bits({}u32)", value.to_bits())
}

fn f64_expr(value: f64) -> String {
    format!("f64.from_bits({}u64)", value.to_bits())
}

fn blood_string(value: &str) -> String {
    format!("{value:?}").replace('$', "\\u{24}")
}

fn digit_cases() -> Vec<(&'static str, f64, bool)> {
    vec![
        ("positive zero double", 0.0, false),
        ("negative zero single", -0.0, true),
        ("one single", 1.0, true),
        ("tenth single", 0.1, true),
        ("fractional million single", 1000000.25, true),
        ("large single", 1e20, true),
        ("tiny single", f64::from(f32::from_bits(1)), true),
        ("max single", f64::from(f32::MAX), true),
        ("negative single", -1234567.0, true),
        ("one double", 1.0, false),
        ("tenth double", 0.1, false),
        ("large double", 1e300, false),
        ("tiny double", f64::from_bits(1), false),
        ("max double", f64::MAX, false),
        ("negative double", -5.960464477539063e-8, false),
    ]
}

fn float_cases() -> Vec<(&'static str, f32)> {
    vec![
        ("positive zero", 0.0),
        ("negative zero", -0.0),
        ("one", 1.0),
        ("tenth", 0.1),
        ("lower decimal boundary", 0.001),
        ("below lower boundary", f32::from_bits(0x3a83126e)),
        ("upper decimal", 9999999.0),
        ("upper scientific boundary", 10000000.0),
        ("fractional million", 1000000.25),
        ("large power", 1e20),
        ("small power", 1e-20),
        ("minimum subnormal", f32::from_bits(1)),
        ("maximum finite", f32::MAX),
        ("negative decimal", -1234567.0),
        ("negative scientific", -0.00001234567),
        ("infinity", f32::INFINITY),
        ("negative infinity", f32::NEG_INFINITY),
        ("nan", f32::NAN),
    ]
}

fn fmt_arg_cases(float_cases: &[(&'static str, f32)]) -> Vec<(String, FmtArg)> {
    let mut cases = vec![
        ("null".to_string(), FmtArg::Null),
        ("bool true".to_string(), FmtArg::Bool(true)),
        ("bool false".to_string(), FmtArg::Bool(false)),
        ("char ascii".to_string(), FmtArg::Char('A')),
        ("char null".to_string(), FmtArg::Char('\0')),
        ("char unicode".to_string(), FmtArg::Char('🦀')),
        ("int minimum".to_string(), FmtArg::Int(i32::MIN)),
        ("int maximum".to_string(), FmtArg::Int(i32::MAX)),
        ("long minimum".to_string(), FmtArg::Long(i64::MIN)),
        ("long maximum".to_string(), FmtArg::Long(i64::MAX)),
        ("double zero".to_string(), FmtArg::Double(-0.0)),
        ("double decimal".to_string(), FmtArg::Double(1000000000000000.25)),
        ("double tiny".to_string(), FmtArg::Double(f64::from_bits(1))),
        ("double infinity".to_string(), FmtArg::Double(f64::NEG_INFINITY)),
        ("double nan".to_string(), FmtArg::Double(f64::NAN)),
        ("string empty".to_string(), FmtArg::Str(String::new())),
        (
            "string unicode".to_string(),
            FmtArg::Str("雪🦀\n\t".to_string()),
        ),
        (
            "object text".to_string(),
            FmtArg::Object {
                class: "example.Class".to_string(),
                text: "object text 雪".to_string(),
                hash: -123,
            },
        ),
    ];
    for (name, value) in float_cases {
        cases.push((format!("float {name}"), FmtArg::Float(*value)));
    }
    cases
}

fn color_cases() -> Vec<(&'static str, ColorInfo)> {
    vec![
        ("white", ColorInfo::new(1.0, 1.0, 1.0, 1.0)),
        (
            "decimals",
            ColorInfo::new(0.1, 1000000.25, 1e-20, -1234567.0),
        ),
        (
            "zeros",
            ColorInfo::new(0.0, -0.0, f32::from_bits(1), f32::MAX),
        ),
        (
            "non finite",
            ColorInfo::new(f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.0),
        ),
    ]
}

fn fmt_arg_expr(value: &FmtArg) -> String {
    match value {
        FmtArg::Null => ".Null".to_string(),
        FmtArg::Bool(v) => format!(".Bool {{ field0: {v} }}"),
        FmtArg::Char(v) => format!(".Char {{ field0: {}u32 }}", *v as u32),
        FmtArg::Int(v) => format!(".Int {{ field0: {v}i32 }}"),
        FmtArg::Long(v) => format!(".Long {{ field0: {v}i64 }}"),
        FmtArg::Float(v) => format!(".Float {{ field0: {} }}", f32_expr(*v)),
        FmtArg::Double(v) => format!(".Double {{ field0: {} }}", f64_expr(*v)),
        FmtArg::Str(v) => format!(".Str {{ field0: {} }}", blood_string(v)),
        FmtArg::Object { class, text, hash } => format!(
            ".Object {{ class: {}, text: {}, hash: {hash}i32 }}",
            blood_string(class),
            blood_string(text)
        ),
    }
}

fn color_expr(value: ColorInfo) -> String {
    format!(
        "ColorInfo {{ r: {}, g: {}, b: {}, a: {} }}",
        f32_expr(value.r),
        f32_expr(value.g),
        f32_expr(value.b),
        f32_expr(value.a)
    )
}

fn emit_digit_case(out: &mut String, name: &str, value: f64, single: bool) {
    let (digits, exponent) = extracted_core::digits(value, single);
    writeln!(out, "test \"core decimal digits {name}\" {{").unwrap();
    writeln!(
        out,
        "    let (digits, exponent): (Vec<u8>, i32) = decimal_digits({}, {single})",
        f64_expr(value)
    )
    .unwrap();
    writeln!(out, "    assert digits.len() == {}u64", digits.len()).unwrap();
    for (index, digit) in digits.iter().enumerate() {
        writeln!(out, "    assert digits[{index}] == {digit}u8").unwrap();
    }
    writeln!(out, "    assert exponent == {exponent}").unwrap();
    out.push_str("}\n\n");
}

fn emit_float_case(out: &mut String, name: &str, value: f32) {
    let expected = debug::java_float_to_string(value);
    writeln!(out, "test \"core java float {name}\" {{").unwrap();
    writeln!(
        out,
        "    assert java_float_to_string({}) == {}",
        f32_expr(value),
        blood_string(&expected)
    )
    .unwrap();
    out.push_str("}\n\n");
}

fn emit_fmt_arg_case(out: &mut String, name: &str, value: &FmtArg) {
    let expected = value.to_java_string();
    writeln!(out, "test \"core fmt arg {name}\" {{").unwrap();
    writeln!(
        out,
        "    assert debug__FmtArg_to_java_string({}) == {}",
        fmt_arg_expr(value),
        blood_string(&expected)
    )
    .unwrap();
    out.push_str("}\n\n");
}

fn emit_color_case(out: &mut String, name: &str, value: ColorInfo) {
    let expected = value.to_string();
    writeln!(out, "test \"core color {name}\" {{").unwrap();
    writeln!(
        out,
        "    assert core__ColorInfo_fmt({}) == {}",
        color_expr(value),
        blood_string(&expected)
    )
    .unwrap();
    out.push_str("}\n\n");
}

pub fn generate(output: &std::path::Path) -> std::io::Result<()> {
    let mut blood = String::from("namespace ba_pz_core\n\n");
    for (name, value, single) in digit_cases() {
        emit_digit_case(&mut blood, name, value, single);
    }
    let floats = float_cases();
    for (name, value) in &floats {
        emit_float_case(&mut blood, name, *value);
    }
    for (name, value) in fmt_arg_cases(&floats) {
        emit_fmt_arg_case(&mut blood, &name, &value);
    }
    for (name, value) in color_cases() {
        emit_color_case(&mut blood, name, value);
    }
    std::fs::write(output.join("core_float_calls_test.blood"), blood)
}
