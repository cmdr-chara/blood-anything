"""Debug borrowed exact chunks using the original Rust slice address."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed_option_payload import CLI, TOOLCHAIN, installed


SOURCE = r'''
use std::{fmt, slice::ChunksExactMut};

pub struct Parts<'a, T> { parts: ChunksExactMut<'a, T> }

pub fn split<T>(data: &mut [T], width: usize) -> Parts<'_, T> {
    Parts { parts: data.chunks_exact_mut(width) }
}

pub fn front<'a, T>(cursor: &mut Parts<'a, T>) -> Option<&'a mut [T]> {
    cursor.parts.next()
}
pub fn back<'a, T>(cursor: &mut Parts<'a, T>) -> Option<&'a mut [T]> {
    cursor.parts.next_back()
}

impl<T: fmt::Debug> fmt::Debug for Parts<'_, T> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("Parts").field("data", &self.parts).finish()
    }
}

pub struct Tagged<'a, T> { parts: Parts<'a, T>, tag: u16 }

impl<T: fmt::Debug> fmt::Debug for Tagged<'_, T> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("Tagged")
            .field("tag", &self.tag)
            .field("cursor", &self.parts)
            .finish()
    }
}

pub fn escape<'a, 'b>(cursor: &'b Parts<'a, u8>) -> &'b ChunksExactMut<'a, u8> {
    &cursor.parts
}
pub fn unbox(cursor: Parts<u8>) -> usize {
    let Parts { parts } = cursor;
    parts.len()
}
pub struct Recorder { pub called: bool }
impl Recorder {
    fn field(&mut self, _: &str, _: &dyn fmt::Debug) { self.called = true; }
}
pub fn shadow(cursor: &Parts<u8>, recorder: &mut Recorder) {
    recorder.field("data", &cursor.parts);
}
'''

ORACLE = r'''
fn main() {
    // All slices share the same base. Different widths and live lengths
    // change the pointer metadata, the front offset and the remainder.
    let mut values = [6u16, 2, 4, 9, 8, 3, 5];
    println!("{}|{}", values.as_ptr() as usize, std::any::type_name::<u16>());
    for (len, width) in [(7, 2), (7, 4), (7, 12), (6, 3), (0, 3), (7, 1)] {
        let mut tagged = Tagged { parts: split(&mut values[..len], width), tag: 43 };
        for step in 0..=len / width + 1 {
            println!("{len}|{width}|{step}|{:?}|{tagged:?}", tagged.parts);
            if step % 2 == 0 { front(&mut tagged.parts); } else { back(&mut tagged.parts); }
        }
    }
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class MutableChunkDebug(unittest.TestCase):
    def test_debug_borrows_cursor_and_tracks_both_ends(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            lib = root / "lib.rs"
            lib.write_text(SOURCE)
            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE)
            subprocess.run(["rustc", "+" + TOOLCHAIN, "--edition=2024", oracle, "-o", root / "oracle"], check=True)
            header, *rows = subprocess.check_output([root / "oracle"], text=True).splitlines()
            address, name = header.split("|")
            port = root / "port"
            subprocess.run([*CLI, lib, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f for f in report["functions"]}
            fmt, tagged = [f["name"] for f in report["functions"] if f["name"].endswith("_fmt_debug")]
            for item in (fmt, tagged, "front", "back", "split"):
                self.assertIsNone(items[item]["todo"], (item, items[item]))
                self.assertFalse(items[item]["needs"])
            self.assertIn(fmt, items[tagged]["calls"])
            for item in ("escape", "unbox", "shadow"):
                self.assertIsNotNone(items[item]["todo"], item)
            lines = [f"""namespace baport
impl BaRustSliceAddress for u16 {{
    fn address(data: [u16]) -> u64 {{ {address}u64 }}
}}
impl BaRustTypeName for u16 {{
    fn rust_type_name() -> str {{ {json.dumps(name)} }}
}}"""]
            for row in rows:
                length, width, step, inner, outer = row.split("|")
                if step == "0":
                    if len(lines) > 1:
                        lines.append("}")
                    lines.extend([
                        f'test "mutable chunks length {length} width {width}" {{',
                        '    let data: Vec<u16> = [6u16, 2, 4, 9, 8, 3, 5]',
                        f'    let c = split<u16>(mut data[..{length}u64], {width}u64)',
                        '    let t = Tagged<u16> { parts: c, tag: 43u16 }',
                    ])
                lines.append(f'    assert {fmt}<u16>(t.parts) == {json.dumps(inner)}')
                lines.append(f'    assert {tagged}<u16>(t) == {json.dumps(outer)}')
                op = "back" if int(step) % 2 else "front"
                lines.append(f'    match {op}<u16>(mut t.parts) {{ .None => {{}}, .Some(_) => {{}} }}')
            lines.append("}")
            (port / "behavior.blood").write_text("\n".join(lines))
            subprocess.run(["blood", "check", "--all-errors", "--db", root / "check"], cwd=port, check=True)
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native"],
                cwd=port, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=6 passed=6 failed=0 skipped=0 refused=0", native.stdout)
