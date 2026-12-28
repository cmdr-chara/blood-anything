"""Differential tests for fixed-array mutable chunk ranges."""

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
pub fn arena3(image: &[u8], row_buffer: &mut [u8], source_y: usize, width: usize, height: usize, kernel_width: usize) {
    assert_eq!(image.len(), 3 * width * height);
    let image = image.as_chunks::<3>().0;
    let pad_w = (kernel_width / 2).max(1);
    let arena_width = width + pad_w * 2;
    assert_eq!(row_buffer.len(), arena_width * 3);
    let row_buffer = row_buffer.as_chunks_mut::<3>().0;
    let source_row = &image[source_y * width..][..width];
    row_buffer[pad_w..(pad_w + width)].copy_from_slice(source_row);
    row_buffer[..pad_w].fill(*source_row.first().unwrap());
    row_buffer[width + pad_w..].fill(*source_row.last().unwrap());
}

pub fn arena3_caller(image: &[u8], row_buffer: &mut [u8]) {
    arena3(image, row_buffer, 1, 3, 3, 3);
}

pub fn tail_fill2(image: &[u16], row_buffer: &mut [u16], width: usize) {
    let image = image.as_chunks::<2>().0;
    let row_buffer = row_buffer.as_chunks_mut::<2>().0;
    let source_row = &image[..width];
    row_buffer[1..(1 + width)].copy_from_slice(source_row);
    row_buffer[..1].fill(*source_row.first().unwrap());
    row_buffer[width + 1..].fill(*source_row.last().unwrap());
}

pub fn fill_then_iter(row_buffer: &mut [u8]) {
    let chunks = row_buffer.as_chunks_mut::<2>().0;
    chunks[..1].fill([1u8, 2]);
    for chunk in chunks.iter_mut() {
        chunk[0] += 1;
    }
}


pub fn explicit_full_source(dst: &mut [u8], src: &[[u8; 2]]) {
    let dst = dst.as_chunks_mut::<2>().0;
    dst[..].copy_from_slice(&src[..]);
}

pub struct Sneaky {
    data: Vec<[u8; 2]>,
}

impl std::ops::Index<std::ops::RangeFull> for Sneaky {
    type Output = [[u8; 2]];

    fn index(&self, index: std::ops::RangeFull) -> &Self::Output {
        let _ = index;
        &self.data[1..]
    }
}

pub fn overloaded_source_negative(dst: &mut [u8], owner: &Sneaky) {
    let dst = dst.as_chunks_mut::<2>().0;
    dst[..].copy_from_slice(&owner[..]);
}

pub fn overloaded_standard_negative(dst: &mut [[u8; 2]], owner: &Sneaky) {
    dst.copy_from_slice(&owner[..]);
}

pub fn wide_negative(image: &[u128], row_buffer: &mut [u128], width: usize) {
    let image = image.as_chunks::<2>().0;
    let row_buffer = row_buffer.as_chunks_mut::<2>().0;
    let source_row = &image[..width];
    row_buffer[1..(1 + width)].copy_from_slice(source_row);
}
'''

ORACLE = r'''
fn u8s(values: &[u8]) -> String {
    values.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}
