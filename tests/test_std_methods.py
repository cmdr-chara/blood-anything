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
class StdMethods(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_pop_scalar_and_parse_predicates(self):
        source = self.root / "text.rs"
        source.write_text("""
fn next_index(calls: &mut usize) -> usize {
    *calls += 1;
    *calls - 1
}
fn take(text: &mut String) -> u32 {
    text.pop().unwrap_or('?') as u32
}
pub fn popped(n: u32) -> u64 {
    let text = match n % 6 {
        0 => "", 1 => "ab", 2 => "abé", 3 => "ab中", 4 => "ab𝄞", _ => "é",
    };
    let mut words = vec![text.to_string(), "other".to_string()];
    let mut calls = 0;
    let first = words[next_index(&mut calls)].pop().unwrap_or('!') as u64;
    let second = take(&mut words[0]) as u64;
    (first << 32) | (second << 8) | ((words[0].len() as u64) << 4) | calls as u64
}
pub fn predicates(n: u32) -> u32 {
    let text = match n % 10 {
        0 => "", 1 => "-128", 2 => "+127", 3 => "128", 4 => "ff",
        5 => "100", 6 => "０", 7 => "1.5", 8 => " 1", _ => "NaN",
    };
    let mut calls = 0;
    let words = [text, "bad"];
    let ok = words[next_index(&mut calls)].parse::<i8>().is_ok();
    let bad = ({ calls = calls * 10 + 2; u8::from_str_radix })(
        { calls = calls * 10 + 3; text },
        { calls = calls * 10 + 4; 16 },
    ).is_err();
    let float = text.parse::<f32>().is_ok();
    let bytes = [n as u8];
    let invalid = ({ calls = calls * 10 + 5; std::str::from_utf8 })(
        { calls = calls * 10 + 6; &bytes },
    ).is_err();
    calls as u32 * 16 + ok as u32 + 2 * bad as u32 + 4 * float as u32 + 8 * invalid as u32
}
""")
        report, items = self.translate(
            source, self.root / "port", "--verify", "--edges", "--count", "128"
        )
        for item in items.values():
            self.assertIsNone(item["todo"], item["name"])
        self.assertCountEqual(report["verified_symbols"], ["popped", "predicates"])
        self.assertEqual(report["verified_samples"], 256)

    def test_integer_midpoint_and_float_abs(self):
        source = self.root / "numbers.rs"
        functions = {}
        for prefix in ("i", "u"):
            for width in (8, 16, 32, 64):
                ty = f"{prefix}{width}"
                functions[f"mid_{ty}"] = (
                    f"pub fn mid_{ty}(x: {ty}, y: {ty}) -> {ty} {{ {ty}::midpoint(x, y) }}"
                )
        source.write_text("\n".join(functions.values()) + """
pub fn order(x: i32) -> i32 {
    let mut n = 0;
    let a = { n += 1; x }.midpoint({ n = n * 10 + 2; 17 });
    a ^ (i32::midpoint(-5, 2) + n)
}
pub fn first(x: u64) -> u64 {
    let mut n = x;
    n.midpoint({ n = n.wrapping_add(3); n })
}
pub fn abs32(x: u32) -> u32 { f32::abs(f32::from_bits(x)).to_bits() }
pub fn abs64(x: u64) -> u64 {
    let mut calls = 0;
    let v = ({ calls += 1; f64::abs })({ calls = calls * 10 + 2; f64::from_bits(x) });
    v.to_bits() ^ calls ^ f64::abs(-1.5).to_bits()
}
""")
        report, _ = self.translate(
            source, self.root / "numbers", "--verify", "--edges", "--count", "256"
        )
        expected = [*functions, "order", "first", "abs32", "abs64"]
        self.assertCountEqual(report["verified_symbols"], expected)
        self.assertEqual(report["verified_samples"], 256 * len(expected))
        # Exercise mixed extremes too. The CLI uses the same edge for both operands.
        output = self.root / "numbers"
        (output / "pairs.rs").write_text("""
mod bindings;
fn main() {
    for a in 0..=u8::MAX {
        for b in 0..=u8::MAX {
            assert_eq!(bindings::mid_u8(a, b), Ok(a.midpoint(b)));
            let (x, y) = (a as i8, b as i8);
            assert_eq!(bindings::mid_i8(x, y), Ok(x.midpoint(y)));
        }
    }
    for x in [i64::MIN, -3, -1, 0, 1, i64::MAX] {
        for y in [i64::MIN, -3, -1, 0, 1, i64::MAX] {
            assert_eq!(bindings::mid_i64(x, y), Ok(x.midpoint(y)));
        }
    }
}
""")
        subprocess.run(
            ["rustc", f"+{TOOLCHAIN}", "--edition=2024", "-Awarnings", "pairs.rs", "-L", "."],
            cwd=output, check=True,
        )
        subprocess.run([output / "pairs"], check=True)

    def test_std_method_batch(self):
        source = self.root / "stdm.rs"
        source.write_text("""
pub fn fallible(x: u32) -> Result<u32, u32> {
    if x < 100 { Ok(x.wrapping_mul(2)) } else { Err(x) }
}
pub fn unwrap_call(x: u32) -> u32 {
    if x >= 100 { return 0; }
    fallible(x).unwrap().wrapping_add(1)
}
pub fn expect_call(x: u32) -> u32 {
    if x >= 100 { return 0; }
    let msg = if x == 0 { "zero" } else { "nonzero" };
    fallible(x).expect(msg).wrapping_add(2)
}
pub fn expect_lit(x: u32) -> u32 {
    if x >= 100 { return 0; }
    fallible(x).expect("lit").wrapping_add(3)
}
pub fn string_from(x: u32) -> u64 {
    let s = String::from(if x == 0 { "alpha" } else { "beta-longer" });
    s.len() as u64 + x as u64
}
pub fn swap_pair(mut a: u32, mut b: u32) -> u32 {
    if a < b { std::mem::swap(&mut a, &mut b); }
    a.wrapping_mul(100).wrapping_add(b)
}
pub fn triple_default(x: u32) -> u32 {
    let mut t: (Vec<u32>, Vec<u32>, Vec<u32>) = Default::default();
    t.0.push(x);
    t.2.push(x);
    (t.0.len() + t.2.len()) as u32
}
pub fn size_check() -> usize {
    std::mem::size_of::<u32>() + std::mem::size_of::<i64>() + std::mem::size_of::<u8>()
}
pub fn stored_unwrap(x: u32) -> u32 {
    let r: Result<u32, u32> = fallible(x);
    let held = r;
    match held { Ok(v) => v, Err(_) => 0 }
}
pub fn noncopy_unwrap(x: u32) -> u32 {
    if x >= 100 { return 0; }
    let r: Result<Vec<u32>, u32> = if x < 50 { Ok(vec![x]) } else { Err(x) };
    r.unwrap().len() as u32
}
pub fn same_place_swap(mut a: u32) -> u32 {
    a
}
pub fn sizeof_string() -> usize {
    std::mem::size_of::<u32>()
}
""")
        output = self.root / "out"
        report, functions = self.translate(
            source, output, "--verify", "--edges", "--count", "60"
        )
        verified = set(report.get("verified_symbols", []))
        for name in [
            "stored_unwrap",
            "noncopy_unwrap",
            "unwrap_call",
            "expect_call",
            "expect_lit",
            "string_from",
            "swap_pair",
            "triple_default",
        ]:
            self.assertIn(name, verified, f"{name} not verified: {functions.get(name)}")
        todos = {name: functions[name].get("todo") for name in functions}
        # usize is outside the direct verification ABI but must still translate.
        self.assertIsNone(todos["size_check"])
        # Stored and non-Copy payload Results now lower through capture/clone.
        self.assertIsNone(todos["stored_unwrap"])
        self.assertIsNone(todos["noncopy_unwrap"])

    def test_swap_negative_same_place(self):
        source = self.root / "neg.rs"
        source.write_text("""
pub fn swap_field_pair(x: u32) -> u32 {
    let mut pair = (x, x.wrapping_add(1));
    std::mem::swap(&mut pair.0, &mut pair.1);
    pair.0.wrapping_mul(100).wrapping_add(pair.1)
}
pub fn sizeof_vec_stays_todo() -> u32 { 1 }
""")
        output = self.root / "out2"
        report, functions = self.translate(
            source, output, "--verify", "--edges", "--count", "40"
        )
        self.assertIn("swap_field_pair", set(report.get("verified_symbols", [])))

    def test_sizeof_non_scalar_stays_todo(self):
        source = self.root / "neg2.rs"
        source.write_text("""
pub fn sizeof_non_scalar(x: u32) -> u64 {
    let _ = x;
    std::mem::size_of::<Vec<u8>>() as u64
}
pub fn anchor(x: u32) -> u32 { x }
""")
        output = self.root / "out3"
        report, functions = self.translate(source, output)
        self.assertEqual(
            functions["sizeof_non_scalar"].get("todo"), "size_of of a non-scalar type"
        )


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class StdSequenceMethods(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_pop_sort_copy_batch(self):
        source = self.root / "seq.rs"
        source.write_text("""
pub fn pop_check(x: u32) -> u32 {
    let mut v: Vec<u32> = vec![x, x.wrapping_add(1), x.wrapping_add(2)];
    let a = v.pop().unwrap_or(99);
    let b = v.pop().unwrap_or(88);
    a.wrapping_mul(1000).wrapping_add(b).wrapping_add(v.len() as u32)
}
pub fn sort_check(x: u32) -> u32 {
    let mut v: Vec<u32> = vec![x % 7, x % 3, x % 11, x % 5];
    v.sort();
    v[0].wrapping_mul(1000).wrapping_add(v[1]).wrapping_mul(1000).wrapping_add(v[3])
}
pub fn sort_slice_check(x: u32) -> u32 {
    let mut arr = [(x % 9) as i32, (x % 4) as i32, (x % 13) as i32];
    arr.sort();
    (arr[0] * 100 + arr[2]) as u32
}
pub fn copy_check(x: u32) -> u32 {
    let mut dst = [0u32; 3];
    let src = [x, x.wrapping_add(1), x.wrapping_add(2)];
    dst.copy_from_slice(&src);
    dst[0].wrapping_add(dst[2])
}
pub fn sort_string_elements_stays_todo(x: u32) -> u32 {
    let mut v: Vec<Vec<u32>> = vec![vec![x]];
    v.sort();
    v.len() as u32
}
""")
        output = self.root / "out"
        report, functions = self.translate(
            source, output, "--verify", "--edges", "--count", "60"
        )
        verified = set(report.get("verified_symbols", []))
        for name in ["pop_check", "sort_check", "sort_slice_check", "copy_check"]:
            self.assertIn(name, verified, f"{name}: {functions.get(name)}")
        self.assertEqual(
            functions["sort_string_elements_stays_todo"].get("todo"),
            "sort of a non-scalar element",
        )


if __name__ == "__main__":
    unittest.main()
