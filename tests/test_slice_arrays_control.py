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
class SliceArraysControl(unittest.TestCase):
    def test_byte_cursor_and_outer_loop_exit(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp, "loops.rs")
            source.write_text("""
pub fn consume(n: u32) -> u32 {
    let mut text = if n % 2 == 0 { "é中!" } else { "abc" };
    let mut input = text.bytes();
    text = "replacement";
    let mut value = 0u32;
    'groups: loop {
        let mut count = 0;
        while count < 2 {
            if let Some(b) = input.next() {
                if b == b'!' { break 'groups; }
                value = value.wrapping_mul(31).wrapping_add(b as u32);
                if n % 3 == 1 { break; }
                count += 1;
            } else { break 'groups; }
        }
        value = value.wrapping_add(17);
    }
    value ^ text.len() as u32 ^ input.next().is_none() as u32
}
pub fn deeper(n: u32) -> u32 {
    'top: loop { loop { while n > 0 { break 'top; } break; } break; }
    n
}
pub fn escape(s: &str) -> std::str::Bytes<'_> {
    let mut bytes = s.bytes();
    bytes.next();
    bytes
}
""")
            port = Path(tmp, "port")
            subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "128"],
                check=True, stdout=subprocess.DEVNULL,
            )
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_symbols"], ["consume"])
            self.assertEqual(report["verified_samples"], 128)
            self.assertEqual(
                {f["name"] for f in report["functions"] if f["todo"]},
                {"deeper", "escape"},
            )

    def test_array_repeat_slice_ranges_and_redundant_labels(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "slice_control.rs"
            source.write_text("""
pub fn repeat_once(x: u32) -> u32 {
    let mut seed = x;
    let a = [{
        seed += 1;
        seed
    }; 3];
    a[0] + a[1] + a[2] + seed
}
pub fn repeat_negative(x: u32) -> u32 {
    let a: [u32; 0] = [x; 0];
    a.len() as u32
}
pub fn rewrite(x: u64) -> f64 {
    let mut a = [1.0, 2.0, 3.0];
    let i = (x % 3) as usize;
    *a.get_mut(i).unwrap() = x as f64;
    *a.get(i).unwrap() + a[(i + 1) % 3]
}
fn sum_ref(x: &[f64]) -> f64 { x[0] + x[x.len() - 1] }
pub fn inclusive_len_public(x: u64) -> f64 {
    let a = [1.0, 2.0, 3.0, 4.0];
    let n = a[..=((x % 4) as usize)].len();
    sum_ref(&a[..=((x % 4) as usize)]) + n as f64
}
pub fn redundant_label(x: u32) -> u32 {
    let limit = x % 8 + 1;
    let mut n = 0;
    'outer: loop {
        n += 1;
        if n == 2 { continue 'outer; }
        if n >= limit { break 'outer; }
    }
    n
}
pub fn nonzero_ratio(x: u64) -> u64 {
    let d = x % 3 + 1;
    debug_assert_ne!(d, 0);
    100 / d
}
pub fn unreachable_arm(x: u32) -> u32 {
    match x % 2 {
        0 => 10,
        1 => 20,
        _ => unreachable!(),
    }
}
pub fn nested_outer(x: u32) -> u32 {
    'outer: loop {
        loop { continue 'outer; }
    }
    x
}
pub fn for_outer(x: u32) -> u32 {
    'outer: loop {
        for _ in 0..1 { continue 'outer; }
        break;
    }
    x
}
fn custom_unreachable(x: u32) -> u32 {
    if x == 0 { unreachable!("custom") }
    x
}
pub fn custom_valid(x: u32) -> u32 {
    if x == 0 { 1 } else { custom_unreachable(x) }
}
""")
            port = root / "port"
            subprocess.run(
                [*CLI, source, port, "--verify", "--count", "16"],
                check=True,
                stdout=subprocess.DEVNULL,
            )
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "repeat_once",
                "repeat_negative",
                "rewrite",
                "inclusive_len_public",
                "nonzero_ratio",
                "redundant_label",
                "unreachable_arm",
                "custom_unreachable",
            ]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(report["verified_samples"], 128)
            self.assertIsNotNone(items["nested_outer"]["todo"])
            self.assertIsNotNone(items["for_outer"]["todo"])
    def test_reassigned_shared_slice_can_return_none(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "reassigned_slice.rs"
            source.write_text("""
pub fn choose<'a>(x: &'a [u8], y: &'a [u8], pick: bool) -> Option<&'a [u8]> {
    let mut out = x;
    if pick {
        out = y;
        Some(out)
    } else {
        None
    }
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["choose"]["todo"])
            (port / "slice_test.blood").write_text("""
namespace baport

test "reassigned shared slice None" {
    assert match choose([1u8], [2u8], true) { .Some(v) => v.len() == 1u64 && v[0] == 2u8, .None => false }
    assert match choose([1u8], [2u8], false) { .Some(_) => false, .None => true }
}
""")
            subprocess.run(["blood", "test"], cwd=port, check=True)
