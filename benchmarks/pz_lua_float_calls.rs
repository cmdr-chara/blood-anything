//! Rust/Blood probes for the Lua API callers of Java-style f32 formatting.
//! Expected strings are produced by the pinned Rust implementation; private
//! helpers are extracted at generation time by `pz_lua_float_calls.sh`.

use lua_float_calls_extracted::{fstr_oracle, string_value_oracle};
use pz_entity::components::attributes::AttributeValue;
use pz_kahlua::LuaObject;
use pz_lua_api::bind_item_visual::ImmutableColor;
use std::fmt::Write;
use std::io;
use std::path::Path;

#[path = "lua_float_calls_extracted.rs"]
mod lua_float_calls_extracted;

use crate::blood_string;

fn f32_bits(bits: u32) -> f32 {
    f32::from_bits(bits)
}

fn blood_f32(bits: u32) -> String {
    format!("f32.from_bits({bits}u32)")
}

fn blood_f64(bits: u64) -> String {
    format!("f64.from_bits({bits}u64)")
}

const FLOAT_BITS: [u32; 24] = [
    0x0000_0000, // +0.0
    0x8000_0000, // -0.0
    0x3f80_0000, // 1.0
    0xbf80_0000, // -1.0
    0x3f00_0000, // 0.5
    0xbe99_999a, // -0.3
    0x3dcc_cccd, // 0.1
    0x3a83_126f, // 0.001 boundary
    0x3a83_126e, // just below the lower decimal boundary
    0x4b18_9680, // 1e7 boundary
    0x4b18_9681, // just above the decimal-notation range
    0x4974_2400, // 1e6
    0x0000_0001, // minimum positive subnormal
    0x007f_ffff, // maximum subnormal
    0x0080_0000, // minimum positive normal
    0x7f7f_ffff, // maximum finite
    0x7f80_0000, // +inf
    0xff80_0000, // -inf
    0x7fc0_0000, // quiet NaN
    0x7fc0_0001, // NaN payload
    0xffc0_0000, // negative NaN
    0x322b_cc77, // small scientific notation
    0x5a0e_1bca, // large scientific notation
    0xc2f6_e979, // negative scientific notation
];

fn float_tests() -> String {
    let mut test = String::from("test \"lua float string bits and callers\" {\n");
    for bits in FLOAT_BITS {
        let value = f32_bits(bits);
        let expected = fstr_oracle(value);
        writeln!(
            test,
            "    assert fstr({}) == {}",
            blood_f32(bits),
            blood_string(&expected)
        )
        .unwrap();
        let expected = string_value_oracle(&AttributeValue::Float(value));
        writeln!(
            test,
            "    assert string_value(ba_pz_entity.AttributeValue.Float {{ field0: {} }}) == {}",
            blood_f32(bits),
            blood_string(&expected)
        )
        .unwrap();
    }
    test.push_str("}\n");
    test
}

fn color_tests() -> String {
    let cases: [[u32; 4]; 5] = [
        [0x3dcc_cccd, 0x3f80_0000, 0x8000_0000, 0x4b18_9680],
        [0x7fc0_0000, 0x7f80_0000, 0xff80_0000, 0x0000_0001],
        [0x7f7f_ffff, 0xbfc0_0000, 0x322b_cc77, 0x3eaa_aaab],
        [0x0000_0000, 0xffc0_0000, 0x4b18_9681, 0xc2f6_e979],
        [0x0080_0000, 0x007f_ffff, 0x3a83_126f, 0x4974_2400],
    ];
    let mut test = String::from("test \"immutable color lua string float bits\" {\n");
    for (index, bits) in cases.iter().enumerate() {
        let color = ImmutableColor {
            r: f32_bits(bits[0]),
            g: f32_bits(bits[1]),
            b: f32_bits(bits[2]),
            a: f32_bits(bits[3]),
        };
        let expected = color.to_lua_string();
        writeln!(
            test,
            "    let color{index} = ImmutableColor {{ r: {}, g: {}, b: {}, a: {} }}",
            blood_f32(bits[0]),
            blood_f32(bits[1]),
            blood_f32(bits[2]),
            blood_f32(bits[3])
        )
        .unwrap();
        writeln!(
            test,
            "    assert bind_item_visual__ImmutableColor_to_lua_string(color{index}) == {}",
            blood_string(&expected)
        )
        .unwrap();
    }
    test.push_str("}\n");
    test
}

