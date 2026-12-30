//! Direct observations for ba.py body-coverage on the ten pinned crates.
//! Build this as a separate binary using the benchmark manifest in docs/status.md.
use serde_json::json;

fn main() {
    let mut cases = Vec::new();
    let mut compare = |symbol: &str, body: String| {
        cases.push(json!({"symbol": symbol, "kind": "value", "body": body}));
    };
    match std::env::var("BA_CRATE").expect("set BA_CRATE").as_str() {
        "Rust" => {
            for numbers in [
                &[0usize][..],
                &[7],
                &[0, 5],
                &[14, 21],
                &[8, 12, 24],
                &[48, 0, 36, 12],
            ] {
                let gcd = the_algorithms_rust::math::gcd(numbers);
                compare(
                    "gcd_4",
                    format!(
                        "let numbers: Vec<u64> = {numbers:?}\nassert gcd_4(numbers) == {gcd}u64"
                    ),
                );
            }
        }
        "imageproc" => {
            for (top, height) in [(-10, 2), (-1, 1), (0, 1), (1, 13), (100, 256)] {
                let rect = imageproc::rect::Rect::at(0, top).of_size(1, height);
                let bottom = rect.bottom();
                compare(
                    "rect__Rect_bottom",
                    format!(
                        "let r = Rect {{ left: 0, top: {top}, width: 1, height: {height} }}\nassert rect__Rect_bottom(r) == {bottom}"
                    ),
                );
            }
        }
        "itertools" => {
            use itertools::EitherOrBoth::{Both, Left, Right};
            for (value, variant) in [
                (Left(-7i32), "Left { field0: -7 }"),
                (Right(8u32), "Right { field0: 8 }"),
                (Both(-7, 8), "Both { field0: -7, field1: 8 }"),
            ] {
                for (method, expected) in [
                    ("has_left", value.has_left()),
                    ("has_right", value.has_right()),
                ] {
                    let name = format!("either_or_both__EitherOrBoth_A__B__{method}");
                    compare(
                        &name,
                        format!(
                            "let v = EitherOrBoth<i32, u32>.{variant}\nassert {name}<i32, u32>(v) == {expected}"
                        ),
                    );
                }
            }
        }
        "itoa" => {
            for x in [0u8, 1, 9, 10, 11, 99, 100, 101, 254, 255] {
                let mut buffer = itoa::Buffer::new();
                let expected = buffer.format(x);
                compare(
                    "Buffer_format",
                    format!(
                        "let b = Buffer_new()\nassert Buffer_format<[Option<u8>; 3], u8>(mut b, {x}u8) == {expected:?}"
                    ),
                );
            }
        }
        "ryu" => {
            for x in [
                0.0f32,
                -0.0,
                f32::from_bits(1),
                f32::MIN_POSITIVE,
                f32::MIN,
                f32::MAX,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::NAN,
            ] {
                let mut buffer = ryu::Buffer::new();
                let expected = buffer.format(x);
                let bits = x.to_bits();
                compare(
                    "buffer__Buffer_format",
                    format!(
                        "let b = buffer__Buffer_new()\nassert buffer__Buffer_format<f32>(mut b, f32.from_bits({bits})) == {expected:?}"
                    ),
                );
            }
        }
        "regex" => {
            for (pattern, text) in [
                ("^", ""),
                ("$", "α"),
                ("a", "αa"),
                ("α", "aα"),
                (".+", "abα"),
            ] {
                let m = regex::Regex::new(pattern).unwrap().find(text).unwrap();
                compare(
                    "regex__string__Match__h__len",
                    format!(
                        "let m = regex__string__Match__h__new({text:?}, {}, {})\nassert regex__string__Match__h__len(m) == {}u64",
                        m.start(),
                        m.end(),
                        m.len()
                    ),
                );
            }
        }
        "log" => {
            use log::Level::*;
            for level in [Error, Warn, Info, Debug, Trace] {
                compare(
                    "Level_as_str",
                    format!(
                        "assert Level_as_str(Level.{level:?}) == {:?}",
                        level.as_str()
                    ),
                );
            }
        }
        "json" => {
            for (value, variant) in [
                (json!(null), "Null"),
                (json!(true), "Bool { field0: true }"),
                (json!(false), "Bool { field0: false }"),
            ] {
                compare(
                    "value__Value_is_null",
                    format!(
                        "assert value__Value_is_null(Value.{variant}) == {}",
                        value.is_null()
                    ),
                );
            }
        }
        "image" => {
            use image::ColorType::*;
            for color in [
                L8, La8, Rgb8, Rgba8, L16, La16, Rgb16, Rgba16, Rgb32F, Rgba32F,
            ] {
                compare(
                    "color__ColorType_bytes_per_pixel",
                    format!(
                        "assert color__ColorType_bytes_per_pixel(.{color:?}) == {}u8",
                        color.bytes_per_pixel()
                    ),
                );
            }
        }
        "libm" => {
            for x in [
                0.0f32,
                -0.0,
                0.5,
                -0.5,
                1.0,
                -1.25,
                f32::from_bits(1),
                f32::MAX,
                f32::INFINITY,
                f32::NEG_INFINITY,
            ] {
                let bits = x.to_bits();
                let generic = libm::generic::ceil(x);
                for (symbol, args, result) in [
                    ("ceil", "<u32, i32, f32>", generic),
                    ("ceil__f32", "", generic),
                    ("ceilf", "", libm::ceilf(x)),
                ] {
                    compare(
                        symbol,
                        format!(
                            "assert {symbol}{args}(f32.from_bits({bits})).to_bits() == {}u32",
                            result.to_bits()
                        ),
                    );
                }
            }
        }
        name => panic!("unknown crate {name}"),
    }
    println!("{}", serde_json::to_string(&cases).unwrap());
}
