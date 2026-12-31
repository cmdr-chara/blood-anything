"""Preserve a mutable slice loan while zipping with a borrowed array."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
pub trait Band: Copy {
    type Item: Copy;
    fn samples(&mut self) -> &mut [Self::Item];
}
pub fn update<P: Band<Item = u8>>(pixel: &mut P, error: [i16; 3], factor: i16) {
    for (e, c) in error.iter().zip(pixel.samples().iter_mut()) {
        *c = match i16::from(*c) + e * factor / 16 {
            val if val < 0 => 0,
            val if val > 255 => 255,
            val => val as u8,
        }
    }
}
pub fn swap<B: Band<Item = T>, T: Copy>(input: B) -> B {
    let mut buffer = input;
    let items = buffer.samples();
    let first = items[0];
    items[0] = items[1];
    items[1] = first;
    buffer
}
pub fn extra_write<P: Band<Item = u8>>(pixel: &mut P, error: [i16; 3], seen: &mut i16) {
    for (e, c) in error.iter().zip(pixel.samples().iter_mut()) {
        *c = { *seen += e; 8 };
    }
}
pub fn exit<P: Band<Item = u8>>(pixel: &mut P, error: [i16; 3]) {
    for (e, c) in error.iter().zip(pixel.samples().iter_mut()) {
        *c = if *e == 0 { return } else { 42 };
    }
}
trait Tick {
    fn tick(&mut self) -> u8;
}
impl Tick for u8 {
    fn tick(&mut self) -> u8 { *self = self.wrapping_add(1); *self }
}
pub fn mutable_capture<P: Band<Item = u8>>(pixel: &mut P, error: [i16; 3], mut value: u8) {
    for (_e, c) in error.iter().zip(pixel.samples().iter_mut()) {
        *c = value.tick();
    }
}
pub fn capture<P: Band<Item = u8>>(pixel: &mut P, error: [i16; 3]) {
    for (e, c) in error.iter().zip(pixel.samples().iter_mut()) {
        *c = (|| (*c).wrapping_add(*e as u8))();
    }
}
"""

ORACLE = r"""
#[derive(Copy, Clone)]
struct Frame { data: [u8; 5], len: usize, calls: u8 }
impl Band for Frame {
    type Item = u8;
    fn samples(&mut self) -> &mut [u8] {
        self.calls += 1;
        &mut self.data[1..self.len + 1]
    }
}
fn main() {
    println!("namespace baport");
    for len in 0..=4 {
        let mut frame = Frame { data: [17, 7, 246, 30, 99], len, calls: 0 };
        println!("test \"projected zip {len}\" {{");
        println!("    let p = Frame {{ data: [17u8, 7u8, 246u8, 30u8, 99u8], len: {len}u64, calls: 0u8 }}");
        for factor in [7, -5] {
            update(&mut frame, [-32, 48, 23], factor);
            println!("    update<Frame>(mut p, [-32i16, 48i16, 23i16], {factor}i16)");
            println!("    assert p.calls == {}u8", frame.calls);
            for (i, value) in frame.data.iter().enumerate() {
                println!("    assert p.data[{i}] == {value}u8");
            }
        }
        if len >= 2 {
            let swapped = swap(frame);
            println!("    let swapped = swap<Frame, u8>(move p)");
            println!("    assert swapped.calls == {}u8", swapped.calls);
            for (i, value) in swapped.data.iter().enumerate() {
                println!("    assert swapped.data[{i}] == {value}u8");
            }
        }
        println!("}}");
    }
}
"""

WITNESS = """
@derive(Copy)
pub struct Frame { pub data: [u8; 5], pub len: u64, pub calls: u8 }
impl BaTrait_Band<u8> for Frame {}
impl BaScope_BaTrait_Band_samples<u8> for Frame {
    fn with_slice(mut p: Self, action: (mut [u8]) -> ()) -> () {
        p.calls = p.calls + 1u8
        let end = p.len + 1u64
        action(mut p.data[1u64..end])
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc toolchain")
class ProjectedArrayZip(unittest.TestCase):
    def test_scoped_updates_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source, port = root / "input.rs", root / "port"
            source.write_text(SOURCE)
            result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            items = {x["name"]: x for x in json.loads((port / "translation.json").read_text())["functions"]}
            for name in ("update", "swap"):
                self.assertIsNone(items[name]["todo"], items[name])
            for name in ("extra_write", "exit", "capture", "mutable_capture"):
                self.assertEqual(items[name]["todo"], "unsupported projected zip update", name)
            source.write_text(SOURCE + ORACLE)
            oracle = root / "oracle"
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", source, "-o", oracle], check=True)
            native = subprocess.check_output([oracle], text=True)
            (port / "zip_test.blood").write_text(native + WITNESS)
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "zip_test.blood"], cwd=port, capture_output=True, text=True,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("passed=5 failed=0 skipped=0 refused=0", run.stdout + run.stderr)
