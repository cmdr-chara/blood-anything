import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

PROBE = r'''
use std::fmt::Write;

const B32_CHARSET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

pub fn base32_encode(data: &[u8]) -> Vec<u8> {
    if data.is_empty() {
        return Vec::new();
    }
    let mut binary_data = String::with_capacity(data.len() * 8);
    for byte in data {
        write!(binary_data, "{byte:08b}").unwrap();
    }
    let padding_needed = (5 - (binary_data.len() % 5)) % 5;
    for _ in 0..padding_needed {
        binary_data.push('0');
    }
    let mut result = Vec::new();
    for chunk in binary_data.as_bytes().chunks(5) {
        let chunk_str = std::str::from_utf8(chunk).unwrap();
        let index = usize::from_str_radix(chunk_str, 2).unwrap();
        result.push(B32_CHARSET[index]);
    }
    while !result.len().is_multiple_of(8) {
        result.push(b'=');
    }
    result
}

pub fn base32_decode(data: &[u8]) -> Result<Vec<u8>, String> {
    if data.is_empty() {
        return Ok(Vec::new());
    }
    let data_str = std::str::from_utf8(data).map_err(|_| "Invalid UTF-8 in base32 data".to_string())?;
    let data_stripped = data_str.trim_end_matches('=');
    let mut binary_chunks = String::with_capacity(data_stripped.len() * 5);
    for ch in data_stripped.chars() {
        let index = B32_CHARSET
            .iter()
            .position(|&c| c == ch as u8)
            .ok_or_else(|| format!("Invalid base32 character: {ch}"))?;
        write!(binary_chunks, "{index:05b}").unwrap();
    }
    let mut result = Vec::new();
    for chunk in binary_chunks.as_bytes().chunks(8) {
        if chunk.len() == 8 {
            let chunk_str = std::str::from_utf8(chunk).unwrap();
            let byte_value = u8::from_str_radix(chunk_str, 2)
                .map_err(|_| "Failed to parse binary chunk".to_string())?;
            result.push(byte_value);
        }
    }
    Ok(result)
}

fn digest_text(s: &str) -> u64 {
    let mut h = 1469598103934665603u64;
    for b in s.bytes() {
        h = (h ^ b as u64).wrapping_mul(1099511628211);
    }
    h ^ (s.len() as u64) << 32
}

fn digest_bytes(values: &[u8]) -> u64 {
    let mut h = 1469598103934665603u64;
    for b in values {
        h = (h ^ *b as u64).wrapping_mul(1099511628211);
    }
    h ^ (values.len() as u64) << 32
}

fn digest_result(result: Result<Vec<u8>, String>) -> u64 {
    match result {
        Ok(values) => digest_bytes(&values),
        Err(error) => digest_text(&error) ^ 0xffff0000,
    }
}

pub fn base32_probe(seed: u64) -> u64 {
    let input: &[u8] = match seed % 4 {
        0 => b"Hello World!",
        1 => b"123456",
        2 => b"some long complex string",
        _ => b"",
    };
    let encoded = base32_encode(input);
    let mut acc = digest_bytes(&encoded);
    acc = acc.wrapping_mul(31).wrapping_add(digest_result(base32_decode(&encoded)));
    acc = acc.wrapping_mul(31).wrapping_add(digest_result(base32_decode(b"GEZDGNBVGY======")));
    acc = acc.wrapping_mul(31).wrapping_add(digest_result(base32_decode(b"!")));
    acc = acc.wrapping_mul(31).wrapping_add(digest_result(base32_decode(&[0xff, b'A'])));
    acc
}

pub fn utf8_probe(seed: u64) -> u64 {
    let input: &[u8] = match seed % 6 {
        0 => "héllo🙂".as_bytes(),
        1 => &[0xff],
        2 => &[0xf0, 0x90, 0x80],
        3 => &[0xe0, 0x80, 0x80],
        4 => &[0xed, 0xa0, 0x80],
        _ => b"plain",
    };
    let text = std::str::from_utf8(input).unwrap_or("bad");
    digest_text(text)
}

pub fn capacity_effect_probe(seed: u64) -> u64 {
    let mut calls = 0u32;
    let mut text = String::with_capacity({ calls += 1; (seed % 9) as usize });
    write!(text, "{:05b}", { calls *= 2; (seed % 4) as u8 }).unwrap();
    digest_text(&text) ^ (calls as u64) << 40
}

pub fn capacity_literal_probe() -> u64 {
    let mut text = String::with_capacity(8);
    write!(text, "{:08b}", 4u8).unwrap();
    digest_text(&text)
}

fn keep<T>(value: T) -> T { value }

pub fn utf8_payload_read(input: &[u8]) -> Result<String, String> {
    let text = std::str::from_utf8(input)
        .map_err(|error| { keep(error); "bad".to_string() })?;
    Ok(text.to_string())
}
'''


class TestUtf8TextCaptures(unittest.TestCase):
    def translate(self, root):
        src = Path(root) / "probe.rs"
        src.write_text(PROBE)
        out = Path(root) / "out"
        subprocess.run(
            [*CLI, str(src), str(out), "--verify", "--edges", "--count", "60"],
            cwd=ROOT, check=True, capture_output=True,
        )
        report = json.loads((out / "translation.json").read_text())
        return report, {f["name"]: f for f in report["functions"]}

    def test_utf8_captures_and_string_capacity_verify_against_rust(self):
        with tempfile.TemporaryDirectory() as root:
            report, items = self.translate(root)
            for name in (
                "base32_encode", "base32_decode", "base32_probe", "utf8_probe",
                "capacity_effect_probe", "capacity_literal_probe",
            ):
                self.assertIsNone(items[name].get("todo"), f"{name}: {items[name].get('todo')}")
            self.assertIsNotNone(items["utf8_payload_read"].get("todo"))
            self.assertGreaterEqual(report.get("verified_samples", 0), 60)


if __name__ == "__main__":
    unittest.main()
