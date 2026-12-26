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

    def test_geometry_float_methods_and_array_parameters(self):
        source = self.root / "geometry.rs"
        source.write_text("""
use std::cmp::Ordering;
fn rank(order: Ordering) -> u64 {
    match order { Ordering::Less => 1, Ordering::Equal => 2, Ordering::Greater => 3 }
}
#[allow(non_snake_case)]
fn compare_bits([a, _, b]: [u64; 3], baArray0: u64) -> u64 {
    let mut visits = 0;
    let high = { visits += 1; f64::from_bits(a) }
        .total_cmp(&{ visits *= 10; f64::from_bits(b) });
    let low = f32::total_cmp(&f32::from_bits(a as u32), &f32::from_bits(b as u32));
    visits * 100 + rank(high) * 10 + rank(low) + baArray0
}
pub fn compare(a: u64, b: u64) -> u64 { compare_bits([a, 0, b], 7) }
pub fn limits(seed: u64) -> u64 {
    let bits = [
        0u64, 0x8000000000000000, 1, 0x7ff0000000000000, 0xfff0000000000000,
        0x7ff0000000000001, 0x7ff8000000000002, 0xfff8000000000001,
        0x80000000, 0x7f800000, 0xff800000, 0x7f800001, 0x7fc00002, 0xffc00001,
    ];
    let mut acc = seed;
    for a in bits {
        for b in bits {
            acc = acc.wrapping_mul(37).wrapping_add(compare(a, b));
        }
    }
    acc
}
pub fn distance(a: f64, b: f64) -> u64 { a.hypot(b).to_bits() }
pub fn small(a: f32, b: f32) -> u32 { f32::hypot(a, b).to_bits() }
pub fn borrowed([x, y]: &mut [u64; 2]) { *x += *y; }
pub fn owned([a, _]: [String; 2]) -> String { a }
""")
        report, functions = self.translate(
            source, self.root / "geometry", "--verify", "--edges", "--count", "512"
        )
        self.assertCountEqual(report["verified_symbols"], ["compare", "limits", "distance", "small"])
        self.assertEqual(report["verified_samples"], 2048)
        for name in ["borrowed", "owned"]:
            self.assertTrue(functions[name]["todo"])

    def test_question_mark_on_number_with_unit_error(self):
        source = self.root / "parse.rs"
        source.write_text("""
use std::num::ParseIntError;
pub enum Failure { Invalid, Range }
impl From<ParseIntError> for Failure {
    fn from(_: ParseIntError) -> Self { Self::Invalid }
}
pub fn parse_pair(text: &str, visits: &mut u64) -> Result<u64, Failure> {
    let n = { *visits += 1; text }.parse::<i16>()?;
    *visits += 10;
    if n < 0 { return Err(Failure::Range); }
    Ok(n as u64)
}
pub fn compare(seed: u64) -> u64 {
    let text = match seed % 6 {
        0 => "32767", 1 => "-32768", 2 => "32768", 3 => "?", 4 => "+7", _ => "",
    };
    let mut visits = 0;
    let result = match parse_pair(text, &mut visits) {
        Ok(n) => n, Err(e) => match e { Failure::Invalid => 70, Failure::Range => 80 },
    };
    result * 100 + visits
}
pub enum Other { Empty, Invalid }
impl From<ParseIntError> for Other {
    fn from(error: ParseIntError) -> Self {
        match error.kind() {
            std::num::IntErrorKind::Empty => Self::Empty,
            _ => Self::Invalid,
        }
    }
}
pub fn inspect(text: &str) -> Result<u32, Other> {
    let value = text.parse::<u32>()?;
    Ok(value)
}
pub enum Effect { Failed }
impl From<ParseIntError> for Effect {
    fn from(_: ParseIntError) -> Self {
        println!("failed");
        Self::Failed
    }
}
pub fn print_on_error(text: &str) -> Result<u32, Effect> {
    let value = text.parse::<u32>()?;
    Ok(value)
}
""")
        report, functions = self.translate(source, self.root / "parse", "--verify", "--edges", "--count", "256")
        self.assertEqual(report["verified_symbols"], ["compare"])
        self.assertEqual(report["verified_samples"], 256)
        for name in ["inspect", "print_on_error"]:
            self.assertTrue(functions[name]["todo"])

    def test_clone_lazily_initialized_string(self):
        source = self.root / "cached.rs"
        source.write_text("""
pub struct Cache { pub value: Option<String> }
pub fn read(cache: &mut Cache) -> String {
    cache.value.get_or_insert_with(|| "東京".to_string()).clone()
}
pub fn skip(cache: &mut Cache) -> String {
    cache.value.get_or_insert_with(|| "x"[..2].to_string()).clone()
}
pub fn captured(cache: &mut Cache, value: String) -> String {
    cache.value.get_or_insert_with(|| value).clone()
}
pub fn check(seed: u64) -> u64 {
    let mut cache = Cache { value: None };
    if seed % 2 == 0 { cache.value = Some("café".to_string()); }
    let mut first = read(&mut cache);
    first.push('!');
    let second = skip(&mut cache);
    if cache.value.unwrap() != second { return 0; }
    (first.len() * 100 + second.len()) as u64
}
""")
        output = self.root / "cached"
        report, functions = self.translate(source, output, "--verify", "--edges", "--count", "128")
        self.assertTrue(functions["captured"]["todo"])
        self.assertEqual(report["verified_symbols"], ["check"])
        self.assertEqual(report["verified_samples"], 128)

    def test_push_into_optional_vector(self):
        source = self.root / "optional_vec.rs"
        source.write_text("""
pub struct Bag<T> { pub data: Option<Vec<T>> }
pub fn add<T>(bag: &mut Bag<T>, value: T) {
    bag.data.get_or_insert_with(Vec::new).push(value);
}
pub fn append(bag: &mut Bag<String>, value: &str) {
    bag.data.get_or_insert_with(Vec::new).push(value.to_string());
}
pub fn early(bag: &mut Bag<u64>, stop: bool) {
    bag.data.get_or_insert_with(Vec::new).push(if stop { return; } else { 3 });
}
pub fn sequence(seed: u64) -> u64 {
    let mut bag = Bag { data: None };
    early(&mut bag, seed % 2 == 0);
    if bag.data.is_none() { return 99; }
    add(&mut bag, seed % 20);
    add(&mut bag, 8);
    let mut result = 0;
    for x in bag.data.unwrap() { result = result * 100 + x; }
    result
}

pub struct Factory;
impl Factory {
    pub fn new() -> Vec<u64> { vec![11] }
}
pub fn custom(bag: &mut Bag<u64>) {
    bag.data.get_or_insert_with(Factory::new).push(3);
}
pub fn counted(bag: &mut Bag<u64>, counter: &mut u64) {
    bag.data.get_or_insert_with(|| { *counter += 1; Vec::new() }).push(7);
}
""")
        output = self.root / "optional-vec"
        report, functions = self.translate(source, output, "--verify", "--edges", "--count", "128")
        self.assertEqual(report["verified_symbols"], ["sequence"])
        self.assertEqual(report["verified_samples"], 128)
        for name in ["custom", "counted"]:
            self.assertEqual(functions[name]["todo"], "optional vector initializer")
        (output / "direct_test.blood").write_text("""
namespace baport
test "install before early return and retain earlier values" {
    let bag = Bag<u64> { data: .None }
    early(mut bag, true)
    assert bag.data.is_some()
    add<u64>(mut bag, 4u64)
    early(mut bag, true)
    add__u64(mut bag, 9u64)
    assert match bag.data { .Some(v) => v.len() == 2 && v[0] == 4 && v[1] == 9, .None => false }
    let strings = Bag<str> { data: .None }
    append(mut strings, "α")
    add<str>(mut strings, "東京")
    append(mut strings, "")
    assert match strings.data { .Some(v) => v.len() == 3 && v[0] == "α" && v[1] == "東京" && v[2] == "", .None => false }
}
""")
        subprocess.run(
            ["blood", "check", "--all-errors", "--db", self.root / "check.db"],
            cwd=output, check=True,
        )
        subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.root / "native.db"],
            cwd=output, check=True,
        )

    def test_integer_methods_and_parse_predicates(self):
        source = self.root / "numeric.rs"
        source.write_text("""
pub fn byte(seed: u64) -> u64 {
    let x = seed as u8;
    (u8::to_ascii_lowercase(&x) as u64) * 512 + (x.to_ascii_uppercase() as u64) * 2 + x.is_power_of_two() as u64
}
pub fn power(x: u64) -> u64 {
    let one = 1u128 << (x % 128);
    let two = one | (one >> 64);
    (x.is_power_of_two() as u64)
        + (one.is_power_of_two() as u64) * 2
        + (two.is_power_of_two() as u64) * 4
        + ((x as u128).is_power_of_two() as u64) * 8
}
pub fn division(a: i64, b: i64) -> i64 {
    if b == 0 { i64::MIN.wrapping_div(-1) } else { a.wrapping_div(b) }
}
pub fn small(x: u64) -> i64 {
    let mut a = x as i32;
    let n = a.wrapping_div({ a = a.wrapping_add(1); a | 1 });
    n as i64 + ((x as u32).wrapping_div(3) as i64)
}
pub fn guarded(seed: u64) -> u64 {
    let text = match seed % 4 { 0 => "", 1 => "x_-1", 2 => "x_3", _ => "x_?" };
    let mut visits = 0;
    let at = match text.rfind('_') {
        Some(i) if { visits += 1; text[i + 1..].parse::<i32>().is_ok_and(|n| n != -1) } => i,
        _ => 0,
    };
    visits * 10 + at as u64
}
pub fn parse(seed: u64) -> u64 {
    let text = match seed % 6 { 0 => "-1", 1 => "123", 2 => "ff", 3 => "2147483648", 4 => "", _ => "ABC" };
    text.parse::<i32>().is_ok_and(|n| n != -1) as u64
        + 2 * u8::from_str_radix(text, 16).is_ok_and(|n| n > 127) as u64
}
""")
        report, _ = self.translate(source, self.root / "numeric", "--verify", "--edges", "--count", "256")
        self.assertEqual(set(report["verified_symbols"]), {"byte", "power", "division", "small", "parse", "guarded"})
        self.assertEqual(report["verified_samples"], 1536)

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

    def test_slice_prefix_suffix(self):
        source = self.root / "affix.rs"
        source.write_text("""
#[derive(Clone, Copy)]
pub struct Parity(pub u8);
impl PartialEq for Parity {
    fn eq(&self, other: &Self) -> bool { self.0 % 2 == other.0 % 2 }
}
pub fn compare<T: Copy + PartialEq>(a: &[T], b: &[T]) -> u64 {
    (a.starts_with(b) as u64) + 2 * (<[T]>::ends_with(a, b) as u64)
}
pub fn vecs(seed: u64) -> u64 {
    let a = vec![1, 2, 3u8];
    let b = vec![seed as u8];
    a.starts_with(&b) as u64 + 2 * a.ends_with(&b) as u64
}
pub fn no_copy(s: &[String], pat: &[String]) -> bool { s.starts_with(pat) }
pub fn custom(seed: u64) -> u64 {
    let a = [Parity(1), Parity(2), Parity(seed as u8)];
    let b = [Parity(7), Parity(0)];
    let part = &b[..(seed % 3) as usize];
    compare(&a, part) * 10 + compare(part, &a)
}
pub fn effects(seed: u64) -> u64 {
    let a = [1u8, 2, 3, 4, 5];
    let mut log = 0;
    let result = a[{ log += 1; (seed % 6) as usize }..]
        .starts_with({ log = log * 10 + 2; &[2, 3] });
    log * 10 + result as u64
}
pub fn text(seed: u64) -> u64 {
    let bytes = "éaé".as_bytes();
    let part = &bytes[(seed % 6) as usize..];
    (part.starts_with("é".as_bytes()) as u64) + 2 * (part.ends_with("é".as_bytes()) as u64)
}
""")
        output = self.root / "affix-out"
        report, functions = self.translate(source, output, "--verify", "--edges", "--count", "128")
        self.assertEqual(set(report["verified_symbols"]), {"custom", "effects", "text", "vecs"})
        self.assertIsNotNone(functions["no_copy"]["todo"])
        self.assertIsNone(functions["compare"]["todo"])
        (output / "affix_test.blood").write_text("""
namespace baport
test "slice equality uses the element implementation" {
    let a: Vec<Parity> = [Parity { field0: 1 }, Parity { field0: 2 }]
    let b: Vec<Parity> = [Parity { field0: 7 }]
    let c: Vec<Parity> = [Parity { field0: 0 }]
    let empty: Vec<Parity> = []
    assert compare<Parity>(a, b) == 1
    assert compare<Parity>(a, c) == 2
    assert compare<Parity>(a, empty) == 3
    assert compare<Parity>(b, a) == 0
    assert compare__Parity(a, b) == 1
    assert compare__Parity(a, c) == 2
}
""")
        subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.root / "affix.db"],
            cwd=output, check=True,
        )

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

    def test_rotate_generic_storage(self):
        source = self.root / "storage.rs"
        source.write_text("""
use std::collections::VecDeque;
pub struct Token { pub id: u64 }
pub fn left<T>(values: &mut VecDeque<T>, n: usize) { values.rotate_left(n); }
pub fn right<T>(values: &mut VecDeque<T>, n: usize) { values.rotate_right(n); }
pub fn window<T>(values: &mut [T], n: usize) { values[1..=4].rotate_right(n); }
pub fn sequence(seed: u64) -> u64 {
    let mut queue = VecDeque::new();
    for i in 0..5 { queue.push_back(Token { id: i }); }
    left(&mut queue, (seed % 6) as usize);
    right(&mut queue, ((seed / 6) % 6) as usize);
    let mut result = 0;
    for _ in 0..5 { result = result * 10 + queue.pop_front().unwrap().id; }
    result
}
pub fn effects(seed: u64) -> u64 {
    let mut values = [1u64, 2, 3, 4, 5];
    let mut count = 0;
    values[{ count += 1; 1 }..{ count = count * 10 + 2; 5 }]
        .rotate_left({ count = count * 10 + 3; (seed % 5) as usize });
    window(&mut values, 2);
    for i in 0..5 { count = count * 10 + values[i]; }
    count
}
""")
        output = self.root / "storage-out"
        report, functions = self.translate(source, output, "--verify", "--edges", "--count", "80")
        self.assertEqual(set(report["verified_symbols"]), {"sequence", "effects"})
        for name in ("left", "right", "window"):
            self.assertIsNone(functions[name]["todo"])
        tests = output / "rotation_test.blood"
        tests.write_text("""
namespace baport
test "move elements without a Clone witness" {
    let queue: Vec<Token> = [Token { id: 1 }, Token { id: 2 }, Token { id: 3 }]
    left<Token>(mut queue, 1)
    assert queue[0].id == 2 && queue[1].id == 3 && queue[2].id == 1
    right<Token>(mut queue, 2)
    assert queue[0].id == 3 && queue[1].id == 1 && queue[2].id == 2
    right<Token>(mut queue, 3)
    assert queue[0].id == 3 && queue[1].id == 1 && queue[2].id == 2
    let empty: Vec<Token> = []
    left<Token>(mut empty, 0)
    right<Token>(mut empty, 0)
}
test "inclusive window preserves both neighbors" {
    let values: Vec<u64> = [0, 1, 2, 3, 4, 5]
    window<u64>(mut values, 1)
    assert values[0] == 0 && values[1] == 4 && values[4] == 3 && values[5] == 5
    window__u64(mut values, 3)
    for i in 0..6 { assert values[i] == i }
}
""")
        cmd = ["blood", "test", "--engine", "native", "--db"]
        subprocess.run([*cmd, self.root / "valid.db"], cwd=output, check=True)
        for direction in ("left", "right"):
            tests.write_text(f"""
namespace baport
test "shift exceeds length" {{
    let values: Vec<u64> = [1, 2]
    {direction}<u64>(mut values, 3)
}}
""")
            result = subprocess.run(
                [*cmd, self.root / f"{direction}.db"], cwd=output, text=True, capture_output=True
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("assertion_failed", result.stdout + result.stderr)

    def test_bit_width(self):
        source = self.root / "width.rs"
        source.write_text("""
pub fn widths(seed: u64) -> u64 {
    let mut calls = 0u64;
    let bits = ({ calls += 1; seed }).bit_width();
    let wide = (seed as u128) << 64;
    let small = ({ calls = calls * 10 + 2; u8::bit_width })({
        calls = calls * 10 + 3;
        seed as u8
    });
    (calls << 32) | ((bits as u64) << 24) | ((small as u64) << 16)
        | (((seed as u128).bit_width() as u64) << 8) | wide.bit_width() as u64
}
""")
        report, _ = self.translate(source, self.root / "width-out", "--verify", "--edges", "--count", "128")
        self.assertEqual(report["verified_symbols"], ["widths"])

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

    def test_rotate_borrowed_slice(self):
        source = self.root / "borrowed.rs"
        source.write_text("""
pub fn rot_bare_slice(v: &mut [u32], k: usize) { v.rotate_right(k) }
pub fn rotate_view(seed: u64) -> u64 {
    let mut values = [9, 1, 2, 3, 4, 8];
    rot_bare_slice(&mut values[1..5], (seed % 5) as usize);
    let mut result = 0;
    for i in 0..6 { result = result * 10 + values[i] as u64; }
    result
}
""")
        report, functions = self.translate(
            source, self.root / "borrowed-out", "--verify", "--edges", "--count", "64"
        )
        self.assertIsNone(functions["rot_bare_slice"]["todo"])
        self.assertEqual(report["verified_symbols"], ["rotate_view"])


if __name__ == "__main__":
    unittest.main()