fn attribute_tests() -> String {
    let values = [
        AttributeValue::Long(i64::MIN),
        AttributeValue::Long(i64::MAX),
        AttributeValue::Int(-2_147_000_000),
        AttributeValue::Short(-12345),
        AttributeValue::Byte(-128),
        AttributeValue::Double(f64::from_bits(0x8000_0000_0000_0000)),
        AttributeValue::Double(f64::from_bits(0x7ff0_0000_0000_0000)),
        AttributeValue::Double(1.25e-8),
        AttributeValue::String("é 🚀 $`\\\"".into()),
        AttributeValue::Bool(true),
        AttributeValue::Bool(false),
        AttributeValue::Enum(-7),
        AttributeValue::EnumSet(vec![-128, 0, 127]),
        AttributeValue::EnumStringSet {
            enums: vec![-2, 3],
            strings: vec!["é".into(), "a b".into()],
        },
    ];
    let mut test = String::from("test \"attribute string value variants\" {\n");
    for (index, value) in values.iter().enumerate() {
        let expected = string_value_oracle(value);
        let constructor = match value {
            AttributeValue::Long(v) => {
                format!("ba_pz_entity.AttributeValue.Long {{ field0: {v}i64 }}")
            }
            AttributeValue::Int(v) => format!("ba_pz_entity.AttributeValue.Int {{ field0: {v} }}"),
            AttributeValue::Short(v) => {
                format!("ba_pz_entity.AttributeValue.Short {{ field0: {v}i16 }}")
            }
            AttributeValue::Byte(v) => {
                format!("ba_pz_entity.AttributeValue.Byte {{ field0: {v}i8 }}")
            }
            AttributeValue::Double(v) => format!(
                "ba_pz_entity.AttributeValue.Double {{ field0: {} }}",
                blood_f64(v.to_bits())
            ),
            AttributeValue::Float(v) => format!(
                "ba_pz_entity.AttributeValue.Float {{ field0: {} }}",
                blood_f32(v.to_bits())
            ),
            AttributeValue::String(v) => format!(
                "ba_pz_entity.AttributeValue.String {{ field0: {} }}",
                blood_string(v)
            ),
            AttributeValue::Bool(v) => {
                format!("ba_pz_entity.AttributeValue.Bool {{ field0: {v} }}")
            }
            AttributeValue::Enum(v) => {
                format!("ba_pz_entity.AttributeValue.Enum {{ field0: {v}i8 }}")
            }
            AttributeValue::EnumSet(v) => format!(
                "ba_pz_entity.AttributeValue.EnumSet {{ field0: [{}] }}",
                v.iter()
                    .map(|x| format!("{x}i8"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            AttributeValue::EnumStringSet { enums, strings } => format!(
                "ba_pz_entity.AttributeValue.EnumStringSet {{ enums: [{}], strings: [{}] }}",
                enums
                    .iter()
                    .map(|x| format!("{x}i8"))
                    .collect::<Vec<_>>()
                    .join(", "),
                strings
                    .iter()
                    .map(|x| blood_string(x))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        writeln!(test, "    // variant {index}").unwrap();
        writeln!(
            test,
            "    assert string_value({constructor}) == {}",
            blood_string(&expected)
        )
        .unwrap();
    }
    test.push_str("}\n");
    test
}

pub fn generate(output: &Path) -> io::Result<()> {
    let mut tests = String::from("namespace ba_pz_lua_api\n");
    tests.push_str(&float_tests());
    tests.push_str(&color_tests());
    tests.push_str(&attribute_tests());
    std::fs::write(output.join("lua_float_calls_test.blood"), tests)
}
