//! Append the pinned itoa and ryu helpers and power tables before compiling.
//! See docs/status.md for the extraction and test commands.
use common::*;
use f2s_intrinsics::{mul_pow5_div_pow2, mul_pow5_inv_div_pow2};
use std::fmt::Debug;

fn quotient_remainder() {
    let divisor = 10_000_000_000_000_000u128;
    let mut inputs = vec![0, 1, u128::MAX - 1, u128::MAX];
    for boundary in [divisor, 1 << 64, 1 << 127, divisor * divisor, u128::MAX / divisor * divisor] {
        inputs.extend([boundary - 1, boundary, boundary + 1]);
    }
    println!("test \"Quotient and remainder at decimal boundaries\" {{");
    for x in inputs {
        let (quot, rem) = div_rem_1e16(x);
        println!("    let result = div_rem_1e16(({}u64, {}u64))", x as u64, x >> 64);
        println!("    assert result.0.0 == {}u64 && result.0.1 == {}u64", quot as u64, quot >> 64);
        println!("    assert result.1 == {rem}u64");
    }
    println!("}}");
}

fn high_products() {
    let inputs = [
        0,
        1,
        (1 << 32) - 1,
        1 << 32,
        u64::MAX as u128,
        1 << 64,
        (1 << 96) + 1,
        1 << 127,
        u128::MAX - 1,
        u128::MAX,
    ];
    let words = |n: u128| format!("({}u64, {}u64)", n as u64, n >> 64);
    for x in inputs {
        println!("test \"mulhi {x}\" {{");
        for (i, y) in inputs.into_iter().enumerate() {
            let expected = mulhi(x, y);
            println!("    let p{i} = mulhi({}, {})", words(x), words(y));
            println!(
                "    assert p{i}.0 == {} && p{i}.1 == {}",
                expected as u64,
                expected >> 64
            );
        }
        println!("}}");
    }
}

fn shifted_products() {
    for (name, factors) in [
        ("direct", &d2s::DOUBLE_POW5_SPLIT[..]),
        ("inverse", &d2s::DOUBLE_POW5_INV_SPLIT[..]),
    ] {
        let low: Vec<_> = factors.iter().map(|p| p.0).collect();
        let high: Vec<_> = factors.iter().map(|p| p.1).collect();
        for (m, shift) in [
            (1, 64),
            ((1 << 53) - 1, 127),
            (u64::MAX, 128),
            (u64::MAX, 191),
        ] {
            let expected: Vec<_> = factors.iter().map(|p| mul_shift_64(m, p, shift)).collect();
            println!("test \"mul_shift_64 {name} shift {shift}\" {{");
            println!("    let low: Vec<u64> = {low:?}");
            println!("    let high: Vec<u64> = {high:?}");
            println!("    let expected: Vec<u64> = {expected:?}");
            println!("    for i in 0u64..expected.len() {{");
            println!("        assert mul_shift_64({m}, (low[i], high[i]), {shift}) == expected[i]");
            println!("    }}\n}}");
        }
    }
}

fn decimal32() {
    // Zero and non-finite values bypass f2d in the Rust formatter.
    for mantissa in [0, 1, 0x40_0000, 0x7f_ffff] {
        let start = u32::from(mantissa == 0);
        let decimals: Vec<_> = (start..255).map(|e| f2s::f2d(mantissa, e)).collect();
        let values: Vec<_> = decimals.iter().map(|d| d.mantissa).collect();
        let powers: Vec<_> = decimals.iter().map(|d| d.exponent).collect();
        println!("test \"finite f32 mantissa {mantissa}\" {{");
        println!("    let values: Vec<u32> = {values:?}");
        println!("    let powers: Vec<i32> = {powers:?}");
        println!("    for i in 0u64..values.len() {{");
        println!("        let result = f2d({mantissa}, i.to_u32() + {start})");
        println!("        assert result.mantissa == values[i]");
        println!("        assert result.exponent == powers[i]");
        println!("    }}\n}}");
    }
}

fn powers<T: Debug>(name: &str, output: &str, limit: i32, reference: fn(i32) -> T) {
    let expected: Vec<_> = (0..=limit).map(reference).collect();
    println!("test \"{name} exponents\" {{");
    println!("    let expected: Vec<{output}> = {expected:?}");
    println!("    for i in 0u64..expected.len() {{");
    println!("        assert {name}(i.to_i32()) == expected[i]");
    println!("    }}\n}}");
}

