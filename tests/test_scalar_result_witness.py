"""Dispatch a resolved scalar conversion by its generic output type."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


DEPENDENCY = r'''
pub trait MapTo<T> { fn transform(self) -> T; }
impl MapTo<u8> for i32 {
    #[inline] fn transform(self) -> u8 { self as u8 }
}
impl MapTo<i32> for i32 {
    #[inline] fn transform(self) -> i32 { self }
}
impl MapTo<f32> for i32 {
    #[inline] fn transform(self) -> f32 { self as f32 }
}

pub trait Adjust<T> { fn adjust(self) -> T; }
impl Adjust<i32> for i32 {
    #[inline] fn adjust(self) -> i32 { self.wrapping_add(1) }
}
'''

SOURCE = r'''
use scalar_ops::{MapTo, Adjust};
pub fn convert<T: Copy>(input: i32) -> T where i32: MapTo<T> {
    input.transform()
}
pub fn indirect<T: Copy>(input: i32) -> T where i32: MapTo<T> {
    convert(input)
}
pub fn trimmed<T: Copy + PartialEq>(input: &[T]) -> Vec<T> where i32: MapTo<T> {
    let zero: T = 0i32.transform();
    let mut buffer = input.to_vec();
    while buffer.len() > 2 && buffer.last().unwrap().eq(&zero) && buffer.first().unwrap().eq(&zero) {
        buffer.remove(0);
        buffer.remove(buffer.len() - 1);
    }
    buffer
}
pub fn unsupported<T: Copy>(input: i32) -> T where i32: Adjust<T> {
    input.adjust()
}
'''

ORACLE = r'''
use scalar_results::{convert, indirect, trimmed};
fn main() {
    println!("namespace baport");
    println!("test \"scalar conversion\" {{");
    for n in [-12345678, -1, 0, 255, 256, 16777217] {
        println!("    assert convert<u8>({n}i32) == {}u8", convert::<u8>(n));
        println!("    assert indirect<i32>({n}i32) == {}i32", indirect::<i32>(n));
        println!("    assert convert<f32>({n}i32) == {:.1}f32", convert::<f32>(n));
    }
    for input in [&[][..], &[0u8, 0], &[0, 0, 3, 0, 0], &[0, 2, 1], &[0, 0, 0, 0]] {
        let expected = trimmed(input);
        println!("    {{");
        println!("        let input: Vec<u8> = {input:?}");
        println!("        let expected: Vec<u8> = {expected:?}");
        println!("        assert trimmed<u8>(input) == expected");
        println!("    }}");
    }
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ScalarResultWitness(unittest.TestCase):
    def test_external_scalar_mir_and_unsupported_operation(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for name, folder, source in (
                ("scalar_ops", root / "ops", DEPENDENCY),
                ("scalar_results", root, SOURCE),
            ):
                (folder / "src").mkdir(parents=True)
                (folder / "src/lib.rs").write_text(source)
                (folder / "Cargo.toml").write_text(
                    f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n'
                )
            with (root / "Cargo.toml").open("a") as manifest:
                manifest.write('[dependencies]\nscalar_ops = { path = "ops" }\n')
            port = root / "port"
            translated = subprocess.run(
                [*CLI, root / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {f["rust"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(items["convert"])
            self.assertIsNone(items["indirect"])
            self.assertTrue(items["unsupported"])
            self.assertIsNone(items["trimmed"])
            (root / "src/main.rs").write_text(ORACLE)
            run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=root, capture_output=True, text=True,
            )
            self.assertEqual(run.returncode, 0, run.stderr)
            (port / "conversion_test.blood").write_text(run.stdout)
            native = subprocess.run(
                ["blood", "test", "conversion_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
