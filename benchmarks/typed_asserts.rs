//! Runtime comparisons for bodies that use assert_eq! or assert_ne!.
#[allow(dead_code)]
mod original {
    type Byte = u8;
    type Word = u32;
    include!("assert_helpers.rs");
}
use original::{add_then_div, bytes_to_word, h2b};

pub fn algorithms() {
    println!("test \"aes bytes_to_word assert shape\" {{");
    for x in [0u32, 1, 255, 256, 0xDEADBEEF, u32::MAX] {
        let bytes = x.to_le_bytes();
        println!(
            "    assert bytes_to_word({bytes:?}) == {}",
            bytes_to_word(&bytes)
        );
    }
    let bytes = [0u8, 1, 128, 0xA5, 255];
    for n in [0, 1, 8, 27, 40, 99] {
        let bits = h2b(&bytes, n);
        println!(
            "    let bits{n}: Vec<bool> = h2b({bytes:?}, {n})\n    assert bits{n}.len() == {}",
            bits.len()
        );
        for (i, bit) in bits.iter().enumerate() {
            println!("    assert bits{n}[{i}] == {bit}");
        }
    }
    println!("}}");
}

pub fn itertools() {
    println!("test \"itertools add_then_div debug assert shape\" {{");
    for (n, a, d) in [
        (0usize, 0usize, 1usize),
        (7, 3, 2),
        (100, 29, 7),
        (usize::MAX / 2, 5, 3),
        (usize::MAX - 1, 1, usize::MAX),
    ] {
        if let Some(v) = add_then_div(n, a, d) {
            println!("    assert add_then_div({n}u64, {a}u64, {d}u64) == .Some({v}u64)");
        }
    }
    println!("}}");
}

pub fn libm() {
    println!("test \"libm cast roundtrip assert shapes\" {{");
    for x in [0i64, -1, 127, -128] {
        let bits32 = (x as i8) as f32;
        let bits64 = (x as i8) as f64;
        println!(
            "    assert i8_cast_13({x}i8).to_bits() == {}u32",
            bits32.to_bits()
        );
        println!(
            "    assert i8_cast_14({x}i8).to_bits() == {}u64",
            bits64.to_bits()
        );
    }
    for x in [-32768i64, -1, 0, 1, 32767] {
        println!(
            "    assert i16_cast_13({x}i16).to_bits() == {}u32",
            ((x as i16) as f32).to_bits()
        );
        println!(
            "    assert i16_cast_14({x}i16).to_bits() == {}u64",
            ((x as i16) as f64).to_bits()
        );
    }
    for x in [i32::MIN as i64, -1, 0, 1, i32::MAX as i64] {
        println!(
            "    assert i32_cast_13({x}i32).to_bits() == {}u32",
            ((x as i32) as f32).to_bits()
        );
        println!(
            "    assert i32_cast_14({x}i32).to_bits() == {}u64",
            ((x as i32) as f64).to_bits()
        );
    }
    for x in [i64::MIN, -1, 0, 1, i64::MAX] {
        println!(
            "    assert i64_cast_13({x}i64).to_bits() == {}u32",
            (x as f32).to_bits()
        );
        println!(
            "    assert i64_cast_14({x}i64).to_bits() == {}u64",
            (x as f64).to_bits()
        );
    }
    println!("}}");
}
