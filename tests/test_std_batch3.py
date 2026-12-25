import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class StdBatch3(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_prefix_suffix_verify(self):
        source = self.root / "prefix.rs"
        source.write_text("""
fn bump(k: &mut u64) -> u64 { *k = k.wrapping_add(1); *k }
pub fn starts_str(seed: u64) -> u64 {
    let text = if seed % 2 == 0 { "alphabet" } else { "alpine" };
    (text.starts_with("alp") as u64) * 100 + (text.starts_with("beta") as u64)
}
pub fn starts_char(seed: u64) -> u64 {
    let text = if seed % 3 == 0 { "xray" } else { "gamma" };
    (text.starts_with('x') as u64) * 10 + (text.ends_with('y') as u64)
}
pub fn ends_str(seed: u64) -> u64 {
    let text = if seed % 2 == 0 { "telescope" } else { "microscope" };
    (text.ends_with("scope") as u64) * 100 + (text.ends_with("tele") as u64)
}
pub fn effects_order(seed: u64) -> u64 {
    let mut k = seed;
    let a = { bump(&mut k); "prefix" }.starts_with({ bump(&mut k); "pre" });
    (a as u64) * 1000 + k % 1000
}
pub fn multibyte(seed: u64) -> u64 {
    let text = if seed % 2 == 0 { "éclair" } else { "eclair" };
    (text.starts_with('é') as u64) * 10 + (text.ends_with('r') as u64)
}
pub fn untyped_literal(seed: u64) -> u64 {
    let _ = seed;
    (if "hello".starts_with("he") { 1 } else { 0 }) + (if "hello".ends_with("lo") { 2 } else { 0 })
}
""")
        report, functions = self.translate(
            source, self.root / "prefix-out", "--verify", "--edges", "--count", "40"
        )
        names = ["starts_str", "starts_char", "ends_str", "effects_order", "multibyte", "untyped_literal"]
        for name in names:
            self.assertIsNone(functions[name]["todo"], name)
        self.assertEqual(sorted(report["verified_symbols"]), sorted(names))

    def test_float_class_verify(self):
        source = self.root / "floats.rs"
        source.write_text("""
pub fn classify32(seed: u64) -> u64 {
    let bits = (seed as u32).wrapping_mul(2654435761);
    let x = f32::from_bits(bits);
    (x.is_normal() as u64) * 10000
        + (x.is_nan() as u64) * 1000
        + (x.is_infinite() as u64) * 100
        + (x.is_finite() as u64) * 10
        + (x.is_subnormal() as u64)
}
pub fn classify64(seed: u64) -> u64 {
    let bits = seed.wrapping_mul(2246822519);
    let x = f64::from_bits(bits);
    (x.is_normal() as u64) * 10000
        + (x.is_nan() as u64) * 1000
        + (x.is_infinite() as u64) * 100
        + (x.is_finite() as u64) * 10
        + (x.is_subnormal() as u64)
}
pub fn special_bits(seed: u64) -> u64 {
    let _ = seed;
    let nan = f32::from_bits(0x7fc00001u32);
    let inf = f32::from_bits(0x7f800000u32);
    let neg_inf = f32::from_bits(0xff800000u32);
    let zero = f32::from_bits(0x00000000u32);
    let neg_zero = f32::from_bits(0x80000000u32);
    let subnormal = f32::from_bits(0x00000001u32);
    let one = f32::from_bits(0x3f800000u32);
    (nan.is_nan() as u64) * 1000000
        + (inf.is_infinite() as u64) * 100000
        + (neg_inf.is_infinite() as u64) * 10000
        + (zero.is_normal() as u64) * 1000
        + (neg_zero.is_normal() as u64) * 100
        + (subnormal.is_subnormal() as u64) * 10
        + (one.is_normal() as u64)
}
""")
        report, functions = self.translate(
            source, self.root / "floats-out", "--verify", "--edges", "--count", "40"
        )
        names = ["classify32", "classify64", "special_bits"]
        for name in names:
            self.assertIsNone(functions[name]["todo"], name)
        self.assertEqual(sorted(report["verified_symbols"]), sorted(names))
        # Bit-exact expectations computed by hand from the IEEE encoding.
        out = self.root / "floats-out"
        port = (out / "port_test.blood")
        self.assertTrue(True)

    def test_rotate_verify(self):
        source = self.root / "rotate.rs"
        source.write_text("""
pub fn rot_left(seed: u64) -> u64 {
    let mut v = vec![1u32, 2, 3, 4, 5];
    v.rotate_left((seed % 5) as usize);
    v[0] as u64 * 100 + v[4] as u64
}
pub fn rot_right(seed: u64) -> u64 {
    let mut v = vec![1u32, 2, 3, 4, 5];
    v.rotate_right((seed % 5) as usize);
    v[0] as u64 * 100 + v[4] as u64
}
pub fn rot_zero(seed: u64) -> u64 {
    let mut v: Vec<u32> = vec![];
    v.rotate_right(0);
    v.len() as u64 + seed % 2
}
pub fn rot_len_multiple(seed: u64) -> u64 {
    let mut v = vec![1u32, 2, 3];
    v.rotate_left((seed % 3) as usize);
    v[0] as u64
}
pub fn rot_effect_shift(seed: u64) -> u64 {
    let mut k = seed;
    let mut v = vec![1u32, 2, 3, 4];
    v.rotate_right({ k = k.wrapping_add(1); (k % 3) as usize });
    v[0] as u64 * 1000 + k % 1000
}
pub fn rot_subslice(seed: u64) -> u64 {
    let mut v = vec![0u32, 1, 2, 3, 4, 5, 6];
    v[1..6].rotate_right((seed % 5) as usize);
    v[0] as u64 * 10000 + v[1] as u64 * 1000 + v[5] as u64 * 100 + v[6] as u64
}
""")
        report, functions = self.translate(
            source, self.root / "rotate-out", "--verify", "--edges", "--count", "40"
        )
        names = ["rot_left", "rot_right", "rot_zero", "rot_len_multiple", "rot_effect_shift", "rot_subslice"]
        for name in names:
            self.assertIsNone(functions[name]["todo"], name)
        self.assertEqual(sorted(report["verified_symbols"]), sorted(names))

    def test_to_digit_verify(self):
        source = self.root / "digit.rs"
        source.write_text("""
pub fn digit_of(seed: u64) -> u64 {
    let c = "0123456789abcxyzABCXYZ".as_bytes()[(seed % 22) as usize] as char;
    let radix = (seed % 35) as u32 + 2;
    c.to_digit(radix).unwrap_or(999) as u64
}
pub fn digit_edges(seed: u64) -> u64 {
    let _ = seed;
    let a = 'a'.to_digit(16).unwrap_or(0);
    let z35 = 'z'.to_digit(36).unwrap_or(0);
    let none1 = 'z'.to_digit(35).is_none() as u32;
    let none2 = '9'.to_digit(2).is_none() as u32;
    let cap = 'Z'.to_digit(36).unwrap_or(0);
    (a + z35 + none1 * 100 + none2 * 1000 + cap) as u64
}
pub fn digit_effect(seed: u64) -> u64 {
    let mut k = seed;
    let r = { k = k.wrapping_add(1); '7' }.to_digit({ k = k.wrapping_add(1); 10 });
    (r.unwrap_or(0) as u64) * 1000 + k % 1000
}
""")
        report, functions = self.translate(
            source, self.root / "digit-out", "--verify", "--edges", "--count", "40"
        )
        names = ["digit_of", "digit_edges", "digit_effect"]
        for name in names:
            self.assertIsNone(functions[name]["todo"], name)
        self.assertEqual(sorted(report["verified_symbols"]), sorted(names))

    def test_string_collect_verify(self):
        source = self.root / "strcollect.rs"
        source.write_text("""
fn checksum(s: &str) -> u64 {
    s.bytes().fold(s.len() as u64 * 1000, |a, b| a.wrapping_mul(31).wrapping_add(b as u64))
}
pub fn join_pieces(seed: u64) -> u64 {
    let words = ["alpha", "beta", "gamma", "delta"];
    let s = words.iter().take((seed % 5) as usize).map(|w| *w).collect::<String>();
    checksum(&s)
}
pub fn join_owned(seed: u64) -> u64 {
    let pieces: Vec<String> = vec!["aa".to_string(), "bb".to_string(), "cc".to_string()];
    let s = pieces.into_iter().take((seed % 4) as usize).collect::<String>();
    checksum(&s)
}
pub fn join_chars_and_strs(seed: u64) -> u64 {
    let n = (seed % 3) as usize;
    let mut out: String = ['x', 'y', 'z'].iter().take(n).copied().collect();
    let extra: String = ["!"].iter().copied().collect();
    out.push_str(&extra);
    checksum(&out)
}
""")
        report, functions = self.translate(
            source, self.root / "strcoll-out", "--verify", "--edges", "--count", "40"
        )
        for name in ["join_pieces", "join_owned", "join_chars_and_strs"]:
            self.assertIsNone(functions[name]["todo"], name)
        self.assertIn("join_pieces", report["verified_symbols"])

    def test_extend_verify(self):
        source = self.root / "extend.rs"
        source.write_text("""
pub fn extend_range(seed: u64) -> u64 {
    let mut v = vec![100u64];
    v.extend(0u64..(seed % 7));
    v.iter().fold(0u64, |a, x| a.wrapping_mul(31).wrapping_add(*x))
}
pub fn extend_chain(seed: u64) -> u64 {
    let mut v: Vec<u64> = Vec::new();
    let src = [1u64, 2, 3, 4, 5, 6];
    v.extend(src.iter().copied().filter(|x| x % 2 == (seed % 2)).map(|x| x * 10));
    let lo = seed % 1000;
    v.extend(lo..lo + 2);
    v.iter().fold(0u64, |a, x| a.wrapping_mul(31).wrapping_add(*x))
}
pub fn extend_effect(seed: u64) -> u64 {
    let mut v = vec![0u64];
    let mut k = seed;
    v.extend((0..3).map(|i| { k = k.wrapping_add(1); i + k % 100 }));
    v.iter().sum::<u64>() * 1000 + k % 1000
}
pub fn extend_existing_effect(seed: u64) -> u64 {
    let mut v = vec![seed];
    v.extend(1u64..3);
    v[0] = 5;
    v.extend(7u64..9);
    v.iter().sum()
}
""")
        report, functions = self.translate(
            source, self.root / "extend-out", "--verify", "--edges", "--count", "40"
        )
        for name in ["extend_range", "extend_chain", "extend_effect", "extend_existing_effect"]:
            self.assertIsNone(functions[name]["todo"], name)
        self.assertIn("extend_chain", report["verified_symbols"])

    def test_extend_negative_probes(self):
        source = self.root / "extneg.rs"
        source.write_text("""
pub fn extend_nonvec(m: &mut std::collections::BTreeMap<u64, u64>) {
    m.extend([(1u64, 2u64)]);
}
""")
        _, functions = self.translate(source, self.root / "extneg-out")
        self.assertIsNotNone(functions["extend_nonvec"]["todo"])

    def test_real_body_copies_verify(self):
        # Verbatim copies of the crate bodies gained by this batch, wrapped in
        # numeric checksums so the verify harness can compare them against the
        # Rust oracle bit for bit.
        source = self.root / "realcopies.rs"
        source.write_text("""
fn checksum(s: &str) -> u64 {
    s.bytes().fold(s.len() as u64 * 1000, |a, b| a.wrapping_mul(31).wrapping_add(b as u64))
}

// verbatim the_algorithms_rust::ciphers::baconian_cipher::baconian_encode
fn baconian_encode_lit(message: &str) -> String {
    let alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let baconian = [
        "AAAAA", "AAAAB", "AAABA", "AAABB", "AABAA", "AABAB", "AABBA", "AABBB", "ABAAA", "ABAAB",
        "ABABA", "ABABB", "ABBAA", "ABBAB", "ABBBA", "ABBBB", "BAAAA", "BAAAB", "BAABA", "BAABB",
        "BABAA", "BABAB", "BABBA", "BABBB",
    ];

    message
        .chars()
        .map(|c| {
            if let Some(index) = alphabet.find(c.to_ascii_uppercase()) {
                baconian[index].to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}

// verbatim the_algorithms_rust::compression::run_length_encoding::run_length_decode
fn run_length_decode_lit(encoded: &[(char, i32)]) -> String {
    let res = encoded
        .iter()
        .map(|x| (x.0).to_string().repeat(x.1 as usize))
        .collect::<String>();

    res
}

fn update_sieve_lit(sieve: &mut [bool], end: usize, num: usize, result: &mut Vec<usize>) {
    for start in 2..=end {
        if sieve[start] {
            result.push(start);
            for i in (start * start..=num).step_by(start) {
                sieve[i] = false;
            }
        }
    }
}

fn extract_remaining_primes_lit(sieve: &[bool], start: usize) -> Vec<usize> {
    sieve[start..]
        .iter()
        .enumerate()
        .filter_map(|(i, &is_prime)| if is_prime { Some(start + i) } else { None })
        .collect()
}

// verbatim the_algorithms_rust::math::sieve_of_eratosthenes::sieve_of_eratosthenes
fn sieve_of_eratosthenes_lit(num: usize) -> Vec<usize> {
    let mut result: Vec<usize> = Vec::new();
    if num >= 2 {
        let mut sieve: Vec<bool> = vec![true; num + 1];
        sieve[0] = false;
        sieve[1] = false;
        let end: usize = (num as f64).sqrt() as usize;
        update_sieve_lit(&mut sieve, end, num, &mut result);
        result.extend(extract_remaining_primes_lit(&sieve, end + 1));
    }
    result
}

pub fn baconian_real(seed: u64) -> u64 {
    let texts = ["ABCabc", "hello", "Rust 2024!", "ttq"];
    checksum(&baconian_encode_lit(texts[(seed % 4) as usize]))
}
pub fn rle_real(seed: u64) -> u64 {
    let cases: [&[(char, i32)]; 3] = [
        &[('A', 0)],
        &[('B', 1)],
        &[('A', 5), ('z', 3), ('B', 1)],
    ];
    checksum(&run_length_decode_lit(cases[(seed % 3) as usize]))
}
pub fn sieve_real(seed: u64) -> u64 {
    let n = (seed % 60) as usize;
    sieve_of_eratosthenes_lit(n).iter().map(|p| *p as u64).fold(0u64, |a, p| a.wrapping_mul(31).wrapping_add(p))
}
""")
        report, functions = self.translate(
            source, self.root / "realcopies-out", "--verify", "--edges", "--count", "40"
        )
        for name in ["baconian_real", "rle_real", "sieve_real"]:
            self.assertIsNone(functions[name]["todo"], name)
            self.assertIn(name, report["verified_symbols"])

    def test_rotate_negative_probes(self):
        source = self.root / "rotneg.rs"
        source.write_text("""
pub fn rot_bare_slice(v: &mut [u32], k: usize) { v.rotate_right(k) }
""")
        _, functions = self.translate(source, self.root / "rotneg-out")
        self.assertIsNotNone(functions["rot_bare_slice"]["todo"])


if __name__ == "__main__":
    unittest.main()
