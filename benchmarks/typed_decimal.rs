//! Append the pinned itoa and ryu helpers and power tables before compiling.
//! See docs/status.md for the extraction and test commands.
use std::fmt::Debug;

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

fn main() {
    println!("namespace baport");
    match std::env::args().nth(1).as_deref() {
        Some("itoa") => {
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
