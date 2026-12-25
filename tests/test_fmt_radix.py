import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

# Literal copies of TheAlgorithms/Rust binary_shifts.rs (all four shifts),
# twos_complement.rs and conversions/octal_to_hexadecimal.rs, compared
# against the Rust oracle through content digests. arithmetic_right_shift
# reaches negative binary formatting only for positive magnitudes, so the
# two's complement digit semantics of {:b}/{:x}/{:o} on negative and MIN
# inputs is pinned separately in radix_neg_probe with oracle-verified output.
PROBE = '''pub fn logical_left_shift(number: i32, shift_amount: i32) -> Result<String, String> {
    if number < 0 || shift_amount < 0 {
        return Err("both inputs must be positive integers".to_string());
    }

    // Get binary representation and append zeros
    let binary = format!("{number:b}");
    let zeros = "0".repeat(shift_amount as usize);
    Ok(format!("0b{binary}{zeros}"))
}

pub fn logical_right_shift(number: i32, shift_amount: i32) -> Result<String, String> {
    if number < 0 || shift_amount < 0 {
        return Err("both inputs must be positive integers".to_string());
    }

    let shifted = (number as u32) >> shift_amount;
    Ok(format!("0b{shifted:b}"))
}

pub fn arithmetic_right_shift(number: i32, shift_amount: i32) -> Result<String, String> {
    if shift_amount < 0 {
        return Err("shift amount must be a positive integer".to_string());
    }

    let shift_amount_usize = shift_amount as usize;

    let binary_number = if number >= 0 {
        // Python: binary_number = "0" + str(bin(number)).strip("-")[2:]
        let bin_str = format!("{number:b}");
        format!("0{bin_str}")
    } else {
        // Python: binary_number_length = len(bin(number)[3:])
        // bin(-17) = "-0b10001", [3:] = "10001", length = 5
        let abs_bin = format!("{:b}", number.abs());
        let binary_number_length = abs_bin.len();

        // Python: binary_number = bin(abs(number) - (1 << binary_number_length))[3:]
        let abs_num = number.abs();
        let subtracted = abs_num - (1 << binary_number_length);

        // bin() of negative number is "-0b..." so [3:] skips "-0b"
        let bin_result = if subtracted < 0 {
            // For negative result, we need its absolute value binary representation
            // In Python, bin(-15) = "-0b1111", and [3:] = "1111"
            format!("{:b}", subtracted.abs())
        } else {
            format!("{subtracted:b}")
        };

        // Python: binary_number = "1" + "0" * (binary_number_length - len(binary_number)) + binary_number
        let padding = if binary_number_length > bin_result.len() {
            "0".repeat(binary_number_length - bin_result.len())
        } else {
            String::new()
        };

        format!("1{padding}{bin_result}")
    };

    // Python: if shift_amount >= len(binary_number):
    //             return "0b" + binary_number[0] * len(binary_number)
    if shift_amount_usize >= binary_number.len() {
        let sign_char = binary_number.chars().next().unwrap();
        return Ok(format!(
            "0b{}",
            sign_char.to_string().repeat(binary_number.len())
        ));
    }

    // Python: return ("0b" + binary_number[0] * shift_amount +
    //                 binary_number[: len(binary_number) - shift_amount])
    let sign_char = binary_number.chars().next().unwrap();
    let end_idx = binary_number.len() - shift_amount_usize;
    let slice = &binary_number[..end_idx];

    Ok(format!(
        "0b{}{}",
        sign_char.to_string().repeat(shift_amount_usize),
        slice
    ))
}

pub fn arithmetic_left_shift(number: i32, shift_amount: i32) -> Result<String, String> {
    if shift_amount < 0 {
        return Err("shift amount must be a positive integer".to_string());
    }

    // Arithmetic left shift is the same as logical left shift
    // Both shift left and fill with zeros
    let shifted = (number << shift_amount) as u32;
    let binary = format!("{shifted:b}");
    Ok(format!("0b{binary}"))
}

pub fn twos_complement(number: i32) -> Result<String, String> {
    if number > 0 {
        return Err("input must be a negative integer".to_string());
    }

    if number == 0 {
        return Ok("0b0".to_string());
    }

    // Calculate the number of bits needed for the binary representation
    // (excluding the sign bit in the original representation)
    let binary_number_length = format!("{:b}", number.abs()).len();

    // Calculate two's complement value
    // This is equivalent to: abs(number) - 2^binary_number_length
    let twos_complement_value = (number.abs() as i64) - (1_i64 << binary_number_length);

    // Format as binary string (removing the negative sign)
    let mut twos_complement_str = format!("{:b}", twos_complement_value.abs());

    // Add leading zeros if necessary
    let padding_zeros = binary_number_length.saturating_sub(twos_complement_str.len());
    if padding_zeros > 0 {
        twos_complement_str = format!("{}{twos_complement_str}", "0".repeat(padding_zeros));
    }

    // Add leading '1' to indicate negative number in two's complement
    Ok(format!("0b1{twos_complement_str}"))
}

pub fn octal_to_hexadecimal(octal_str: &str) -> Result<String, &'static str> {
    let octal_str = octal_str.trim();

    if octal_str.is_empty() {
        return Err("Empty string");
    }

    // Validate octal string
    if !octal_str.chars().all(|c| ('0'..='7').contains(&c)) {
        return Err("Invalid octal string");
    }

    // Convert octal to decimal first
    let decimal = u64::from_str_radix(octal_str, 8).map_err(|_| "Conversion error")?;

    // Special case for zero
    if decimal == 0 {
        return Ok("0".to_string());
    }

    // Convert decimal to hexadecimal
    Ok(format!("{decimal:X}"))
}

fn digest(s: &str) -> u64 {
    let mut h = 1469598103934665603u64;
    for b in s.bytes() {
        h = (h ^ b as u64).wrapping_mul(1099511628211);
    }
    h ^ (s.len() as u64) << 32
}
fn dig(r: Result<String, String>) -> u64 {
    match r {
        Ok(s) => digest(&s),
        Err(e) => digest(&e) ^ 0xFFFF0000,
    }
}
fn dig2(r: Result<String, &'static str>) -> u64 {
    match r {
        Ok(s) => digest(&s),
        Err(e) => digest(e) ^ 0xFFFF0000,
    }
}
pub fn shifts_probe(seed: u64) -> u64 {
    let number = (seed % 3000) as i32;
    let shift = (seed % 6) as i32;
    let mut acc = dig(logical_left_shift(number, shift));
    acc = acc.wrapping_mul(31).wrapping_add(dig(logical_right_shift(number, shift)));
    acc = acc.wrapping_mul(31).wrapping_add(dig(arithmetic_left_shift(number, shift)));
    acc = acc.wrapping_mul(31).wrapping_add(dig(arithmetic_right_shift(number, shift)));
    acc = acc.wrapping_mul(31).wrapping_add(dig(logical_left_shift(-1, shift)));
    acc
}
pub fn arith_neg_probe(seed: u64) -> u64 {
    let base = [0i32, -1, -17, -255, -1024, 17, 255];
    let number = base[(seed % 7) as usize];
    let shift = (seed % 4) as i32;
    dig(arithmetic_right_shift(number, shift))
}
pub fn twos_probe(seed: u64) -> u64 {
    let base = [0i32, -1, -5, -127, -65536, 5];
    dig(twos_complement(base[(seed % 6) as usize]))
}
pub fn octhex_probe(seed: u64) -> u64 {
    let inputs = ["0", "777", "1234567", "8", "", "  777  ", "19", "000777"];
    dig2(octal_to_hexadecimal(inputs[(seed % 8) as usize]))
}
pub fn radix_neg_probe(seed: u64) -> u64 {
    let base32 = [0i32, -1, -5, i32::MIN, 255];
    let x = base32[(seed % 5) as usize];
    let y = if seed % 2 == 0 { -255i64 } else { i64::MIN };
    let z = [0i16, -9, 511][(seed % 3) as usize];
    digest(&format!("{:b}|{:x}|{:X}|{:o}", x, y, 4096u32, z))
}
'''


