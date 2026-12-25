import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

# Exact copies of private or panicking library bodies, driven by public
# wrappers. The local `Extend` trait must keep its own body.
BODIES = r'''#![allow(dead_code)]
#[derive(Clone, Copy)]
pub struct GaussianBlurParameters {
    x_axis_kernel_size: u32,
    x_axis_sigma: f32,
    y_axis_kernel_size: u32,
    y_axis_sigma: f32,
}
impl GaussianBlurParameters {
    pub fn new_from_radius(radius: f32) -> GaussianBlurParameters {
        // Previous implementation was allowing passing 0 so we'll allow here also.
        assert!(radius >= 0.0);
        if radius != 0. {
            assert!(
                radius.is_normal(),
                "Radius do not allow infinities, NaNs or subnormals"
            );
        }
        GaussianBlurParameters::new_from_kernel_size(radius * 2. + 1.)
    }
    pub fn new_from_kernel_size(kernel_size: f32) -> GaussianBlurParameters {
        assert!(
            kernel_size > 0.,
            "Kernel size do not allow infinities, zeros, NaNs or subnormals or negatives"
        );
        assert!(
            kernel_size.is_normal(),
            "Kernel size do not allow infinities, zeros, NaNs or subnormals or negatives"
        );
        let i_kernel_size = GaussianBlurParameters::round_to_nearest_odd(kernel_size);
        assert_ne!(i_kernel_size % 2, 0, "Kernel size must be odd");
        let v_sigma = GaussianBlurParameters::sigma_from_kernel_size(kernel_size);
        GaussianBlurParameters {
            x_axis_kernel_size: i_kernel_size,
            x_axis_sigma: v_sigma,
            y_axis_kernel_size: i_kernel_size,
            y_axis_sigma: v_sigma,
        }
    }
    pub fn new_anisotropic_kernel_size(
        x_axis_kernel_size: f32,
        y_axis_kernel_size: f32,
    ) -> GaussianBlurParameters {
        assert!(
            x_axis_kernel_size > 0.,
            "Kernel size do not allow infinities, zeros, NaNs or subnormals or negatives"
        );
        assert!(
            y_axis_kernel_size.is_normal(),
            "Kernel size do not allow infinities, zeros, NaNs or subnormals or negatives"
        );
        assert!(
            y_axis_kernel_size > 0.,
            "Kernel size do not allow infinities, zeros, NaNs or subnormals or negatives"
        );
        assert!(
            y_axis_kernel_size.is_normal(),
            "Kernel size do not allow infinities, zeros, NaNs or subnormals or negatives"
        );
        let x_kernel_size = GaussianBlurParameters::round_to_nearest_odd(x_axis_kernel_size);
        assert_ne!(x_kernel_size % 2, 0, "Kernel size must be odd");
        let y_kernel_size = GaussianBlurParameters::round_to_nearest_odd(y_axis_kernel_size);
        assert_ne!(y_kernel_size % 2, 0, "Kernel size must be odd");
        let x_sigma = GaussianBlurParameters::sigma_from_kernel_size(x_axis_kernel_size);
        let y_sigma = GaussianBlurParameters::sigma_from_kernel_size(y_axis_kernel_size);
        GaussianBlurParameters {
            x_axis_kernel_size: x_kernel_size,
            x_axis_sigma: x_sigma,
            y_axis_kernel_size: y_kernel_size,
            y_axis_sigma: y_sigma,
        }
    }
    fn round_to_nearest_odd(x: f32) -> u32 {
        let n = x.round() as u32;
        if !n.is_multiple_of(2) {
            n
        } else {
            let lower = n - 1;
            let upper = n + 1;

            let dist_lower = (x - lower as f32).abs();
            let dist_upper = (x - upper as f32).abs();

            if dist_lower <= dist_upper {
                lower
            } else {
                upper
            }
        }
    }
    fn sigma_from_kernel_size(kernel_size: f32) -> f32 {
        let safe_kernel_size = if kernel_size <= 1. { 0.8 } else { kernel_size };
        // This formula finds a "optimal perceptual sigma" for a given kernel
        // size. It is also used by other libraries, such as OpenCV:
        // https://docs.opencv.org/4.x/d4/d86/group__imgproc__filter.html#gac05a120c1ae92a6060dd0db190a61afa
        0.3 * ((safe_kernel_size - 1.) * 0.5 - 1.) + 0.8
    }
}
fn parse_index(s: &str) -> Option<usize> {
    if s.starts_with('+') || (s.starts_with('0') && s.len() != 1) {
        return None;
    }
    s.parse().ok()
}
fn advance(indices: &mut [usize], cycles: &mut [usize]) -> bool {
    let n = indices.len();
    let k = cycles.len();
    // NOTE: if `cycles` are only zeros, then we reached the last permutation.
    for i in (0..k).rev() {
        if cycles[i] == 0 {
            cycles[i] = n - i - 1;
            indices[i..].rotate_left(1);
        } else {
            let swap_index = n - cycles[i];
            indices.swap(i, swap_index);
            cycles[i] -= 1;
            return false;
        }
    }
    true
}
fn octal_to_binary(octal_str: &str) -> Result<String, &'static str> {
    let octal_str = octal_str.trim();

    if octal_str.is_empty() {
        return Err("Empty");
    }

    if !octal_str.chars().all(|c| ('0'..'7').contains(&c)) {
        return Err("Non-octal Value");
    }

    // Convert octal to binary
    let binary = octal_str
        .chars()
        .map(|c| match c {
            '0' => "000",
            '1' => "001",
            '2' => "010",
            '3' => "011",
            '4' => "100",
            '5' => "101",
            '6' => "110",
            '7' => "111",
            _ => unreachable!(),
        })
        .collect::<String>();

    Ok(binary)
}
fn encode_ascii(string: &str) -> String {
    string
        .chars()
        .map(|c| match c {
            'a' | 'A' => "11",
            'b' | 'B' => "12",
            'c' | 'C' => "13",
            'd' | 'D' => "14",
            'e' | 'E' => "15",
            'f' | 'F' => "21",
            'g' | 'G' => "22",
            'h' | 'H' => "23",
            'i' | 'I' | 'j' | 'J' => "24",
            'k' | 'K' => "25",
            'l' | 'L' => "31",
            'm' | 'M' => "32",
            'n' | 'N' => "33",
            'o' | 'O' => "34",
            'p' | 'P' => "35",
            'q' | 'Q' => "41",
            'r' | 'R' => "42",
            's' | 'S' => "43",
            't' | 'T' => "44",
            'u' | 'U' => "45",
            'v' | 'V' => "51",
            'w' | 'W' => "52",
            'x' | 'X' => "53",
            'y' | 'Y' => "54",
            'z' | 'Z' => "55",
            _ => "",
        })
        .collect()
}
fn text(s: &str) -> u64 { let mut h = 7u64; for x in s.as_bytes() { h = h.wrapping_mul(31).wrapping_add(*x as u64); } h }
fn blur(g: GaussianBlurParameters) -> u64 { (g.x_axis_kernel_size as u64).wrapping_mul(1000003) ^ (g.x_axis_sigma.to_bits() as u64) ^ ((g.y_axis_kernel_size as u64) << 40) ^ ((g.y_axis_sigma.to_bits() as u64) << 20) }
pub fn p_radius(s: u16) -> u64 { blur(GaussianBlurParameters::new_from_radius(s as f32 / 7.0)) }
pub fn p_kernel(s: u16) -> u64 { blur(GaussianBlurParameters::new_from_kernel_size(s as f32 / 7.0 + 0.5)) }
pub fn p_aniso(s: u16) -> u64 { blur(GaussianBlurParameters::new_anisotropic_kernel_size(s as f32 / 7.0 + 0.5, (s % 91) as f32 + 1.25)) }
pub fn p_index(s: u16) -> u64 { let t = ["", "0", "+1", "01", "12", "-3", "x", "18446744073709551615", "18446744073709551616", "007"][(s % 10) as usize]; match parse_index(t) { Some(v) => v as u64, None => 77 } }
pub fn p_advance(s: u16) -> u64 { let mut a = [0usize, 1, 2, 3]; let mut c = [3usize, 2, 1]; let mut h = 0u64; for _ in 0..s % 30 { let e = advance(&mut a, &mut c); h = h.wrapping_mul(31).wrapping_add(a[0] as u64 * 64 + a[1] as u64 * 16 + a[2] as u64 * 4 + a[3] as u64 + if e { 1000 } else { 0 }); } h }
pub fn p_octal(s: u16) -> u64 { let t = ["", "  ", "0", "17", " 25 ", "8", "123456", "6x", "777"][(s % 9) as usize]; match octal_to_binary(t) { Ok(v) => text(&v), Err(e) => text(e) + 1 } }
pub fn p_polybius(s: u16) -> u64 { let t = ["", "Hello, World", "JIji zZ", "caffè 12", "the quick brown fox jumps over a lazy dog"][(s % 5) as usize]; text(&encode_ascii(t)) }
trait Extend { fn extend(&mut self, x: [u8; 2]); }
impl Extend for Vec<u8> { fn extend(&mut self, x: [u8; 2]) { self.push(x[1]); } }
pub fn p_local_extend(s: u16) -> u64 { let mut v = vec![1u8]; Extend::extend(&mut v, [2, 3]); v.len() as u64 * 100 + v[v.len() - 1] as u64 + s as u64 }
'''

