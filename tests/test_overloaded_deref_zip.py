import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]

LIB = r'''
use std::ops::{Deref, DerefMut};

pub struct B<T> { pub data: Vec<T> }
impl<T> Deref for B<T> {
    type Target = [T];
    fn deref(&self) -> &[T] { &self.data }
}
impl<T> DerefMut for B<T> {
    fn deref_mut(&mut self) -> &mut [T] { &mut self.data }
}

pub fn zip_generic<T: Copy>(xs: &[T], b: &mut B<T>) {
    for (x, y) in xs.iter().zip(b.iter_mut()) { *y = *x }
}

pub fn zip_u8(xs: &[u8], b: &mut B<u8>) { zip_generic(xs, b) }

pub fn zip_reverse<T: Copy>(xs: &[T], b: &mut B<T>) {
    for (y, x) in b.iter_mut().zip(xs.iter()) { *y = *x }
}

pub fn zip_short<T: Copy>(xs: &[T], b: &mut B<T>) {
    for (x, y) in xs.iter().zip(b.iter_mut()) { *y = *x }
}

#[derive(Clone, Copy, Debug)]
pub struct Pix(pub [u8; 2]);

pub fn copy_pix(dst: &mut [Pix], src: &[Pix]) { dst.copy_from_slice(src) }
pub fn copy_array(dst: &mut [[u8; 2]], src: &[[u8; 2]]) { dst.copy_from_slice(src) }

#[derive(Copy)]
pub struct Manual(pub u8);
impl Clone for Manual {
    fn clone(&self) -> Self { Manual(self.0.wrapping_add(1)) }
}
pub fn negative_manual_copy(dst: &mut [Manual], src: &[Manual]) { dst.copy_from_slice(src) }
pub fn negative_generic_copy<T: Copy + Clone>(dst: &mut [T], src: &[T]) { dst.copy_from_slice(src) }

pub struct Effect { pub data: Vec<u8>, pub left: bool }
impl Deref for Effect {
    type Target = [u8];
    fn deref(&self) -> &[u8] { &self.data }
}
impl DerefMut for Effect {
    fn deref_mut(&mut self) -> &mut [u8] {
        if self.left { &mut self.data[..] } else { panic!("effect") }
    }
}
pub fn negative_effect(xs: &[u8], b: &mut Effect) {
    for (x, y) in xs.iter().zip(b.iter_mut()) { *y = *x }
}
'''

MAIN = r'''
use probe::*;
fn main() {
    let mut b = B { data: vec![9u8, 9] };
    zip_generic::<u8>(&[3, 7, 11], &mut b);
    println!("normal={:?}", b.data);
    let mut through = B { data: vec![9u8, 9] };
    zip_u8(&[3, 7, 11], &mut through);
    println!("through={:?}", through.data);
    let mut rev = B { data: vec![9u8, 9] };
    zip_reverse::<u8>(&[4, 8, 12], &mut rev);
    println!("reverse={:?}", rev.data);
    let mut short = B { data: vec![9u8, 9, 9] };
    zip_short::<u8>(&[5], &mut short);
    println!("short={:?}", short.data);
    let mut pix = [Pix([0, 0]), Pix([0, 0])];
    copy_pix(&mut pix, &[Pix([1, 2]), Pix([3, 4])]);
    println!("pix={:?}", pix.iter().map(|p| p.0).collect::<Vec<_>>());
    let mut arrays = [[0u8, 0], [0, 0]];
    copy_array(&mut arrays, &[[5, 6], [7, 8]]);
    println!("arrays={:?}", arrays);
}
'''


def installed():
    return shutil.which("cargo") and shutil.which("blood")


@unittest.skipUnless(installed(), "requires cargo and Blood")
class OverloadedDerefZip(unittest.TestCase):
    def test_proven_vec_field_deref_zip_and_trivial_copy_slices(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="probe"\nversion="0.1.0"\nedition="2021"\n[workspace]\n'
            )
            (root / "src/lib.rs").write_text(LIB)
            (root / "src/main.rs").write_text(MAIN)
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            values = {}
            for line in oracle.stdout.splitlines():
                key, value = line.split("=", 1)
                values[key] = value.strip()
            self.assertEqual(values["normal"], "[3, 7]")
            self.assertEqual(values["through"], "[3, 7]")
            self.assertEqual(values["reverse"], "[4, 8]")
            self.assertEqual(values["short"], "[5, 9, 9]")

            port = root / "port"
            result = subprocess.run(
                [*CLI, root / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "zip_generic", "zip_u8", "zip_reverse", "zip_short", "copy_pix", "copy_array",
            ]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["negative_manual_copy"]["todo"], "copy_from_slice element")
            self.assertEqual(items["negative_generic_copy"]["todo"], "copy_from_slice element")
            self.assertIsNotNone(items["negative_effect"]["todo"])

            (port / "overloaded_zip_oracle.blood").write_text('''
namespace baport

test "overloaded deref zip and trivial copy slices" {
    let normal = B<u8> { data: [9u8, 9u8] }
    zip_generic<u8>([3u8, 7u8, 11u8], mut normal)
    assert normal.data == [3u8, 7u8]
    let specialized = B<u8> { data: [9u8, 9u8] }
    zip_generic__u8([3u8, 7u8, 11u8], mut specialized)
    assert specialized.data == [3u8, 7u8]
    let through = B<u8> { data: [9u8, 9u8] }
    zip_u8([3u8, 7u8, 11u8], mut through)
    assert through.data == [3u8, 7u8]
    let reverse = B<u8> { data: [9u8, 9u8] }
    zip_reverse<u8>([4u8, 8u8, 12u8], mut reverse)
    assert reverse.data == [4u8, 8u8]
    let short = B<u8> { data: [9u8, 9u8, 9u8] }
    zip_short<u8>([5u8], mut short)
    assert short.data == [5u8, 9u8, 9u8]
    let pix = [Pix { field0: [0u8, 0u8] }, Pix { field0: [0u8, 0u8] }]
    copy_pix(mut pix, [Pix { field0: [1u8, 2u8] }, Pix { field0: [3u8, 4u8] }])
    assert pix[0].field0 == [1u8, 2u8]
    assert pix[1].field0 == [3u8, 4u8]
    let arrays = [[0u8, 0u8], [0u8, 0u8]]
    copy_array(mut arrays, [[5u8, 6u8], [7u8, 8u8]])
    assert arrays == [[5u8, 6u8], [7u8, 8u8]]
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "overloaded_zip_oracle.blood"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)