fn u16s(values: &[u16]) -> String {
    values.iter().map(|value| format!("{value}u16")).collect::<Vec<_>>().join(", ")
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}fixed array chunk ranges\u{22} {{");
    let image: Vec<u8> = (0u8..27).map(|x| x * 7 + 3).collect();
    for (case, source_y, width, height, kernel_width) in [
        (0usize, 0usize, 3usize, 3usize, 3usize),
        (1, 1, 3, 3, 5),
        (2, 2, 3, 3, 1),
    ] {
        let pad = (kernel_width / 2).max(1);
        let len = (width + pad * 2) * 3;
        let mut actual = vec![250u8; len];
        arena3(&image, &mut actual, source_y, width, height, kernel_width);
        println!("    let image{case}: Vec<u8> = [{}]", u8s(&image));
        println!("    let row{case}: Vec<u8> = [{}]", u8s(&vec![250u8; len]));
        println!("    arena3(image{case}, mut row{case}[..], {source_y}u64, {width}u64, {height}u64, {kernel_width}u64)");
        for (index, value) in actual.iter().enumerate() {
            println!("    assert row{case}[{index}] == {value}u8");
        }
    }
    let caller_image: Vec<u8> = (0u8..27).map(|x| x * 5 + 1).collect();
    let mut caller = vec![240u8; 15];
    arena3_caller(&caller_image, &mut caller);
    println!("    let callerimage: Vec<u8> = [{}]", u8s(&caller_image));
    println!("    let callerrow: Vec<u8> = [{}]", u8s(&vec![240u8; 15]));
    println!("    arena3_caller(callerimage, mut callerrow[..])");
    for (index, value) in caller.iter().enumerate() {
        println!("    assert callerrow[{index}] == {value}u8");
    }

    let image16: Vec<u16> = (0u16..8).map(|x| x * 101 + 7).collect();
    let mut actual16 = vec![999u16; 15];
    tail_fill2(&image16, &mut actual16, 3);
    println!("    let image16: Vec<u16> = [{}]", u16s(&image16));
    println!("    let row16: Vec<u16> = [{}]", u16s(&vec![999u16; 15]));
    println!("    tail_fill2(image16, mut row16[..], 3u64)");
    for (index, value) in actual16.iter().enumerate() {
        println!("    assert row16[{index}] == {value}u16");
    }
    let explicit_src: Vec<[u8; 2]> = vec![[4u8, 5], [6, 7]];
    let mut explicit_dst = vec![0u8; 4];
    explicit_full_source(&mut explicit_dst, &explicit_src);
    println!("    let explicitsrc: Vec<[u8; 2]> = [[4u8, 5u8], [6u8, 7u8]]");
    println!("    let explicitdst: Vec<u8> = [0u8, 0u8, 0u8, 0u8]");
    println!("    explicit_full_source(mut explicitdst[..], explicitsrc)");
    for (index, value) in explicit_dst.iter().enumerate() {
        println!("    assert explicitdst[{index}] == {value}u8");
    }

    let mut mixed = vec![9u8; 8];
    fill_then_iter(&mut mixed);
    println!("    let mixedrow: Vec<u8> = [{}]", u8s(&vec![9u8; 8]));
    println!("    fill_then_iter(mut mixedrow[..])");
    for (index, value) in mixed.iter().enumerate() {
        println!("    assert mixedrow[{index}] == {value}u8");
    }
    println!("}}");
}
'''

MANIFEST = '''[package]
name = "fixed-array-chunk-ranges"
version = "0.1.0"
edition = "2021"
[workspace]
'''


def installed():
    return shutil.which("rustc") and shutil.which("blood")


@unittest.skipUnless(installed(), "requires rustc and Blood")
class FixedArrayChunkRanges(unittest.TestCase):
    def test_chunk_ranges_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(MANIFEST)
            (root / "src/lib.rs").write_text(LIB)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, root / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "arena3",
                "arena3_caller",
                "tail_fill2",
                "fill_then_iter",
                "explicit_full_source",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertEqual(items["wide_negative"]["todo"], "method core::slice::<impl [T]>::as_chunks")
            for name in ["overloaded_source_negative", "overloaded_standard_negative"]:
                self.assertEqual(
                    items[name]["todo"],
                    "copy_from_slice overloaded source",
                    name,
                )

            (root / "oracle.rs").write_text(LIB + ORACLE)
            subprocess.run(["rustc", "--edition=2021", "oracle.rs"], cwd=root, check=True)
            oracle = subprocess.run(
                [root / "oracle"], cwd=root, check=True, capture_output=True, text=True
            )
            (port / "chunk_range_test.blood").write_text(oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "chunk_range_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