# Derived comparisons are structural. Handwritten ones have their own meaning,
# at any depth, and must never be replaced by a field or discriminant test.
COMPARISONS = r'''use std::cmp::Ordering;
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum R { A, B, C }
impl PartialOrd for R { fn partial_cmp(&self, o: &R) -> Option<Ordering> { (*o as u8).partial_cmp(&(*self as u8)) } }
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd)]
#[repr(i8)]
pub enum G { A = 5, B = -3, C = 0 }
#[derive(Clone, Copy, PartialEq, PartialOrd)]
pub enum H { A = 5, B = -3, C = 200 }
#[derive(Clone, Copy)]
pub struct M { a: u8, b: u8 }
impl PartialEq for M { fn eq(&self, o: &M) -> bool { self.a == o.a } }
#[derive(Clone, Copy, PartialEq)]
pub struct Nest { m: M, k: u8 }
#[derive(Clone, Copy, PartialEq)]
pub struct F { x: f32, y: [f64; 2], g: G }
#[derive(Clone, PartialEq)]
pub struct V { v: Vec<u8>, s: String, o: Option<u8> }
#[derive(Clone, Copy, PartialEq)]
pub struct Z;
#[derive(Clone, Copy, PartialEq)]
pub struct T2<T>(T, u8);
fn r(s: u8) -> R { match s % 3 { 0 => R::A, 1 => R::B, _ => R::C } }
fn g(s: u8) -> G { match s % 3 { 0 => G::A, 1 => G::B, _ => G::C } }
fn h(s: u8) -> H { match s % 3 { 0 => H::A, 1 => H::B, _ => H::C } }
fn b(x: bool, k: u64) -> u64 { if x { k } else { 0 } }
fn nx(c: &mut u8) -> F { *c += 1; F { x: *c as f32, y: [1.0, 2.0], g: G::A } }
fn sl(a: &[u8], b: &[u8]) -> bool { a == b }
fn slf(a: &[f32], b: &[f32; 2]) -> bool { *a == *b }
pub fn p_rev(s: u8) -> u64 { let (x, y) = (r(s), r(s / 3)); b(x < y, 1) + b(x <= y, 2) + b(x > y, 4) + b(x == y, 8) }
pub fn p_disc(s: u8) -> u64 { let (x, y) = (g(s), g(s / 3)); b(x < y, 1) + b(x <= y, 2) + b(x > y, 4) + b(x >= y, 8) }
pub fn p_disch(s: u8) -> u64 { let (x, y) = (h(s), h(s / 3)); b(x < y, 1) + b(x <= y, 2) + b(x > y, 4) + b(x != y, 8) }
pub fn p_hand(s: u8) -> u64 { let x = M { a: s % 2, b: s }; let y = M { a: 1, b: 7 }; b(x == y, 1) + b(x != y, 2) }
pub fn p_nest(s: u8) -> u64 { let x = Nest { m: M { a: s % 2, b: s }, k: 1 }; let y = Nest { m: M { a: 1, b: 7 }, k: 1 }; b(x == y, 1) + b(x != y, 2) }
pub fn p_flt(s: u8) -> u64 { let n = if s % 2 == 0 { f32::NAN } else { 1.0 }; let x = F { x: n, y: [0.0, s as f64], g: g(s) }; let y = F { x: n, y: [-0.0, 3.0], g: G::A }; b(x == x, 1) + b(x == y, 2) + b(x != x, 4) }
pub fn p_eff(s: u8) -> u64 { let mut c = s % 5; let q = nx(&mut c) == nx(&mut c); b(q, 100) + c as u64 }
pub fn p_vec(s: u8) -> u64 { let x = V { v: vec![s, 1], s: "a".to_string(), o: Some(s) }; let mut y = x.clone(); if s % 3 == 0 { y.v.push(1); } if s % 3 == 1 { y.o = None; } b(x == y, 1) + b(x != y, 2) + x.v.len() as u64 * 10 }
pub fn p_zero(s: u8) -> u64 { b(Z == Z, 1) + s as u64 }
pub fn p_gen(s: u8) -> u64 { let x = T2(s % 2, 1); b(x == T2(1, 1), 1) }
pub fn p_genm(s: u8) -> u64 { let x = T2(M { a: s % 2, b: s }, 1); b(x == T2(M { a: 1, b: 9 }, 1), 1) }
pub fn p_sl(s: u8) -> u64 { let v = [s, 2, 3]; b(sl(&v[..2], &[s, 2]), 1) + b(sl(&v, &[s, 2]), 2) + b(v == [1, 2, 3], 4) + b(v[1..] == [2, 3], 8) }
pub fn p_slf(s: u8) -> u64 { let n = if s % 2 == 0 { f32::NAN } else { 0.0 }; b(slf(&[n, 1.0], &[n, 1.0]), 1) + b(slf(&[0.0, 1.0], &[-0.0, 1.0]), 2) }
'''


