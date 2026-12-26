import json
import os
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
class BoolCompoundIndex(unittest.TestCase):
    def test_indexed_bool_compound_assignment_and_effects(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source_text = r"""
pub fn theta_like(state: &mut [[[bool; 4]; 2]; 2]) {
    let mut c = [[false; 4]; 2];
    for x in 0..2 {
        for z in 0..4 {
            c[x][z] = state[x][0][z];
            for y in 1..2 { c[x][z] ^= state[x][y][z]; }
        }
    }
    for x in 0..2 {
        for z in 0..4 {
            state[x][0][z] ^= c[(x + 1) % 2][z];
            state[x][1][z] ^= c[x][z];
        }
    }
}
pub fn checksum(state: &[[[bool; 4]; 2]; 2]) -> u64 {
    let mut out = 0;
    for x in 0..2 { for y in 0..2 { for z in 0..4 {
        if state[x][y][z] { out += (x * 8 + y * 4 + z) as u64 + 1; }
    } } }
    out
}
pub fn bit_ops(x: bool, y: bool) -> u8 {
    let mut a = [x, y, false];
    a[0] ^= y;
    a[1] &= x;
    a[2] |= a[0];
    (a[0] as u8) + 2 * (a[1] as u8) + 4 * (a[2] as u8)
}
pub fn effect_order() -> u64 {
    let mut a = [false, false];
    let mut events = 0u64;
    a[{ events = events * 10 + 2; 1usize }] ^= { events = events * 10 + 3; true };
    if a[1] { events + 10 } else { events }
}
pub fn direct_slice(state: &mut [bool], rhs: bool) {
    state[0] ^= rhs;
    let first = state[0];
    state[1] |= first;
}
pub fn index_return(flag: bool) -> bool {
    let mut a = [true, false];
    a[{ if flag { return true }; 0usize }] ^= true;
    a[0]
}
pub fn index_panic(flag: bool) -> bool {
    let mut a = [true, false];
    a[{ if flag { panic!("boom") }; 0usize }] ^= true;
    a[0]
}
pub fn generic_compound<T>(x: bool, marker: T) -> bool {
    let _ = marker;
    let mut a = [x, false];
    a[1] ^= x;
    a[1]
}
pub fn concrete(x: bool) -> bool { generic_compound::<u64>(x, 0) }
pub fn bool_oob(at: usize) {
    let mut a = [true];
    a[at] ^= true;
}
"""
            source = root / "bool_compound.rs"
            source.write_text(source_text)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "theta_like", "checksum", "bit_ops", "effect_order", "direct_slice",
                "index_return", "index_panic", "generic_compound", "concrete", "bool_oob",
            ]:
                self.assertIsNone(items[name]["todo"], name)

            oracle = root / "oracle.rs"
            initial = """[
        [[true, false, true, false], [false, true, false, true]],
        [[false, false, true, true], [true, true, false, false]],
    ]"""
            oracle.write_text(source_text + f"""
fn main() {{
    let mut state: [[[bool; 4]; 2]; 2] = {initial};
    theta_like(&mut state);
    println!("{{}}", checksum(&state));
    println!("{{:?}}", state);
    for x in [false, true] {{ for y in [false, true] {{ println!("{{}}", bit_ops(x, y)); }} }}
    println!("{{}}", effect_order());
    println!("{{}}", generic_compound::<u64>(true, 0));
    println!("{{}}", concrete(false));
    let mut slice = [false, true];
    direct_slice(&mut slice, true);
    println!("{{:?}}", slice);
    println!("{{}}", index_return(false));
    println!("{{}}", index_return(true));
    println!("{{}}", index_panic(false));
}}
""")
            binary = root / "oracle"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle,
                 "-C", "overflow-checks=on", "-o", binary],
                check=True,
                capture_output=True,
                text=True,
            )
            rows = subprocess.check_output([binary], text=True).splitlines()
            checksum, state = rows[0], rows[1]
            bit_rows = [int(row) for row in rows[2:6]]
            lines = ['test "indexed bool compound assignment" {']
            lines.append(f"    let state: [[[bool; 4]; 2]; 2] = {initial.replace('true', 'true').replace('false', 'false')}")
            lines.append("    baport.theta_like(mut state)")
            lines.append(f"    assert baport.checksum(state) == {checksum}u64")
            lines.append(f"    assert state == {state}")
            for index, expected in enumerate(bit_rows):
                x = "true" if index >= 2 else "false"
                y = "true" if index % 2 else "false"
                lines.append(f"    assert baport.bit_ops({x}, {y}) == {expected}u8")
            lines.append(f"    assert baport.effect_order() == {rows[6]}u64")
            lines.append(f"    assert baport.generic_compound<u64>(true, 0u64) == {rows[7]}")
            lines.append(f"    assert baport.concrete(false) == {rows[8]}")
            lines.append("    let slice = [false, true]")
            lines.append("    baport.direct_slice(mut slice, true)")
            lines.append(f"    assert slice == {rows[9]}")
            lines.append(f"    assert baport.index_return(false) == {rows[10]}")
            lines.append(f"    assert baport.index_return(true) == {rows[11]}")
            lines.append(f"    assert baport.index_panic(false) == {rows[12]}")
            lines.append("}")
            test = port / "bool_compound_test.blood"
            test.write_text("\n".join(lines) + "\n")
            env = {**os.environ, "BLOOD_CC": "/usr/bin/clang-19", "BLOOD_NO_VERDICT_CACHE": "1"}
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "positive-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)

            negative_oracle = root / "negative_oracle.rs"
            negative_oracle.write_text(source_text + """
fn main() {
    match std::env::args().nth(1).unwrap().as_str() {
        "oob" => bool_oob(1),
        "panic" => { let _ = index_panic(true); }
        _ => unreachable!(),
    }
}
""")
            negative_binary = root / "negative-oracle"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", negative_oracle,
                 "-C", "overflow-checks=on", "-o", negative_binary],
                check=True,
                capture_output=True,
                text=True,
            )
            rust = subprocess.run([negative_binary, "oob"], capture_output=True)
            self.assertNotEqual(rust.returncode, 0, "Rust unexpectedly accepted")
            negative = port / "negative_oob.blood"
            negative.write_text('test "negative oob" { baport.bool_oob(1u64) }\n')
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "negative-db", negative],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertNotEqual(result.returncode, 0, "Blood unexpectedly accepted")
            self.assertIn("blood trap", result.stdout + result.stderr)

            rust = subprocess.run([negative_binary, "panic"], capture_output=True)
            self.assertNotEqual(rust.returncode, 0, "Rust unexpectedly accepted index panic")
            negative = port / "negative_index_panic.blood"
            negative.write_text('test "negative index panic" { let ignored = baport.index_panic(true) }\n')
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "negative-panic-db", negative],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertNotEqual(result.returncode, 0, "Blood unexpectedly accepted index panic")
            self.assertIn("blood trap", result.stdout + result.stderr)

    def test_overloaded_and_reference_places_are_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "rejected_places.rs"
            source.write_text(r"""
use std::ops::{Deref, DerefMut, Index, IndexMut};
pub struct Custom { pub values: [bool; 2], pub reads: u8 }
impl Index<usize> for Custom {
    type Output = bool;
    fn index(&self, index: usize) -> &bool { &self.values[index] }
}
impl IndexMut<usize> for Custom {
    fn index_mut(&mut self, index: usize) -> &mut bool {
        self.reads += 1;
        &mut self.values[index]
    }
}
pub fn custom_index(mut c: Custom) -> Custom {
    c[0] ^= true;
    c
}
pub struct Inner { pub values: [bool; 2] }
pub struct Outer { pub inner: Inner, pub derefs: u8 }
impl Deref for Outer { type Target = Inner; fn deref(&self) -> &Inner { &self.inner } }
impl DerefMut for Outer {
    fn deref_mut(&mut self) -> &mut Inner {
        self.derefs += 1;
        &mut self.inner
    }
}
pub fn custom_deref(mut outer: Outer) -> Outer {
    outer.values[0] ^= true;
    outer
}
pub fn bool_reassigned<'a>(x: &'a mut [bool; 2], y: &'a mut [bool; 2], pick: bool) {
    let mut r = x;
    if pick { r = y; }
    r[0] ^= true;
}
pub fn bool_reassigned_param<'a>(mut r: &'a mut [bool; 2], y: &'a mut [bool; 2]) {
    r = y;
    r[0] ^= true;
}
pub fn bool_alias() {
    let mut a = [true, false];
    let r = &mut a;
    r[0] ^= true;
}
pub fn wide_direct(v: &mut Vec<u128>) { v[0] += 1; }
pub fn wide_slice(v: &mut [u128]) { v[0] += 1; }
pub fn wide_alias() {
    let mut v = vec![1u128];
    let r = &mut v;
    r[0] += 1;
}
""")
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["custom_index"]["todo"], "overloaded index")
            self.assertEqual(items["custom_deref"]["todo"], "compound boolean place")
            self.assertEqual(items["bool_reassigned"]["todo"], "local mutable reference alias")
            self.assertEqual(items["bool_reassigned_param"]["todo"], "reassignable reference")
            self.assertEqual(items["bool_alias"]["todo"], "compound boolean place")
            for name in ["wide_direct", "wide_slice", "wide_alias"]:
                self.assertEqual(items[name]["todo"], "128-bit compound place", name)


if __name__ == "__main__":
    unittest.main()
