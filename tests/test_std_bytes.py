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
class StdBytes(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_byte_shapes_verify(self):
        source = self.root / "bytes.rs"
        source.write_text("""
pub fn to_be(seed: u64) -> u64 {
    let x = (seed as u32).wrapping_mul(2654435761);
    let b = x.to_be_bytes();
    let y = x.to_le_bytes();
    let mut h = 0u64;
    let mut i = 0usize;
    while i < 4 {
        h = h.wrapping_mul(31).wrapping_add(b[i] as u64).wrapping_add(y[i] as u64);
        i += 1;
    }
    h
}
pub fn from_be(seed: u64) -> u64 {
    let x = (seed as u32).wrapping_mul(2246822519);
    let bytes = x.to_be_bytes();
    let back = u32::from_be_bytes(bytes);
    let le = u32::from_le_bytes(x.to_le_bytes());
    (back.wrapping_add(le)) as u64
}
pub fn signed_bytes(seed: u64) -> u64 {
    let x = (seed as i32).wrapping_mul(-204522331);
    let b = x.to_be_bytes();
    let back = i32::from_be_bytes(b);
    (back.wrapping_sub(x)) as u64
}
pub fn float_bytes(seed: u64) -> u64 {
    let x = f32::from_bits(seed as u32);
    let a = f32::from_le_bytes(x.to_be_bytes()).to_bits();
    let b = f32::from_be_bytes(f32::to_le_bytes(x)).to_bits();
    let c = f32::from_ne_bytes(x.to_ne_bytes()).to_bits();
    ((a as u64) << 32) | (b ^ c) as u64
}
pub fn double_bytes(seed: u64) -> u64 {
    let x = f64::from_bits(seed);
    let a = f64::from_be_bytes(x.to_le_bytes()).to_bits();
    let b = f64::from_le_bytes(f64::to_be_bytes(x)).to_bits();
    let c = f64::from_ne_bytes(x.to_ne_bytes()).to_bits();
    a.wrapping_add(b).wrapping_add(c)
}
pub fn extend_check(seed: u64) -> u64 {
    let n = (seed % 5) as u32;
    let mut v = vec![1u32, 2];
    let extra = [n, 7, 8, 9];
    v.extend_from_slice(&extra);
    v.extend_from_slice(&v.clone()[..2].to_vec());
    v.iter().fold(0u64, |a, &x| a.wrapping_mul(31).wrapping_add(x as u64))
}
pub fn extend_text(seed: u64) -> u64 {
    let text = match seed % 4 {
        0 => None,
        1 => Some(""),
        2 => Some("abc"),
        _ => Some("à東京"),
    };
    let mut bytes = vec![9u8];
    if let Some(value) = text {
        bytes.extend_from_slice(value.as_bytes());
    }
    bytes.iter().fold(0u64, |a, &x| a.wrapping_mul(257).wrapping_add(x as u64))
}
pub fn try_into_check(seed: u64) -> u64 {
    let chunk = [1u8, 2, 3, 4, 5, 6, 7, 8];
    let i = (seed % 2) as usize;
    let arr: [u8; 4] = chunk[4 * i..4 * i + 4].try_into().unwrap();
    let slice = &chunk[4 * i..4 * i + 4];
    let value = i32::from_be_bytes(slice.try_into().expect("four bytes"));
    arr.iter().fold(value as u64, |a, &x| a.wrapping_mul(31).wrapping_add(x as u64))
}
pub fn untyped_literal_fill(seed: u64) -> u64 {
    let mut v = vec![0u32; 6];
    let x = if seed % 2 == 0 { 9 } else { 4 };
    v[1..4].fill(x);
    v.iter().fold(0u64, |a, &x| a.wrapping_mul(31).wrapping_add(x as u64))
}
pub fn chunks_loop(seed: u64) -> u64 {
    let n = ((seed % 3) as usize) * 64 + 64;
    let mut data = vec![0u8; 200];
    let mut i = 0usize;
    while i < 200 {
        data[i] = (i % 256) as u8;
        i += 1;
    }
    let mut h = 0u64;
    for chunk in data[..n].as_chunks::<64>().0 {
        h = h.wrapping_mul(31).wrapping_add(chunk[0] as u64).wrapping_add(chunk[63] as u64);
    }
    h
}
pub fn enum_iter_mut(seed: u64) -> u64 {
    let mut m = [0u32; 16];
    for (i, word) in m.iter_mut().enumerate() {
        *word = (i as u32).wrapping_mul(seed as u32);
    }
    m.iter().fold(0u64, |a, &x| a.wrapping_mul(31).wrapping_add(x as u64))
}
""")
        output = self.root / "bytes-out"
        subprocess.run(
            [*CLI, source, output, "--verify", "--edges", "--count", "40"],
            check=True,
        )
        report = json.loads((output / "translation.json").read_text())
        self.assertEqual(
            sorted(report["verified_symbols"]),
            sorted([
                "to_be", "from_be", "signed_bytes", "extend_check", "extend_text",
                "float_bytes", "double_bytes",
                "try_into_check", "untyped_literal_fill", "chunks_loop", "enum_iter_mut",
            ]),
        )

    def test_extend_non_scalar_stays_todo(self):
        source = self.root / "neg.rs"
        source.write_text("""
pub fn extend_strings(seed: u64) -> u64 {
    let mut v: Vec<String> = vec!["a".to_string()];
    let extra = ["b".to_string()];
    v.extend_from_slice(&extra);
    v.len() as u64
}
""")
        _, functions = self.translate(source, self.root / "neg-out")
        self.assertEqual(
            functions["extend_strings"]["todo"], "extend_from_slice element"
        )

    def test_try_into_ok_exact_length_and_early_returns(self):
        source = self.root / "optional_array.rs"
        source.write_text("""
fn be32(b: &[u8], i: usize) -> Option<i64> {
    Some(i32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?) as i64)
}
fn be64(b: &[u8], i: usize) -> Option<i64> {
    Some(i64::from_be_bytes(b.get(i..i + 8)?.try_into().ok()?))
}
pub fn words(seed: u64) -> i64 {
    let bytes = seed.to_le_bytes();
    be32(&bytes, (seed % 8) as usize).unwrap_or(-99)
        ^ be64(&bytes, (seed % 2) as usize).unwrap_or(-1)
}
pub fn lengths(seed: u64) -> u64 {
    let bytes = seed.to_le_bytes();
    let mut calls = 0;
    let mut result = 0u64;
    for n in 0..=8 {
        let word: Option<[u8; 4]> = bytes[..{ calls += 1; n }].try_into().ok();
        result = result.wrapping_mul(31).wrapping_add(match word {
            Some(a) => u32::from_be_bytes(a) as u64,
            None => calls,
        });
    }
    result ^ calls
}
pub struct Source;
impl TryInto<[u8; 4]> for Source {
    type Error = ();
    fn try_into(self) -> Result<[u8; 4], ()> { Err(()) }
}
pub fn custom(source: Source) -> Option<[u8; 4]> {
    source.try_into().ok()
}
""")
        report, functions = self.translate(
            source, self.root / "optional-out", "--verify", "--edges", "--count", "128"
        )
        self.assertCountEqual(report["verified_symbols"], ["words", "lengths"])
        self.assertEqual(report["verified_samples"], 256)
        self.assertIsNotNone(functions["custom"]["todo"])

    def test_try_into_non_array_stays_todo(self):
        source = self.root / "neg2.rs"
        source.write_text("""
pub fn try_vec(seed: u64) -> u64 {
    let chunk = [1u8, 2, 3, 4];
    let v: Vec<u8> = chunk[..].try_into().unwrap();
    v.len() as u64 + seed
}
""")
        _, functions = self.translate(source, self.root / "neg2-out")
        todo = functions["try_vec"]["todo"]
        self.assertTrue(
            "try_into" in todo or "unwrap" in todo or "Result" in todo,
            todo,
        )

    def test_result_map_value_combinators_verify(self):
        # Stored and chained value combinators on Results with cloneable
        # error types translate exactly: the closure runs only on the Ok
        # path and the error rides through unchanged.
        source = self.root / "neg3.rs"
        source.write_text("""
fn fallible(x: u32) -> Result<u32, String> {
    if x > 100 { return Err("big".to_string()); }
    Ok(x)
}
pub fn map_stored(seed: u64) -> u64 {
    let r = fallible((seed % 200) as u32).map(|v| v + 1);
    match r {
        Ok(v) => v as u64,
        Err(_) => 0,
    }
}
pub fn and_then_chained(seed: u64) -> u64 {
    let r = fallible((seed % 200) as u32).and_then(|v| Ok(v + 1));
    match r {
        Ok(v) => v as u64,
        Err(_) => 0,
    }
}
""")
        report, functions = self.translate(
            source, self.root / "neg3-out", "--verify", "--edges", "--count", "40"
        )
        for name in ("map_stored", "and_then_chained"):
            self.assertIsNone(functions[name]["todo"], name)
        self.assertEqual(
            sorted(report["verified_symbols"]), ["and_then_chained", "map_stored"]
        )

    def test_try_into_length_panics_like_rust(self):
        # In Rust, try_into on a slice whose length is not N panics inside
        # the conversion, after the slice expression is evaluated. The blood
        # lowering asserts the same length equality before any element copy.
        source = self.root / "panic.rs"
        source.write_text("""
pub fn try_short(seed: u64) -> u64 {
    let chunk = [1u8, 2, 3, 4, 5];
    let end = (seed % 3) as usize + 2;
    let arr: [u8; 4] = chunk[..end].try_into().unwrap();
    arr[0] as u64
}
""")
        output = self.root / "panic-out"
        subprocess.run([*CLI, source, output], check=True)
        report = json.loads((output / "translation.json").read_text())
        functions = {item["name"]: item for item in report["functions"]}
        self.assertIsNone(functions["try_short"]["todo"])
        port = (output / "port.blood").read_text()
        self.assertIn("assert", port)
        self.assertIn(".len() == 4", port)

    def test_review_edges_verify(self):
        source = self.root / "edges.rs"
        source.write_text("""
pub struct H { pub n: i32 }
impl Clone for H { fn clone(&self) -> H { H { n: self.n.wrapping_add(1) } } }
fn fallible(x: i32) -> Result<i32, i32> { if x > 0 { Ok(x) } else { Err(x) } }
fn read(v: &Vec<H>, k: i32) -> i32 { v[0].n.wrapping_add(k) }
pub fn full_range(seed: u64) -> u64 {
    let v = seed.to_be_bytes().to_vec();
    u64::from_be_bytes(v[..].try_into().unwrap())
}
pub fn reused_source(seed: u64) -> u64 {
    let b = seed.to_le_bytes().to_vec();
    let mut a = vec![1u8];
    a.extend_from_slice(&b);
    a.extend_from_slice(&b[..]);
    (a.len() * 100 + b.len()) as u64 + a[9] as u64
}
pub fn passing_never_clones(seed: u64) -> u64 {
    let v = vec![H { n: seed as i32 }];
    read(&v, read(&v, 1)) as u64
}
pub fn full_view(seed: u64) -> u64 {
    let v = vec![seed, 2];
    let c = &v[..];
    c[0].wrapping_add(c.len() as u64)
}
pub struct Plain { pub v: Vec<u64>, pub k: u32 }
impl Clone for Plain { fn clone(&self) -> Plain { Plain { v: self.v.clone(), k: self.k } } }
pub fn structural_clone(seed: u64) -> u64 {
    let v = vec![Plain { v: vec![seed, 2], k: 3 }];
    let mut c = v.clone();
    c[0].k = 5;
    c[0].v[0].wrapping_add((v[0].k * 10 + c[0].k) as u64)
}
pub fn callback_order(seed: u64) -> u64 {
    let mut k = seed as i32;
    let r = fallible({ k = k.wrapping_add(1); k }).unwrap_or_else(|e| e.wrapping_add(k));
    r as u64
}
""")
        report, _ = self.translate(
            source, self.root / "edges-out", "--verify", "--edges", "--count", "40"
        )
        self.assertEqual(
            sorted(report["verified_symbols"]),
            ["callback_order", "full_range", "full_view", "passing_never_clones", "reused_source", "structural_clone"],
        )

    def test_vec_clone_dispatch_and_result_combinators(self):
        source = self.root / "todo.rs"
        source.write_text("""
#[derive(Clone)]
pub struct Part { pub x: u32 }
pub struct H { pub n: i32 }
impl Clone for H { fn clone(&self) -> H { H { n: self.n + 1 } } }
#[derive(Clone)]
pub struct Wrap { pub h: H }
fn fallible(x: i32) -> Result<i32, i32> { if x > 0 { Ok(x) } else { Err(x) } }
pub fn clone_local(p: &Part) -> u64 { let q = p.clone(); q.x as u64 }
pub fn handwritten_in_vec(n: i32) -> i32 { let v = vec![H { n }]; v.clone()[0].n }
pub fn handwritten_nested(n: i32) -> i32 { let v = vec![vec![Wrap { h: H { n } }]]; v.clone()[0][0].h.n }
impl H { fn clone(&self) -> H { H { n: self.n + 2 } } }
pub struct Inherent { pub h: H }
impl Clone for Inherent { fn clone(&self) -> Inherent { Inherent { h: self.h.clone() } } }
pub fn inherent_clone(n: i32) -> i32 { let v = vec![Inherent { h: H { n } }]; v.clone()[0].h.n }
pub struct Crossed { pub a: i32, pub b: i32 }
impl Clone for Crossed { fn clone(&self) -> Crossed { Crossed { a: self.b, b: self.a } } }
pub fn crossed_clone(n: i32) -> i32 { let v = vec![Crossed { a: n, b: 1 }]; v.clone()[0].a }
pub fn mapped(n: i32) -> Result<i32, i32> { fallible(n).map(|x| x / 2) }
pub fn mapped_error(n: i32) -> Result<i32, i32> { let x = fallible(n).map_err(|x| x / 2)?; Ok(x) }
""")
        report, functions = self.translate(source, self.root / "todo-out", "--verify")
        self.assertIsNone(functions["clone_local"]["todo"])
        self.assertCountEqual(
            report["verified_symbols"],
            ["handwritten_in_vec", "handwritten_nested", "inherent_clone", "crossed_clone"],
        )
        self.assertEqual(report["verified_samples"], 128)
        # A returned value combinator with a cloneable scalar error type is
        # exact; map_err with a same-type scalar conversion through ? as well.
        self.assertIsNone(functions["mapped"]["todo"], "mapped")
        self.assertIsNone(functions["mapped_error"]["todo"], "mapped_error")


if __name__ == "__main__":
    unittest.main()
