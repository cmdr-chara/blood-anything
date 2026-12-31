"""A shared slice holder can implement the source of a generic copy."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_generic_trait_operations import CLI, TOOLCHAIN, installed
from witness_stubs import complete


SOURCE = r"""
pub struct Samples<B> { data: B }
pub struct Sheet<B, T> { samples: Samples<B>, width: u32, height: u32, step: usize, zero: T }
pub trait Read {
    type Item: Copy;
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    fn read(&self, x: u32, y: u32) -> Self::Item;
}
impl<B: AsRef<[T]>, T: Copy> Read for Sheet<B, T> {
    type Item = T;
    fn width(&self) -> u32 { self.width }
    fn height(&self) -> u32 { self.height }
    fn read(&self, x: u32, y: u32) -> T {
        self.samples.data.as_ref()[(self.width * y + x) as usize * self.step]
    }
}
pub struct Area { x: u32, y: u32, width: u32, height: u32 }
impl Area {
    fn new(input: &(impl Read + ?Sized), x: u32, y: u32) -> Self {
        Self { x, y, width: input.width(), height: input.height() }
    }
    fn fits(&self, output: &(impl Read + ?Sized)) -> Result<(), u32> {
        if self.x as u64 + self.width as u64 > output.width() as u64
            || self.y as u64 + self.height as u64 > output.height() as u64 {
            return Err(9);
        }
        Ok(())
    }
}
pub trait Edit: Read {
    fn put(&mut self, x: u32, y: u32, item: Self::Item);
    fn transfer(&mut self, input: Sheet<&[Self::Item], Self::Item>, x: u32, y: u32) -> Result<(), u32> {
        Area::new(&input, x, y).fits(self)?;
        for j in 0..input.height() {
            for i in 0..input.width() {
                let value = input.read(i, j);
                self.put(i + x, j + y, value);
            }
        }
        Ok(())
    }
    fn hidden(&mut self, input: Sheet<&[Self::Item], Self::Item>, x: u32) -> Result<(), u32> {
        if input.width() == x {
            self.put(0, 0, input.zero);
        }
        Ok(())
    }
    fn captured(&mut self, input: Sheet<&[Self::Item], Self::Item>, x: u32) -> Result<(), u32> {
        let read = || input.read(x, 0);
        if input.width() != 0 { self.put(0, 0, read()); }
        Ok(())
    }
    fn mutable(&mut self, input: Sheet<&mut [Self::Item], Self::Item>) -> Result<(), u32> {
        self.put(0, 0, input.read(0, 0));
        Ok(())
    }
}
"""

ORACLE = r"""
impl Edit for Sheet<Vec<u8>, u8> {
    fn put(&mut self, x: u32, y: u32, item: u8) {
        self.samples.data[(self.width * y + x) as usize] = item;
    }
}
fn main() {
    for (x, y, w, h, stride) in CASES {
        let mut dest = Sheet { samples: Samples { data: vec![99; 12] }, width: 4, height: 3, step: 1, zero: 0 };
        let samples = [11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22];
        let source = Sheet { samples: Samples { data: &samples[..] }, width: w, height: h, step: stride, zero: 0 };
        let result = dest.transfer(source, x, y);
        println!("{} {:?}", result.is_ok(), dest.samples.data);
    }
}
"""

CASES = [(1, 1, 2, 2, 2), (0, 0, 4, 3, 1), (2, 2, 2, 1, 3),
         (4, 0, 0, 3, 1), (2, 3, 1, 0, 1), (3, 1, 2, 2, 1),
         (0, 2, 1, 2, 1), (4294967295, 0, 2, 1, 1)]

WITNESSES = r"""
impl BaTrait_Read<u8> for Sheet<Vec<u8>, u8> {
    fn width(v: Self) -> u32 { v.width }
    fn height(v: Self) -> u32 { v.height }
    fn read(v: Self, move x: u32, move y: u32) -> u8 {
        v.samples.data[(v.width * y + x).to_u64() * v.step]
    }
}
impl BaTrait_Edit<u8> for Sheet<Vec<u8>, u8> {
    fn put(mut v: Self, move x: u32, move y: u32, move item: u8) -> () {
        v.samples.data[(v.width * y + x).to_u64()] = item
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc")
class SliceReader(unittest.TestCase):
    def test_strided_transfer(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            path = root / "example.rs"
            path.write_text(SOURCE)
            port = root / "port"
            result = subprocess.run([*CLI, path, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            functions = json.loads((port / "translation.json").read_text())["functions"]
            items = {f["rust"]: f for f in functions}
            target = items["Edit::transfer"]
            self.assertIsNone(target["todo"], (target, result.stdout, result.stderr))
            self.assertEqual(target["mut_params"], [0])
            self.assertEqual(target["needs"], [])
            for method in ["hidden", "captured", "mutable"]:
                self.assertIsNotNone(items[f"Edit::{method}"]["todo"], method)
            source = (port / "port.blood").read_text()
            path.write_text(SOURCE + ORACLE.replace("CASES", str(CASES)))
            run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", path, "-o", root / "oracle"],
                capture_output=True, text=True,
            )
            self.assertEqual(run.returncode, 0, run.stderr)
            expected = subprocess.check_output([root / "oracle"], text=True).splitlines()
            self.assertEqual(len(expected), len(CASES))
            code = ["namespace baport", complete(source, WITNESSES)]
            for index, ((x, y, w, h, step), outcome) in enumerate(zip(CASES, expected)):
                ok, data = outcome.split(" ", 1)
                code.append(f'''
test "strided copy {index}" {{
    let dst = Sheet<Vec<u8>, u8> {{ samples: Samples<Vec<u8>> {{ data: [99u8,99u8,99u8,99u8,99u8,99u8,99u8,99u8,99u8,99u8,99u8,99u8] }}, width: 4, height: 3, step: 1, zero: 0 }}
    let src = Sheet<Vec<u8>, u8> {{ samples: Samples<Vec<u8>> {{ data: [11u8,12u8,13u8,14u8,15u8,16u8,17u8,18u8,19u8,20u8,21u8,22u8] }}, width: {w}, height: {h}, step: {step}, zero: 0 }}
    let result = try transfer<u8, Sheet<Vec<u8>, u8>, Sheet<Vec<u8>, u8>>(mut dst, src, {x}u32, {y}u32)
    assert result.is_ok() == {ok}
    let expected: Vec<u8> = {data}
    assert dst.samples.data == expected
}}
''')
            (port / "copy_test.blood").write_text("\n".join(code))
            blood = subprocess.run(
                ["blood", "--db", str(root / "db"), "test", "--engine", "native", "copy_test.blood"],
                cwd=port, capture_output=True, text=True, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            )
            self.assertEqual(blood.returncode, 0, blood.stdout + blood.stderr + source[:3000])
            self.assertIn(f"executed={len(CASES)} passed={len(CASES)} failed=0", blood.stdout + blood.stderr)
