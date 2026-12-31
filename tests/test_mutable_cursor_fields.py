"""One-element views returned by field getters and counted cursors."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
pub struct Holder<R> { pub data: R, pub tag: u16 }
pub fn access<R>(h: &mut Holder<R>) -> &mut R { &mut h.data }

pub struct Meter<'a, R> { pub input: &'a mut R, pub total: u64 }
pub fn start<R>(input: &mut R) -> Meter<'_, R> { Meter { input, total: 0 } }
pub fn resume<R>(input: &mut R) -> Meter<'_, R> { Meter { total: 0x1234, input } }

pub struct Channel { pub shift: u8, pub scale: (u32, u32) }
pub struct Layout { pub low: Channel, pub high: Channel }
const fn channel(shift: u8, mul: u32) -> Channel {
    Channel { shift, scale: (mul, mul + 2) }
}
static SHAPE: Layout = Layout { high: channel(7, 37), low: channel(3, 5) };
pub fn component(shape: Option<&Layout>, high: bool) -> u32 {
    let shape = shape.unwrap();
    let part = if high { &shape.high } else { &shape.low };
    (part.scale.0 + part.scale.1) << part.shift
}
pub fn sample(high: bool) -> u32 { component(Some(&SHAPE), high) }

#[derive(Debug, Copy, Clone)]
pub struct Progress { pub offset: Option<u32> }
pub fn position(progress: Progress) -> u32 {
    match progress.offset {
        Some(n) => n,
        None => unreachable!("missing progress: {:?}", progress),
    }
}
"""

ORACLE = r"""
fn main() {
    println!("namespace baport");
    println!("priv fn lend(mut storage: [u32]) -> Holder<[u32]> from {{ storage }} {{");
    println!("    Holder<[u32]> {{ data: storage, tag: 9u16 }}");
    println!("}}");
    for n in [0u32, 7, 256, 70000] {
        let mut h = Holder { data: n, tag: 9 };
        *access(&mut h) += 2;
        println!("test \"field {n}\" {{");
        let progress = Progress { offset: Some(n) };
        println!("    assert position(Progress {{ offset: .Some({n}u32) }}) == {}u32", position(progress));
        println!("    let storage: [u32; 1] = [{n}u32]");
        println!("    let h = lend(mut storage)");
        println!("    let field = access<u32>(mut h)");
        println!("    field[0] += 2u32");
        println!("    assert h.tag == {}u16", h.tag);
        println!("    assert h.data[0] == {}u32", h.data);
        println!("    assert storage[0] == {}u32", h.data);
        println!("}}");
        for (f, init) in [("start", start::<u32> as fn(&mut u32) -> Meter<'_, u32>),
                          ("resume", resume::<u32>)] {
            let mut input = n;
            let mut cursor = init(&mut input);
            cursor.total += 5;
            *cursor.input += 4;
            println!("test \"{f} {n}\" {{");
            println!("    let storage: [u32; 1] = [{n}u32]");
            println!("    let cursor = {f}<u32>(mut storage)");
            println!("    cursor.total += 5u64");
            println!("    cursor.input[0] += 4u32");
            println!("    assert cursor.total == {}u64", cursor.total);
            println!("    assert storage[0] == {input}u32");
            println!("}}");
        }
    }
    for high in [false, true] {
        println!("test \"static {high}\" {{ assert sample({high}) == {}u32 }}", sample(high));
    }
}
"""