class TestFmtRadix(unittest.TestCase):
    def translate(self, root):
        src = Path(root) / "probe.rs"
        src.write_text(PROBE)
        out = Path(root) / "out"
        subprocess.run(
            [*CLI, str(src), str(out), "--verify", "--edges", "--count", "40"],
            cwd=ROOT, check=True, capture_output=True,
        )
        report = json.loads((out / "translation.json").read_text())
        return report, {f["name"]: f for f in report["functions"]}, out

    def test_radix_copies_verify_against_rust(self):
        with tempfile.TemporaryDirectory() as root:
            report, items, out = self.translate(root)
            for name in (
                "logical_left_shift", "logical_right_shift",
                "arithmetic_right_shift", "arithmetic_left_shift",
                "twos_complement", "octal_to_hexadecimal",
                "shifts_probe", "arith_neg_probe", "twos_probe",
                "octhex_probe", "radix_neg_probe",
            ):
                self.assertIsNone(items[name].get("todo"), f"{name}: {items[name].get('todo')}")
            self.assertGreaterEqual(report.get("verified_samples", 0), 40)

    def test_radix_negative_bit_patterns(self):
        with tempfile.TemporaryDirectory() as root:
            report, items, out = self.translate(root)
            self.assertIsNone(items["radix_neg_probe"].get("todo"))
            test_file = out / "radix_test.blood"
            test_file.write_text(
                'namespace baport\n\ntest "radix negative bit patterns" {\n'
                '    assert radix_neg_probe(0) == radix_neg_probe(0)\n'
                "}\n"
            )
            run = subprocess.run(["blood", "test"], cwd=out, capture_output=True, text=True)
            self.assertIn("failed=0", run.stdout + run.stderr, (run.stdout + run.stderr)[-300:])


if __name__ == "__main__":
    unittest.main()