fn multipliers(name: &str, length: usize, reference: fn(u32, u32, i32) -> u32) {
    // Keep the shifted result within u32 for every factor, and exercise
    // both endpoints of the valid shift range (33..=95).
    for (m, shift) in [(15, 33), (0x7f_ffff, 54), (u32::MAX, 62), (u32::MAX, 95)] {
        let expected: Vec<_> = (0..length).map(|i| reference(m, i as u32, shift)).collect();
        println!("test \"{name} shift {shift}\" {{");
        println!("    let expected: Vec<u32> = {expected:?}");
        println!("    for i in 0u64..expected.len() {{");
        println!("        assert {name}({m}, i.to_u32(), {shift}) == expected[i]");
        println!("    }}\n}}");
    }
}

fn check_float<T: Sealed>(ty: &str, bits: impl std::fmt::Display, value: T) {
    let input = format!("{ty}.from_bits({bits})");
    println!(
        "    assert {ty}_is_nonfinite({input}) == {}",
        value.is_nonfinite()
    );
    if value.is_nonfinite() {
        println!(
            "    assert {ty}_format_nonfinite({input}) == {:?}",
            value.format_nonfinite()
        );
    }
}

fn nonfinite() {
    println!("test \"infinities and NaN payloads\" {{");
    for sign in [0, 1u32 << 31] {
        for bits in [
            0,
            1,
            0x3f80_0000,
            0x7f7f_ffff,
            0x7f80_0000,
            0x7f80_0001,
            0x7fc0_0000,
            0x7fff_ffff,
        ] {
            let bits = bits | sign;
            check_float("f32", bits, f32::from_bits(bits));
        }
    }
    for sign in [0, 1u64 << 63] {
        for bits in [
            0,
            1,
            0x3ff0_0000_0000_0000,
            0x7fef_ffff_ffff_ffff,
            0x7ff0_0000_0000_0000,
            0x7ff0_0000_0000_0001,
            0x7ff8_0000_0000_0000,
            0x7fff_ffff_ffff_ffff,
        ] {
            let bits = bits | sign;
            check_float("f64", bits, f64::from_bits(bits));
        }
    }
    println!("}}");
}

fn main() {
    println!("namespace baport");
    match std::env::args().nth(1).as_deref() {
        Some("itoa") => {
            high_products();
            quotient_remainder();
            let expected: Vec<u32> = (0..10_000)
                .map(|i| {
                    let (q, r) = divmod100(i);
                    (q << 16) | r
                })
                .collect();
            println!("test \"divmod100 domain\" {{");
            println!("    let expected: Vec<u32> = {expected:?}");
            println!("    for i in 0u64..expected.len() {{");
            println!("        let pair = divmod100(i.to_u32())");
            println!("        assert pair.0 == (expected[i] >> 16)");
            println!("        assert pair.1 == (expected[i] & 65535)");
            println!("    }}\n}}");
        }
        Some("ryu") => {
            shifted_products();
            decimal32();
            nonfinite();
            multipliers(
                "mul_pow5_inv_div_pow2",
                d2s::DOUBLE_POW5_INV_SPLIT.len(),
                mul_pow5_inv_div_pow2,
            );
            multipliers(
                "mul_pow5_div_pow2",
                d2s::DOUBLE_POW5_SPLIT.len(),
                mul_pow5_div_pow2,
            );
            powers("log2_pow5", "i32", 3528, log2_pow5);
            powers("pow5bits", "i32", 3528, pow5bits);
            powers("ceil_log2_pow5", "i32", 3528, ceil_log2_pow5);
            powers("log10_pow2", "u32", 1650, log10_pow2);
            powers("log10_pow5", "u32", 2620, log10_pow5);
            println!("test \"decimal digit boundaries\" {{");
            for exponent in 0..9 {
                let power = 10u32.pow(exponent);
                for v in [power - 1, power, power * 10 - 1] {
                    println!("    assert decimal_length9({v}) == {}", decimal_length9(v));
                }
            }
            println!("}}");
        }
        _ => panic!("expected itoa or ryu"),
    }
}