class StdBatch3BodiesTest(unittest.TestCase):
    def test_library_bodies_match_rust(self):
        with tempfile.TemporaryDirectory() as root:
            path, out = Path(root, "probe.rs"), Path(root, "out")
            path.write_text(BODIES)
            subprocess.run(
                [sys.executable, "skills/blood-anything/scripts/ba.py", "translate",
                 "--rustc", str(path), str(out), "--verify", "--edges", "--count", "60"],
                cwd=ROOT, check=True, capture_output=True)
            report = json.loads((out / "translation.json").read_text())
            self.assertEqual([f["name"] for f in report["functions"] if f["todo"]], [])
            self.assertEqual(len(report["verified_symbols"]), BODIES.count("pub fn p_"))

    def test_comparisons_are_derived_or_blocked(self):
        with tempfile.TemporaryDirectory() as root:
            path, out = Path(root, "probe.rs"), Path(root, "out")
            path.write_text(COMPARISONS)
            subprocess.run(
                [sys.executable, "skills/blood-anything/scripts/ba.py", "translate",
                 "--rustc", str(path), str(out), "--verify", "--edges", "--count", "60"],
                cwd=ROOT, capture_output=True)
            report = json.loads((out / "translation.json").read_text())
            blocked = {f["name"] for f in report["functions"] if f["todo"]}
            for name in ("p_rev", "p_hand", "p_nest", "p_genm"):
                self.assertIn(name, blocked)
            for name in ("p_disc", "p_disch", "p_zero", "p_gen", "p_sl", "p_slf"):
                self.assertNotIn(name, blocked)
                self.assertIn(name, report["verified_symbols"])


if __name__ == "__main__":
    unittest.main()
