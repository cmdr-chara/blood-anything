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
use std::slice::{ChunksExactMut, IterMut};

pub fn bounds<T>(c: &IterMut<T>) -> (usize, (usize, Option<usize>)) {
    (c.len(), c.size_hint())
}

pub fn byte_bounds(c: &IterMut<u8>) -> (usize, (usize, Option<usize>)) {
    bounds(c)
}

pub fn tag<'a, T>(c: &mut IterMut<'a, T>, mark: u32) -> Option<(u32, &'a mut T)> {
    c.next().map(|item| (mark, item))
}

pub fn tag_back<'a, T>(c: &mut IterMut<'a, T>, mark: u32) -> Option<(&'a mut T, u32)> {
    c.next_back().map(|item| (item, mark))
}

pub fn tag_byte<'a>(c: &mut IterMut<'a, u8>, mark: u32) -> Option<(u32, &'a mut u8)> {
    tag(c, mark)
}

pub fn tag_last<'a>(c: &mut IterMut<'a, u8>, mark: u32) -> Option<(&'a mut u8, u32)> {
    tag_back(c, mark)
}

pub fn other_item<'a>(c: &mut IterMut<'a, u8>, other: &'a mut u8, mark: u32)
    -> Option<(u32, &'a mut u8)> {
    c.next().map(|_| (mark, other))
}

pub fn callback_write<'a>(c: &mut IterMut<'a, u8>, mark: u32) -> Option<(u32, &'a mut u8)> {
    c.next().map(|item| { *item += 1; (mark, item) })
}

pub fn escape_item<'a, T>(c: &mut IterMut<'a, T>) -> Option<&'a mut T> {
    let first = c.next();
    let _ = c.next_back();
    first
}

pub fn observe<T>(c: &ChunksExactMut<T>) -> (usize, (usize, Option<usize>)) {
    (c.len(), c.size_hint())
}

pub fn observe_byte(c: &ChunksExactMut<u8>) -> (usize, (usize, Option<usize>)) {
    observe(c)
}

pub fn take_front<'a, T>(c: &mut ChunksExactMut<'a, T>) -> Option<&'a mut [T]> {
    c.next()
}

pub fn take_byte<'a>(c: &mut ChunksExactMut<'a, u8>) -> Option<&'a mut [u8]> {
    take_front(c)
}

pub fn take_back<'a, T>(c: &mut ChunksExactMut<'a, T>) -> Option<&'a mut [T]> {
    c.next_back()
}

pub fn last_byte<'a>(c: &mut ChunksExactMut<'a, u8>) -> Option<&'a mut [u8]> {
    take_back(c)
}

