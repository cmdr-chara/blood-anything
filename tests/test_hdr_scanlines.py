"""Differential checks for row windows and borrowed iterators in slice zips."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_mutable_exact_chunk_zip import CLI, TOOLCHAIN, installed


SOURCE = r"""
#[derive(Copy, Clone)]
pub struct Sample { pub value: u8, pub other: u8 }

pub fn rows(dst: &mut [u8], stride: usize, src: &[Sample], count: &mut usize) {
    let chunks = dst.chunks_exact_mut({ *count += 1; stride });
    for chunk in chunks {
        *count += 1;
        if *count == 3 { continue; }
        let pixels = chunk.as_chunks_mut::<2>().0.iter_mut();
        for (out, &sample) in pixels.zip(src.iter()) {
            out.copy_from_slice(&[sample.value, sample.other + *count as u8]);
        }
    }
}

pub struct Feed { pub index: usize, pub end: usize }

impl Iterator for Feed {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        if self.index == self.end { return None; }
        self.index += 1;
        Some(Sample { value: self.index as u8, other: self.index as u8 + 50 })
    }
}

impl ExactSizeIterator for Feed {
    fn len(&self) -> usize { self.end - self.index }
}

pub fn planes(mut source: impl ExactSizeIterator<Item = Sample>, rows: usize, stop: u8) -> usize {
    let mut value = source.len();
    if rows == 0 {
        for sample in source {
            value = value * 7 + sample.other as usize;
        }
    } else {
        let mut a = vec![0u8; 3];
        let mut b = vec![0u8; 2];
        let mut c = vec![0u8; 4];
        let mut d = vec![0u8; 3];
        for _ in 0..rows {
            for ((((x, y), z), w), sample) in a.iter_mut().zip(b.iter_mut())
                .zip(c.iter_mut()).zip(d.iter_mut()).zip(&mut source)
            {
                *x = sample.value;
                *y = sample.other;
                *z = sample.value + sample.other;
                *w = sample.other - sample.value;
                if sample.value == stop { break; }
            }
            value = value * 257 + a[1] as usize + b[0] as usize + c[1] as usize
                + d[0] as usize + source.len();
        }
    }
    value
}

fn hash_bytes(bytes: &[u8]) -> usize {
    let mut hash = 0usize;
    for &byte in bytes { hash = hash * 17 + byte as usize; }
    hash
}

pub fn run(end: usize, rows: usize, stop: u8) -> usize {
    let header = hash_bytes(format!("-Y {rows} +X {end}\n").as_bytes());
    header + planes(Feed { index: 0, end }, rows, stop)
}
"""

ORACLE = r"""
fn main() {
    for stride in [1, 2, 3, 5, 6, 12, 19, 20] {
        let mut data = [77u8; 19];
        let mut count = 0;
        rows(&mut data, stride, &[Sample { value: 4, other: 6 }, Sample { value: 9, other: 2 }], &mut count);
        println!("row {stride} {count} {data:?}");
    }
    for end in [0, 1, 3, 7, 9] {
        for n in [0, 1, 3] {
            for stop in [0, 1, 4] {
                println!("plane {end} {n} {stop} {}", run(end, n, stop));
            }
        }
    }
}
"""

NEGATIVE = r"""
pub fn deferred(buf: &mut [u8], mut width: usize) {
    let chunks = buf.chunks_exact_mut(width);
    width += 1;
    for row in chunks { row[0] = width as u8; }
}

pub fn not_copy(mut input: impl Iterator<Item = String>, out: &mut [u8]) {
    for (x, value) in out.iter_mut().zip(&mut input) { *x = value.len() as u8; }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class Scanlines(unittest.TestCase):
    def command(self, args, cwd):
        result = subprocess.run(args, cwd=cwd, text=True, capture_output=True)
        self.assertEqual(result.returncode, 0, (result.stdout + result.stderr)[-5000:])
        return result.stdout

    def test_immediate_array_cast(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text("""
[package]
name = "rowcast"
version = "0.1.0"
edition = "2024"

[dependencies]
bytemuck = "=1.25.2"
""")
            (root / "src/lib.rs").write_text(r"""
pub struct Channels([f32; 3]);

pub fn channels(value: f32, trace: &mut usize) -> Channels {
    *trace += 1;
    Channels([value, -0.0, *trace as f32])
}

pub fn paint(buf: &mut [u8], trace: &mut usize, input: &[f32]) {
    let chunks = buf.chunks_exact_mut(25);
    for chunk in chunks {
        let pixels = chunk.as_chunks_mut::<12>().0.iter_mut();
        for (dst, &value) in pixels.zip(input.iter()) {
            dst.copy_from_slice(bytemuck::cast_slice(&channels(value, trace).0));
        }
    }
}

pub fn regroup(input: &[u8; 4], buf: &mut [u16]) {
    buf.copy_from_slice(bytemuck::cast_slice(input));
}
""")
            port = root / "port"
            self.command([*CLI, root / "Cargo.toml", port], root)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"] if f["todo"]}
            self.assertEqual(set(todos), {"regroup"}, todos)
            (root / "src/main.rs").write_text(r"""
fn main() {
    let mut dst = [13u8; 55];
    let mut count = 0;
    rowcast::paint(&mut dst, &mut count, &[1.5, f32::from_bits(0x7fc00017), 3.25]);
    println!("namespace baport");
    println!("test \"immediate scalar array byte copy\" {{");
    println!("    let dst = [13u8; 55]");
    println!("    let count = 0u64");
    println!("    paint(mut dst, mut count, [1.5f32, f32.from_bits({}u32), 3.25f32])", 0x7fc00017u32);
    println!("    assert count == {count}u64");
    for (i, b) in dst.iter().enumerate() {
        println!("    assert dst[{i}u64] == {b}u8");
    }
    println!("}}");
}
""")
            native = self.command(["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], root)
            (port / "cast_test.blood").write_text(native)
            output = self.command(["blood", "test", "--engine", "native", "cast_test.blood"], port)
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

    def test_exact_windows_and_zip_resume(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "probe.rs"
            source.write_text(SOURCE + NEGATIVE)
            port = root / "port"
            self.command([*CLI, source, port], root)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"] if f["todo"]}
            self.assertEqual(set(todos), {"deferred", "not_copy"}, todos)
            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE)
            self.command(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", oracle], root)
            lines = ['namespace baport', 'test "exact rows and zip resumption" {']
            for row in self.command([root / "oracle"], root).splitlines():
                if row.startswith("row "):
                    _, stride, count, array = row.split(" ", 3)
                    lines.extend([
                        f"let dst{stride} = [77u8; 19]",
                        f"let count{stride} = 0u64",
                        f"rows(mut dst{stride}, {stride}u64, [Sample {{ value: 4, other: 6 }}, "
                        f"Sample {{ value: 9, other: 2 }}], mut count{stride})",
                        f"assert count{stride} == {count}u64",
                        f"assert dst{stride} == [{', '.join(f'{v}u8' for v in json.loads(array))}]",
                    ])
                else:
                    _, end, n, stop, value = row.split()
                    lines.append(f"assert run({end}u64, {n}u64, {stop}u8) == {value}u64")
            (port / "scanlines_test.blood").write_text("\n".join([*lines, "}"]))
            check = self.command(["blood", "check", "--json", "--all-errors"], port)
            self.assertEqual(json.loads(check)["diagnostics"], [])
            output = self.command(["blood", "test", "--engine", "native", "scanlines_test.blood"], port)
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
