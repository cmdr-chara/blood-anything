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
class UnsafeCheckedAccess(unittest.TestCase):
    def test_checked_unchecked_access_integer_transmute_and_negative_forms(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "unsafe_access.rs"
            source.write_text("""
fn bump(at: &mut usize) -> u32 {
    *at = 2;
    9
}

fn touch(xs: &mut Vec<u32>) -> u32 {
    xs[0] = 77;
    5
}

static PAIRS: [(u64, u64); 3] = [(3, 30), (5, 50), (7, 70)];

pub fn unchecked_tuple_read(x: u64) -> u64 {
    let at = (x % 3) as usize;
    let pair = unsafe { *PAIRS.get_unchecked(at) };
    pair.0 + (100 * pair.1)
}

pub fn unchecked_union_like(x: u64) -> u64 {
    let mut parent = vec![1usize, 3, 2, 3];
    let mut j = (x % 4) as usize;
    unsafe {
        let p = *parent.get_unchecked(j);
        *parent.get_unchecked_mut(j) = *parent.get_unchecked(p);
        if j != p {
            j = p;
        }
    }
    (parent[0] + parent[1] + parent[2] + parent[3] + j) as u64
}

pub fn unchecked_compound(x: u64) -> u64 {
    let mut xs = vec![10u32, 20, 30];
    let mut at = (x % 3) as usize;
    unsafe {
        *xs.get_unchecked_mut(at) += 1;
        at = if at == 2 { 0 } else { 2 };
        *xs.get_unchecked_mut(at) ^= 7;
    }
    (xs[0] + 10 * xs[1] + 100 * xs[2]) as u64
}

pub fn rhs_moves_index(x: u64) -> u64 {
    let mut xs = vec![10u32, 20, 30];
    let mut at = (x % 2) as usize;
    unsafe {
        *xs.get_unchecked_mut(at) = bump(&mut at);
    }
    (xs[0] + 10 * xs[1] + 100 * xs[2]) as u64
}

pub fn rhs_moves_index_compound(x: u64) -> u64 {
    let mut xs = vec![10u32, 20, 30];
    let mut at = (x % 2) as usize;
    unsafe {
        *xs.get_unchecked_mut(at) += bump(&mut at);
    }
    (xs[0] + 10 * xs[1] + 100 * xs[2]) as u64
}

pub fn rhs_moves_receiver(x: u64) -> u64 {
    let mut xs = vec![10u32, 20, 30];
    let at = (x % 3) as usize;
    unsafe {
        *xs.get_unchecked_mut(at) = touch(&mut xs);
    }
    (xs[0] + 10 * xs[1] + 100 * xs[2]) as u64
}

pub fn integer_transmute_bits(x: u64) -> u64 {
    let a: i64 = unsafe { core::mem::transmute(x) };
    let small: u32 = (x as u32) ^ 0x8000_0000;
    let signed: i32 = unsafe { core::mem::transmute(small) };
    let back: u32 = unsafe { core::mem::transmute(signed) };
    let word: usize = (x as usize) | (1usize << (usize::BITS as usize - 1));
    let signed_word: isize = unsafe { core::mem::transmute(word) };
    let neg = if a < 0 { 1u64 } else { 0 };
    let sign32 = if signed < 0 { 2u64 } else { 0 };
    let sign_word = if signed_word < 0 { 4u64 } else { 0 };
    neg + sign32 + sign_word + (back as u64) + ((a as u64) & 1)
}

pub fn integer_transmute_widths(x: u64) -> u64 {
    let x8 = (x as u8) | 0x80;
    let x16 = (x as u16) | 0x8000;
    let x32 = (x as u32) | 0x8000_0000;
    let x64 = x | 0x8000_0000_0000_0000;
    let s8: i8 = unsafe { core::mem::transmute(x8) };
    let s16: i16 = unsafe { core::mem::transmute(x16) };
    let s32: i32 = unsafe { core::mem::transmute(x32) };
    let s64: i64 = unsafe { core::mem::transmute(x64) };
    let mut out = 0u64;
    if s8 < 0 { out += 1; }
    if s16 < 0 { out += 2; }
    if s32 < 0 { out += 4; }
    if s64 < 0 { out += 8; }
    let r8: u8 = unsafe { core::mem::transmute(s8) };
    let r16: u16 = unsafe { core::mem::transmute(s16) };
    let r32: u32 = unsafe { core::mem::transmute(s32) };
    let r64: u64 = unsafe { core::mem::transmute(s64) };
    out ^ (r8 as u64) ^ (r16 as u64) ^ (r32 as u64) ^ r64
}

pub fn unchecked_integer_ops(x: u64) -> u64 {
    let a = (x % 100) + 1;
    let b = unsafe { a.unchecked_add(3) };
    let c = unsafe { b.unchecked_sub(2) };
    unsafe { c.unchecked_mul(2) }
}

pub fn volatile_mut_local(x: u64) -> u64 {
    let mut y = x ^ 1;
    y ^= 7;
    let z = unsafe { core::ptr::read_volatile(&mut y) };
    y = z ^ (x & 3);
    y
}

pub fn stored_mut_reference(x: u64) -> u64 {
    let mut xs = vec![1u32, 2];
    let at = (x % 2) as usize;
    let r = unsafe { xs.get_unchecked_mut(at) };
    *r += 1;
    (xs[0] + xs[1]) as u64
}

pub fn volatile_pointer(x: u64) -> u64 {
    let p = &x as *const u64;
    unsafe { core::ptr::read_volatile(p) }
}

pub fn unchecked_range(x: u64) -> u64 {
    let xs = [1u8, 2, 3];
    let part = unsafe { xs.get_unchecked((x as usize % 2)..) };
    part.len() as u64
}

pub fn enum_transmute(x: u64) -> u64 {
    enum E { A, B }
    let e: E = unsafe { core::mem::transmute((x % 2) as u8) };
    match e { E::A => 1, E::B => 2 }
}

pub fn reference_transmute(x: u64) -> u64 {
    let y = x;
    let r: &u64 = unsafe { core::mem::transmute(&y as *const u64) };
    *r
}
""")
            port = root / "port"
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "32"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            verified = [
                "unchecked_tuple_read",
                "unchecked_union_like",
                "unchecked_compound",
                "rhs_moves_index",
                "rhs_moves_index_compound",
                "rhs_moves_receiver",
                "integer_transmute_bits",
                "integer_transmute_widths",
                "unchecked_integer_ops",
                "volatile_mut_local",
            ]
            for name in verified:
                self.assertIsNone(items[name]["todo"], name)
            self.assertCountEqual(report["verified_symbols"], verified)
            self.assertEqual(report["verified_samples"], 32 * len(verified))
            self.assertEqual(items["stored_mut_reference"]["todo"], "local mutable reference alias")
            self.assertIsNotNone(items["volatile_pointer"]["todo"])
            self.assertIn(
                items["unchecked_range"]["todo"],
                [
                    "method core::slice::<impl [T]>::get_unchecked",
                    "method std::slice::<impl [T]>::get_unchecked",
                ],
            )
            for name in ["enum_transmute", "reference_transmute"]:
                self.assertIn(
                    items[name]["todo"],
                    [
                        "call to std::intrinsics::transmute",
                        "call to core::intrinsics::transmute",
                    ],
                )
