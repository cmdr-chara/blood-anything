"""Private records can store a closed set of boxed function items."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_fn_pointer_closures import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class BoxedFnFields(unittest.TestCase):
    def test_select_store_and_call(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "callback.rs"
            source.write_text(r"""
struct Filter<'a> {
    kernel: Box<dyn Fn(u32) -> u32 + 'a>,
    offset: u32,
}

fn double(x: u32) -> u32 { x * 2 }
fn square(x: u32) -> u32 { x * x }

fn apply(filter: &mut Filter, x: u32) -> u32 {
    let v = (filter.kernel)(x + filter.offset);
    filter.offset += 1;
    v
}

pub fn probe(n: u32) -> u32 {
    let mut filter = match n % 3 {
        0 => Filter { kernel: Box::new(double), offset: 1 },
        1 => Filter { kernel: Box::new(square), offset: 2 },
        _ => Filter { kernel: Box::new(double), offset: 4 },
    };
    let x = n % 11;
    apply(&mut filter, x) + apply(&mut filter, x)
}

trait Channels {
    fn channels_mut(&mut self) -> &mut [u32];
}
struct Pixel([u32; 4]);
impl Channels for Pixel {
    fn channels_mut(&mut self) -> &mut [u32] { &mut self.0 }
}
pub fn accumulate(n: u32) -> u32 {
    let mut pixel = Pixel([1, 2, 3, 4]);
    let input = [n % 11, 5, 9];
    let step = Filter { kernel: Box::new(double), offset: 0 };
    for (out, &x) in pixel.channels_mut().iter_mut().zip(&input) {
        *out += (step.kernel)(x);
    }
    pixel.0[0] + pixel.0[1] + pixel.0[2] + pixel.0[3]
}

trait Format: Copy { type Item: Copy; }
#[derive(Clone, Copy)]
struct Channel<T: Copy>(T);
impl<T: Copy> Format for Channel<T> { type Item = T; }

struct Frame<P: Format, C> {
    pixel: P,
    data: C,
    meta: u32,
}
impl<P: Format> Frame<P, Vec<P::Item>> {
    fn copy_meta<O: Format, C>(&mut self, other: &Frame<O, C>) {
        self.meta = other.meta;
    }
}
fn transfer<P: Format>(source: &Frame<P, Vec<P::Item>>) -> u32 {
    let mut target = Frame { pixel: Channel(1u32), data: vec![0u32], meta: 0 };
    target.copy_meta(source);
    target.meta
}
impl<P: Format, C> Frame<P, C> where C: std::ops::Deref<Target=[P::Item]> + std::ops::DerefMut {
    fn samples(&mut self) -> &mut [P::Item] {
        let len = self.meta as usize;
        &mut self.data[..len]
    }
}
fn overwrite<P: Format<Item=S>, S: Copy>(frame: &mut Frame<P, Vec<S>>, value: S) {
    let data = frame.samples();
    data[0] = value;
}
pub fn metadata(x: u32) -> u32 {
    let value = transfer(&Frame { pixel: Channel(1u8), data: vec![1u8], meta: x });
    let mut dst = Frame { pixel: Channel(0u32), data: vec![0u32], meta: 1 };
    overwrite(&mut dst, value);
    dst.data[0]
}

struct FloatFilter { sample: Box<dyn Fn(f32) -> f32> }
fn scale(x: f32) -> f32 { 3.0 * x }
fn exponential(x: f32) -> f32 { x.exp() }
pub fn sample(flag: bool, input: f32) -> f32 {
    let filter = if flag {
        FloatFilter { sample: Box::new(scale) }
    } else {
        FloatFilter { sample: Box::new(exponential) }
    };
    (filter.sample)(input)
}
""")
            port = root / "port"
            run = subprocess.run(
                [*CLI, source, port, "--verify", "--edges"], capture_output=True, text=True,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["blocked"], 0, report["functions"])
            self.assertCountEqual(report["verified_symbols"], ["probe", "accumulate", "metadata"])
            self.assertEqual(report["verified_samples"], 96)
            transfer = next(item for item in report["functions"] if item["rust"] == "transfer")
            self.assertTrue(any("copy_meta__Channel_u32_" in call for call in transfer["calls"]))
            apply = next(item for item in report["functions"] if item["rust"] == "apply")
            self.assertCountEqual(apply["calls"], ["double", "square"])
            sample = next(item for item in report["functions"] if item["rust"] == "sample")
            self.assertEqual(sample["needs"], ["BaFfi"])
            with (port / "port.blood").open("a") as output:
                output.write(r'''
test "boxed callbacks retain their tag and mutable sibling fields" {
    assert probe(0u32) == 6u32
    assert probe(1u32) == 25u32
    assert probe(2u32) == 26u32
    assert accumulate(7u32) == 52u32
    assert metadata(15u32) == 15u32
    provide { BaFfi } {
        assert sample(true, 2.5f32) == 7.5f32
        assert sample(false, 0.0f32) == 1.0f32
    }
}
''')
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db"],
                cwd=port, capture_output=True, text=True,
                env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            log = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, log)
            self.assertIn("executed=1", log)

    def test_open_or_effectful_construction_stays_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "unsupported.rs"
            source.write_text(r"""
fn double(x: u32) -> u32 { x * 2 }

struct Captured { f: Box<dyn Fn(u32) -> u32>, base: u32 }
pub fn captured(x: u32) -> u32 {
    let k = Captured { f: Box::new(move |n| n + x), base: 1 };
    (k.f)(k.base)
}

struct Block { f: Box<dyn Fn(u32) -> u32>, base: u32 }
pub fn effect(mut x: u32) -> u32 {
    let k = Block { f: Box::new({ x += 1; double }), base: x };
    (k.f)(k.base)
}

struct Replaced { f: Box<dyn Fn(u32) -> u32>, base: u32 }
pub fn replaced(x: u32) -> u32 {
    let mut k = Replaced { f: Box::new(double), base: x };
    k.f = Box::new(move |n| n + x);
    (k.f)(k.base)
}

struct Stateful([u32; 2]);
impl Stateful {
    fn slice(&mut self) -> &mut [u32] {
        self.0[0] += 1;
        &mut self.0
    }
}
pub fn side_effect(x: u32) -> u32 {
    let mut target = Stateful([x, 0]);
    for (out, &value) in target.slice().iter_mut().zip(&[1, 2]) {
        *out += value;
    }
    target.0[0]
}

pub struct Open { pub f: Box<dyn Fn(u32) -> u32>, pub base: u32 }
pub fn open(x: u32) -> u32 {
    let k = Open { f: Box::new(double), base: x };
    (k.f)(k.base)
}
""")
            port = root / "port"
            run = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            report = json.loads((port / "translation.json").read_text())
            blocked = {item["rust"] for item in report["functions"] if item["todo"]}
            self.assertTrue({"captured", "effect", "replaced", "open", "side_effect"} <= blocked, blocked)
