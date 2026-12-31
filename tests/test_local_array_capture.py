"""Compare repeated mutable array captures and enumerated trait views with Rust."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r'''
pub trait Components: Copy {
    type Unit: Copy;
    fn units(&self) -> &[Self::Unit];
    fn units_mut(&mut self) -> &mut [Self::Unit];
}

pub fn combine<T: Components<Unit = u32>>(left: T, right: T) -> T {
    let mut scratch = [[0u32; 2]; 2];
    let mut add = |use_right: bool, column: usize, factor: u32| {
        let src = if use_right { right } else { left };
        for (i, word) in src.units().iter().enumerate() {
            scratch[i][column] = scratch[i][column] + *word * factor;
        }
        src
    };
    let mut output = add(false, 0, 3);
    add(true, 1, 2);
    add(true, 0, 1);
    for (i, word) in output.units_mut().iter_mut().enumerate() {
        *word = scratch[i][0] - scratch[i][1];
    }
    output
}

pub fn escape() -> u32 {
    let mut scratch = [0u32; 1];
    let set = |n: u32| scratch[0] = n;
    let mut alias = set;
    alias(3);
    scratch[0]
}
pub fn moved() -> u32 {
    let mut scratch = [1u32; 1];
    let mut set = move |n: u32| { scratch[0] += n; scratch[0] };
    set(3) + set(4) + scratch[0]
}
pub fn borrowed(scratch: &mut [u32; 1]) {
    let mut set = |n: u32| scratch[0] = n;
    set(3);
}
pub trait Escaping: Copy {
    type Unit: Copy + 'static;
    fn units_mut(&mut self) -> &'static mut [Self::Unit];
}
pub fn unrelated<T: Escaping<Unit = u32>>(mut value: T) -> T {
    for (i, x) in value.units_mut().iter_mut().enumerate() { *x = i as u32; }
    value
}

#[derive(Clone, Copy)]
pub struct Pair(pub [u32; 2]);
impl Components for Pair {
    type Unit = u32;
    fn units(&self) -> &[u32] { &self.0 }
    fn units_mut(&mut self) -> &mut [u32] { &mut self.0 }
}

pub fn early<T: Components<Unit = u32>>(left: T) -> T {
    let mut output = left;
    for (i, word) in output.units_mut().iter_mut().enumerate() {
        if i == 1 { return left; }
        *word = 99;
    }
    output
}

pub fn capture_again() -> u32 {
    let mut scratch = [0u32; 1];
    let mut set = |n: u32| scratch[0] = n;
    let mut nested = || set(9);
    nested();
    scratch[0]
}
'''

ORACLE = r'''
fn main() {
    println!("namespace baport");
    println!("test \"repeated array writes and scoped iteration\" {{");
    for (i, (a, b, c, d)) in [(5, 9, 2, 4), (7, 11, 0, 0), (3, 5, 9, 15)].into_iter().enumerate() {
        let Pair([x, y]) = combine(Pair([a, b]), Pair([c, d]));
        println!("    let left{i} = Pair {{ field0: [{a}u32, {b}u32] }}");
        println!("    let right{i} = Pair {{ field0: [{c}u32, {d}u32] }}");
        println!("    let actual{i} = combine<Pair>(move left{i}, move right{i})");
        println!("    assert actual{i}.field0 == [{x}u32, {y}u32]");
    }
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class LocalArrayCapture(unittest.TestCase):
    def test_scoped_calls_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "arrays.rs"
            fixture.write_text(SOURCE)
            port = root / "port"
            translation = subprocess.run([*CLI, fixture, port], capture_output=True, text=True)
            self.assertEqual(translation.returncode, 0, translation.stdout + translation.stderr)
            report = json.loads((port / "translation.json").read_text())
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            self.assertIsNone(todos["combine"])
            for name in ("escape", "moved", "borrowed", "capture_again", "unrelated", "early"):
                self.assertIsNotNone(todos[name], name)
            oracle = root / "oracle"
            fixture.write_text(SOURCE + ORACLE)
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", fixture, "-o", oracle],
                check=True,
            )
            (port / "arrays_test.blood").write_text(subprocess.check_output([oracle], text=True))
            native = subprocess.run(
                ["blood", "--db", str(root / "db"), "test", "--engine", "native", "arrays_test.blood"],
                cwd=port, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-5000:])
            self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