NEGATIVE = r"""
pub struct Pair<T> { pub a: T, pub b: T }
pub fn two_fields<T>(x: &mut Pair<T>) -> &mut T { &mut x.a }
pub fn changed<T>(x: &mut Holder<T>) -> &mut T { x.tag += 1; &mut x.data }
pub fn computed<T>(x: &mut T) -> Meter<'_, T> {
    Meter { input: x, total: std::process::id() as u64 }
}
pub fn touched<T>(x: &mut T) -> Meter<'_, T> {
    std::hint::black_box(0);
    Meter { input: x, total: 5 }
}
pub struct Guard { pub tag: u32 }
impl Drop for Guard { fn drop(&mut self) { self.tag += 1; } }
static GUARD: Guard = Guard { tag: 12 };
pub fn dropping() -> u32 { GUARD.tag }

#[derive(Copy, Clone)]
pub struct Noisy(pub u32);
impl std::fmt::Debug for Noisy {
    fn fmt(&self, _: &mut std::fmt::Formatter) -> std::fmt::Result { panic!() }
}
#[derive(Debug, Copy, Clone)]
pub struct Snapshot { pub payload: Option<Noisy> }
pub fn custom_debug(x: Snapshot) { panic!("unexpected {:?}", x) }
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class MutableCursorFields(unittest.TestCase):
    def translate(self, code):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"
        source = self.root / "sample.rs"
        source.write_text(code)
        subprocess.run([*CLI, source, self.port], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        report = json.loads((self.port / "translation.json").read_text())
        return {f["name"]: f["todo"] for f in report["functions"]}

    def compare_native(self, rust, count, step=None):
        source = self.root / "oracle.rs"
        source.write_text(rust)
        exe = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", source,
                        "-o", exe], check=True)
        text = subprocess.check_output([exe], text=True)
        if step:
            text = text.replace("STEP", step)
        (self.port / "oracle_test.blood").write_text(text)
        result = subprocess.run(["blood", "test", "--engine", "native"], cwd=self.port,
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn(f"passed={count} failed=0 skipped=0 refused=0", result.stdout)

    def test_native_rust_oracle(self):
        items = self.translate(SOURCE)
        self.assertFalse(any(items.values()), items)
        self.compare_native(SOURCE + ORACLE, 14)

    def test_reject_incompatible_storage_and_effects(self):
        items = self.translate(SOURCE + NEGATIVE)
        for name in ("two_fields", "changed", "computed", "touched", "dropping", "custom_debug"):
            self.assertTrue(items[name], items)

    def test_directional_chunks(self):
        items = self.translate(CHUNKS)
        self.assertFalse(any(items.values()), items)
        step, = [name for name in items if name.endswith("_next")]
        self.compare_native(CHUNKS + CHUNK_ORACLE, 8, step)

    def test_reject_skipped_chunks_and_extra_steps(self):
        items = self.translate(CHUNKS.replace("seq.next(),", "seq.nth(1),")
                               .replace("values.chunks_exact_mut(stride).rev()",
                                        "values[1..].chunks_exact_mut(stride).rev()"))
        self.assertTrue(items["rows"], items)
        step, = [name for name in items if name.endswith("_next")]
        self.assertTrue(items[step], items)


CHUNKS = r"""
use std::iter::Rev;
use std::slice::ChunksExactMut;
enum Direction<'a> {
    Up(Rev<ChunksExactMut<'a, u16>>),
    Down(ChunksExactMut<'a, u16>),
}
pub struct Lines<'a> { iter: Direction<'a> }
impl<'a> Iterator for Lines<'a> {
    type Item = &'a mut [u16];
    fn next(&mut self) -> Option<Self::Item> {
        match self.iter {
            Direction::Down(ref mut seq) => seq.next(),
            Direction::Up(ref mut seq) => seq.next(),
        }
    }
}
pub fn rows(values: &mut [u16], width: u32, reverse: bool) -> Lines<'_> {
    let stride = width as usize;
    if reverse {
        Lines { iter: Direction::Up(values.chunks_exact_mut(stride).rev()) }
    } else {
        Lines { iter: Direction::Down(values.chunks_exact_mut(stride)) }
    }
}
"""

CHUNK_ORACLE = r"""
fn main() {
    println!("namespace baport");
    for width in [1, 2, 3, 10] {
        for reverse in [false, true] {
            let mut input = [3u16, 5, 7, 11, 13, 17, 19];
            let mut lines = rows(&mut input, width, reverse);
            println!("test \"chunks {width} {reverse}\" {{");
            println!("    let storage: [u16; 7] = [3, 5, 7, 11, 13, 17, 19]");
            println!("    let cursor = rows(mut storage, {width}u32, {reverse})");
            for n in 0..9 {
                println!("    match STEP(mut cursor) {{");
                if let Some(line) = lines.next() {
                    println!("        .Some(row) => {{");
                    println!("            assert row.len() == {}u64", line.len());
                    println!("            assert row[0] == {}u16", line[0]);
                    println!("            row[0] += {n}u16");
                    println!("        }}, .None => {{ assert false }},");
                    line[0] += n;
                } else {
                    println!("        .Some(_) => {{ assert false }}, .None => (),");
                }
                println!("    }}");
            }
            for (i, value) in input.into_iter().enumerate() {
                println!("    assert storage[{i}] == {value}u16");
            }
            println!("}}");
        }
    }
}
"""
