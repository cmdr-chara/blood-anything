"""Passing exact mutable chunks as mutable slice arguments."""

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
use std::slice::ChunksExactMut;

pub fn paint(cursor: &mut ChunksExactMut<u8>, values: &[u8]) -> bool {
    for &value in values {
        if let Some(chunk) = cursor.next() {
            chunk[0] = value;
            chunk[1] = value + 1;
        } else {
            return false;
        }
    }
    true
}

pub fn forward(cursor: &mut ChunksExactMut<u8>, values: &[u8]) -> bool {
    paint(cursor, values)
}

pub fn repaint(cursor: &mut ChunksExactMut<u8>, values: &[u8]) -> bool {
    forward(cursor, values)
}

pub fn replace<'a>(cursor: &mut ChunksExactMut<'a, u8>, other: &mut ChunksExactMut<'a, u8>) {
    if let Some(chunk) = cursor.next() {
        std::mem::swap(cursor, other);
        chunk[0] = 7;
    }
}

pub fn escape<'a>(cursor: &mut ChunksExactMut<'a, u8>) -> Option<&'a mut [u8]> {
    if let Some(chunk) = cursor.next() { Some(chunk) } else { None }
}

fn bump_edges(chunk: &mut [u8]) {
    chunk[0] += 1;
    chunk[chunk.len() - 1] += 2;
}

fn total(chunk: &[u8]) -> usize {
    chunk.len()
}

pub fn pass_chunks(values: &mut [u8], width: usize) {
    for chunk in values.chunks_exact_mut(width) {
        bump_edges(chunk);
    }
}

pub fn pass_reborrow_then_write(values: &mut [u8], width: usize) {
    for chunk in values.chunks_exact_mut(width) {
        bump_edges(&mut *chunk);
        chunk[1] += 4;
    }
}

pub fn pass_shared(values: &mut [u8], width: usize) -> usize {
    let mut total_len = 0;
    for chunk in values.chunks_exact_mut(width) {
        total_len += total(chunk);
    }
    total_len
}

pub fn pass_enumerate(values: &mut [u8], width: usize) {
    for (index, chunk) in values.chunks_exact_mut(width).enumerate() {
        bump_edges(chunk);
        chunk[0] += index as u8;
    }
}
'''

ORACLE = r'''
fn u8s(values: &[u8]) -> String {
    values.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}
fn emit(case: usize, initial: &[u8], width: usize, actual: &[u8], call: &str) {
    println!("    let values{case}: Vec<u8> = [{}]", u8s(initial));
    println!("    {call}");
    for (index, value) in actual.iter().enumerate() {
        println!("    assert values{case}[{index}] == {value}u8");
    }
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}mutable chunk pass\u{22} {{");
    let initial: Vec<u8> = (0u8..15).map(|x| x * 3 + 1).collect();
    for (case, width) in [(0usize, 3usize), (1, 4)] {
        let mut actual = initial.clone();
        pass_chunks(&mut actual, width);
        emit(case, &initial, width, &actual, &format!("pass_chunks(mut values{case}[..], {width}u64)"));
    }
    let mut actual = initial.clone();
    pass_reborrow_then_write(&mut actual, 3);
    emit(2, &initial, 3, &actual, "pass_reborrow_then_write(mut values2[..], 3u64)");
    let mut actual = initial.clone();
    pass_enumerate(&mut actual, 3);
    emit(3, &initial, 3, &actual, "pass_enumerate(mut values3[..], 3u64)");
    let mut actual = initial.clone();
    let len = pass_shared(&mut actual, 4);
    println!("    let values4: Vec<u8> = [{}]", u8s(&initial));
    println!("    let sharedlen = pass_shared(mut values4[..], 4u64)");
    println!("    assert sharedlen == {len}u64");
    for (i, width) in [2, 3, 4, 8].into_iter().enumerate() {
        let mut data = initial.clone();
        let mut cursor = data.chunks_exact_mut(width);
        let total = cursor.len();
        println!("    let raw{i}: Vec<u8> = [{}]", u8s(&initial));
        println!("    let c{i} = Ext_std__slice__ChunksExactMut<u8> {{ data: raw{i}, width: {width}, front: 0 }}");
        for (step, (name, input)) in [
            ("paint", vec![]), ("forward", vec![11]), ("repaint", vec![5, 6, 7]),
            ("paint", vec![1, 2, 3, 4]), ("repaint", vec![8]),
        ].into_iter().enumerate() {
            let ok = repaint(&mut cursor, &input);
            let remaining = cursor.len();
            println!("    let ids{i}x{step}: Vec<u8> = [{}]", u8s(&input));
            println!("    assert {name}(mut c{i}, ids{i}x{step}) == {ok}");
            println!("    assert c{i}.front == {}u64", total - remaining);
        }
        for (index, value) in data.iter().enumerate() {
            println!("    assert c{i}.data[{index}] == {value}u8");
        }
    }
    println!("}}");
}
'''

MANIFEST = '''[package]
name = "mutable-chunk-pass"
version = "0.1.0"
edition = "2021"
[workspace]
'''


def installed():
    return shutil.which("rustc") and shutil.which("blood")


@unittest.skipUnless(installed(), "requires rustc and Blood")
class MutableExactChunkPass(unittest.TestCase):
    def test_chunk_arguments_match_rust(self):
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
                "pass_chunks",
                "pass_reborrow_then_write",
                "pass_shared",
                "pass_enumerate",
                "paint",
                "forward",
                "repaint",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertIn("cursor overlap", items["replace"]["todo"])
            self.assertTrue(items["escape"]["todo"])

            (root / "oracle.rs").write_text(LIB + ORACLE)
            subprocess.run(["rustc", "--edition=2021", "oracle.rs"], cwd=root, check=True)
            oracle = subprocess.run(
                [root / "oracle"], cwd=root, check=True, capture_output=True, text=True
            )
            (port / "chunk_pass_test.blood").write_text(oracle.stdout)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "chunk_pass_test.blood", "--engine", "native", "--db", root / "native.db"],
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