pub fn overlap<'a>(c: &mut ChunksExactMut<'a, u8>) -> Option<&'a mut [u8]> {
    let first = c.next();
    let _ = c.next();
    first
}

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
    println!("fn baCursor(mut owner: [u8], width: u64) -> Ext_std__slice__ChunksExactMut<u8> from {{ owner }} {{ Ext_std__slice__ChunksExactMut<u8> {{ data: owner, width: width, front: 0 }} }}");
    println!("fn cursor<T>(mut raw: [T]) -> ([T], (u64,u64)) from {{ raw }} {{ (raw, (0u64, raw.len())) }}");
    println!("test \u{22}mutable chunk pass\u{22} {{");
    for (i, (front, back)) in [
        ("tag<u8>", "tag_back<u8>"),
        ("tag__u8", "tag_back__u8"),
        ("tag_byte", "tag_last"),
    ].into_iter().enumerate() {
        let mut data = [19u8, 5, 9, 14, 12];
        println!("    let raw{i}x: Vec<u8> = [{}]", u8s(&data));
        println!("    let it{i} = cursor<u8>(mut raw{i}x[..])");
        let mut it = data.iter_mut();
        for step in 0..7 {
            let mark = step + 41;
            let (name, pattern, result) = if step % 2 == 0 {
                (front, "(tagged, item)", tag_byte(&mut it, mark))
            } else {
                (back, "(item, tagged)", tag_last(&mut it, mark).map(|(p,n)| (n,p)))
            };
            println!("    match {name}(mut it{i}, {mark}u32) {{");
            if let Some((tag, p)) = result {
                println!("        .Some({pattern}) => {{");
                println!("            assert tagged == {tag}u32");
                if i == 0 {
                    println!("            assert item.1 < item.0.len() && item.0[item.1] == {p}u8");
                } else {
                    println!("            assert item.len() == 1u64 && item[0] == {p}u8");
                }
                println!("        }}, .None => {{ assert false }},");
            } else {
                println!("        .Some(_) => {{ assert false }}, .None => (),");
            }
            println!("    }}");
            println!("    assert bounds<u8>(it{i}).0 == {}u64", it.len());
        }
        for (j, byte) in data.into_iter().enumerate() {
            println!("    assert raw{i}x[{j}] == {byte}u8");
        }
    }
    let initial: Vec<u8> = (0u8..15).map(|x| x * 3 + 1).collect();
    let mut data = initial.clone();
    let mut remaining = data.iter_mut();
    println!("    let storage: Vec<u8> = [{}]", u8s(&initial));
    let (mut start, mut end) = (0, initial.len());
    for i in 0..=initial.len()+1 {
        let (len, (low, high)) = byte_bounds(&remaining);
        let high = high.unwrap();
        println!("    let cursor{i} = (storage[..], ({start}u64, {end}u64))");
        for call in ["bounds<u8>", "bounds__u8", "byte_bounds"] {
            println!("    assert {call}(cursor{i}) == ({len}u64, ({low}u64, Option<u64>.Some({high}u64)))");
        }
        if i % 2 == 0 {
            start += usize::from(remaining.next().is_some());
        } else {
            end -= usize::from(remaining.next_back().is_some());
        }
    }
    for (i, (forward, reverse)) in [
        ("take_front<u8>", "take_back<u8>"),
        ("take_front__u8", "take_back__u8"),
        ("take_byte", "last_byte"),
    ].into_iter().enumerate() {
        let mut data = initial.clone();
        let mut cursor = data.chunks_exact_mut(4);
        println!("    let owner{i}: Vec<u8> = [{}]", u8s(&initial));
        println!("    let t{i} = baCursor(mut owner{i}[..], 4u64)");
        for step in 0..5 {
            let (call, next) = if step % 2 == 0 {
                (reverse, last_byte(&mut cursor))
            } else {
                (forward, take_byte(&mut cursor))
            };
            println!("    match {call}(mut t{i}) {{");
            if let Some(row) = next {
                println!("        .Some(s) => {{");
                println!("            assert s.len() == {}u64", row.len());
                for (j, value) in row.iter_mut().enumerate() {
                    println!("            assert s[{j}] == {value}u8");
                }
                println!("        }}, .None => {{ assert false }},");
            } else {
                println!("        .Some(_) => {{ assert false }}, .None => (),");
            }
            println!("    }}");
            println!("    assert observe_byte(t{i}).0 == {}u64", cursor.len());
        }
        let ok = paint(&mut cursor, &[99]);
        println!("    assert paint(mut t{i}, [99u8]) == {ok}");
        for (j, value) in data.iter().enumerate() {
            println!("    assert t{i}.data[{j}] == {value}u8");
        }
    }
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
        println!("    let c{i} = baCursor(mut raw{i}[..], {width}u64)");
        for (step, (name, input)) in [
            ("paint", vec![]), ("forward", vec![11]), ("repaint", vec![5, 6, 7]),
            ("paint", vec![1, 2, 3, 4]), ("repaint", vec![8]),
        ].into_iter().enumerate() {
            let ok = repaint(&mut cursor, &input);
            let remaining = cursor.len();
            println!("    let ids{i}x{step}: Vec<u8> = [{}]", u8s(&input));
            println!("    assert {name}(mut c{i}, ids{i}x{step}) == {ok}");
            println!("    assert c{i}.front == {}u64", total - remaining);
            let (n, (low, high)) = observe_byte(&cursor);
            let high = high.unwrap();
            for call in ["observe<u8>", "observe__u8", "observe_byte"] {
                println!("    assert {call}(c{i}) == ({n}u64, ({low}u64, Option<u64>.Some({high}u64)))");
            }
        }
        for (index, value) in data.iter().enumerate() {
            println!("    assert c{i}.data[{index}] == {value}u8");
        }
    }
    println!("}}");
}
'''

CONSTRUCTORS = r'''
pub struct Batches<'a, T> {
    parts: ChunksExactMut<'a, T>,
}

pub fn split<T>(width: usize, values: &mut [T]) -> Batches<'_, T> {
    Batches { parts: values.chunks_exact_mut(width) }
}

pub fn split_bytes(width: usize, values: &mut [u8]) -> Batches<'_, u8> {
    split(width, values)
}

pub fn count<T>(c: &Batches<T>) -> usize { c.parts.len() }
pub fn end<'a, T>(c: &mut Batches<'a, T>) -> Option<&'a mut [T]> { c.parts.next_back() }
pub fn start<'a, T>(c: &mut Batches<'a, T>) -> Option<&'a mut [T]> { c.parts.next() }

impl<'a, T> Iterator for Batches<'a, T> {
    type Item = &'a mut [T];
    fn next(&mut self) -> Option<Self::Item> { self.parts.next() }
}

pub struct Segment<'a, T> {
    cells: IterMut<'a, T>,
    batch: u32,
}

pub fn number<'a, T>(c: &mut Batches<'a, T>, id: u32) -> Option<(Segment<'a, T>, u32)> {
    c.next().map(|s| (Segment { cells: s.iter_mut(), batch: id }, id))
}

pub fn number_bytes<'a>(c: &mut Batches<'a, u8>, id: u32) -> Option<(Segment<'a, u8>, u32)> {
    number(c, id)
}

pub fn wrong_source<'a>(c: &mut Batches<'a, u8>, other: &'a mut [u8], id: u32)
    -> Option<(Segment<'a, u8>, u32)> {
    c.next().map(|_| (Segment { cells: other.iter_mut(), batch: id }, id))
}

pub fn modified_chunk<'a>(c: &mut Batches<'a, u8>, id: u32) -> Option<(Segment<'a, u8>, u32)> {
    c.next().map(|s| {
        s[0] += 1;
        (Segment { cells: s.iter_mut(), batch: id }, id)
    })
}

pub fn detached(c: &mut Batches<u8>) -> bool { paint(&mut c.parts, &[1]) }
pub fn unpack(c: Batches<u8>) -> usize {
    let Batches { parts } = c;
    parts.len()
}

pub fn switched<'a, T>(mut a: &'a mut [T], b: &'a mut [T], flag: bool) -> Batches<'a, T> {
    if flag { a = b; }
    Batches { parts: a.chunks_exact_mut(2) }
}
'''

LIVE_ORACLE = r'''
fn main() {
    println!("namespace baport");
    println!("test \"live exact chunks\" {{");
    for (i, call) in ["number<u8>", "number__u8", "number_bytes"].into_iter().enumerate() {
        let mut data = [7u8, 4, 1, 12, 8];
        let mut cursor = split_bytes(2, &mut data);
        println!("    let raw{i}: Vec<u8> = [7u8,4u8,1u8,12u8,8u8]");
        println!("    let cursor{i} = split__u8(2u64, mut raw{i}[..])");
        for id in 10..14 {
            println!("    match {call}(mut cursor{i}, {id}u32) {{");
            if let Some((mut segment, tag)) = number_bytes(&mut cursor, id) {
                println!("        .None => {{ assert false }}, .Some((part, label)) => {{");
                println!("            assert label == {tag}u32 && part.batch == {}u32", segment.batch);
                let (item, mark) = tag_last(&mut segment.cells, tag).unwrap();
                println!("            match tag_last(mut part.cells, {tag}u32) {{");
                println!("                .None => {{ assert false }}, .Some((cell, mark)) => {{");
                println!("                    assert mark == {mark}u32 && cell[0] == {item}u8");
                println!("                }} }}");
                println!("        }}");
            } else {
                println!("        .None => {{}}, .Some(_) => {{ assert false }}");
            }
            println!("    }}");
        }
        for (j, value) in data.into_iter().enumerate() {
            println!("    assert raw{i}[{j}] == {value}u8");
        }
    }
    let mut serial = 0;
    for call in ["split<u8>", "split__u8", "split_bytes"] {
        for width in [2, 3, 4, 11] {
            let mut data = [3u8, 2, 4, 8, 9, 6, 1, 7, 5];
            let i = serial;
            serial += 1;
            println!("    let v{i}: Vec<u8> = [3u8,2u8,4u8,8u8,9u8,6u8,1u8,7u8,5u8]");
            println!("    let c{i} = {call}({width}u64, mut v{i}[..])");
            let mut c = split_bytes(width, &mut data);
            println!("    assert count<u8>(c{i}) == {}u64", count(&c));
            for (name, index) in [("start", 0), ("end", 1)] {
                let next = if index == 0 { start(&mut c) } else { end(&mut c) };
                if let Some(row) = next {
                    println!("    match {name}<u8>(mut c{i}) {{ .Some(row) => {{ assert row.0[row.1.0 + {index}u64] == {}u8 }}, .None => {{ assert false }} }}", row[index]);
                } else {
                    println!("    assert match {name}<u8>(mut c{i}) {{ .Some(_) => false, .None => true }}");
                }
            }
            println!("    assert count<u8>(c{i}) == {}u64", count(&c));
            for (j, value) in data.into_iter().enumerate() {
                println!("    assert v{i}[{j}] == {value}u8");
            }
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
        self.check_chunks(LIB, ORACLE)

    def test_live_chunks_match_rust(self):
        items = self.check_chunks(LIB + CONSTRUCTORS, LIVE_ORACLE)
        self.assertTrue(items["switched"]["todo"])
        self.assertTrue(items["wrong_source"]["todo"])
        self.assertTrue(items["modified_chunk"]["todo"])
        for name in ("detached", "unpack"):
            self.assertEqual(items[name]["todo"], "detached mutable chunk field")
        self.check_chunks(LIB + CONSTRUCTORS, ORACLE)

    def check_chunks(self, source, oracle_source):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(MANIFEST)
            (root / "src/lib.rs").write_text(source)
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
            self.assertTrue(items["overlap"]["todo"])
            self.assertTrue(items["escape_item"]["todo"])
            self.assertTrue(items["other_item"]["todo"])
            self.assertTrue(items["callback_write"]["todo"])

            (root / "oracle.rs").write_text(source + oracle_source)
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
            return items


if __name__ == "__main__":
    unittest.main()
