"""Compare byte-slice cursor positions and in-place EXIF edits with Rust."""

from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import IMAGE, installed as image_installed
from test_key_table import native, translate
from test_typed import TOOLCHAIN, installed


CURSORS = """
use std::io::{Cursor, Read};
use byteorder_lite::{BigEndian, ByteOrder, ReadBytesExt, WriteBytesExt};

pub fn read_at(bytes: &[u8], n: u64) -> ([u8; 2], bool, u64) {
    let mut c = Cursor::new(bytes);
    c.set_position(n);
    let mut out = [91; 2];
    let ok = c.read_exact(&mut out).is_ok();
    (out, ok, c.position())
}
pub fn empty_at(bytes: &[u8], n: u64) -> (bool, u64) {
    let mut c = Cursor::new(bytes);
    c.set_position(n);
    let mut out = [0; 0];
    let ok = c.read_exact(&mut out).is_ok();
    (ok, c.position())
}
pub fn word<B: ByteOrder>(bytes: &[u8]) -> Option<u32> {
    let mut c = Cursor::new(bytes);
    c.read_u32::<B>().ok()
}
pub fn write_at(bytes: &mut [u8], n: u64) -> (bool, u64) {
    let mut c = Cursor::new(bytes);
    c.set_position(n);
    let ok = c.write_u16::<BigEndian>(0x1234).is_ok();
    (ok, c.position())
}

pub fn rebind<'a>(a: &'a mut [u8], b: &'a mut [u8]) -> bool {
    let mut c = Cursor::new(a);
    c.set_position(1);
    c = Cursor::new(b);
    c.write_u8(42).is_ok()
}
pub fn escape(bytes: &mut [u8]) -> Cursor<&mut [u8]> {
    let mut c = Cursor::new(bytes);
    c.set_position(1);
    c
}
pub fn capture(bytes: &mut [u8]) -> bool {
    let mut c = Cursor::new(bytes);
    c.set_position(1);
    (|| c.write_u8(0).is_ok())()
}
"""

CURSOR_ORACLE = r"""
use cursor_oracle::{empty_at, read_at, word, write_at};
use byteorder_lite::{BigEndian, LittleEndian};

fn main() {
    let buf = [0x80, 2, 3, 0xff];
    println!(r#"impl BaByteOrder for u8 {{ fn little() -> bool {{ true }} }}
impl BaByteOrder for u16 {{ fn little() -> bool {{ false }} }}
test "generic byte orders" {{
    let data: [u8; 4] = {buf:?}
    assert word<u8>(data[..]) == .Some({}u32)
    assert word<u16>(data[..]) == .Some({}u32)
}}"#, word::<LittleEndian>(&buf).unwrap(), word::<BigEndian>(&buf).unwrap());
    for pos in [0, 1, 2, 3, 7, u64::MAX] {
        let mut data = [2, 3, 4];
        let (bytes, read, next) = read_at(&data, pos);
        let (empty, unchanged) = empty_at(&data, pos);
        let (written, end) = write_at(&mut data, pos);
        println!(r#"test "cursor at {pos}" {{
    let data: [u8; 3] = [2, 3, 4]
    let r = read_at(data[..], {pos}u64)
    assert r.0 == {bytes:?} && r.1 == {read} && r.2 == {next}u64
    let e = empty_at(data[..], {pos}u64)
    assert e.0 == {empty} && e.1 == {unchanged}u64
    let w = write_at(mut data[..], {pos}u64)
    assert data == {data:?} && w.0 == {written} && w.1 == {end}u64
}}"#);
    }
}
"""

EXIF_ORACLE = r"""
use image::metadata::Orientation;

fn main() {
    let mut index = 0;
    let mut check = |mut chunk: Vec<u8>| {
        let orig = chunk.clone();
        let before = Orientation::from_exif_chunk(&chunk).map_or(0, Orientation::to_exif);
        let removed = Orientation::remove_from_exif_chunk(&mut chunk).map_or(0, Orientation::to_exif);
        let after = Orientation::from_exif_chunk(&chunk).map_or(0, Orientation::to_exif);
        println!(r#"test "exif {index}" {{
    let data: Vec<u8> = {orig:?}
    assert code(metadata__Orientation_from_exif_chunk(data[..])) == {before}u8
    assert code(metadata__Orientation_remove_from_exif_chunk(mut data[..])) == {removed}u8
    let expected: Vec<u8> = {chunk:?}
    assert data == expected
    assert code(metadata__Orientation_from_exif_chunk(data[..])) == {after}u8
}}"#);
        index += 1;
    };
    for little in [true, false] {
        let short = |n: u16| if little { n.to_le_bytes() } else { n.to_be_bytes() };
        let long = |n: u32| if little { n.to_le_bytes() } else { n.to_be_bytes() };
        let header = if little { *b"II*\0" } else { *b"MM\0*" };
        let entry = |tag, format, count, value| {
            [short(tag).as_slice(), &short(format), &long(count), &short(value), &[37, 99]].concat()
        };
        let chunk = |value| {
            [header.as_slice(), &long(8), &short(1), &entry(0x112, 3, 1, value), &[45, 98]].concat()
        };
        for value in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 255, 256, 65535] {
            check(chunk(value));
        }
        let whole = chunk(6);
        for n in 0..22 {
            check(whole[..n].to_vec());
        }
        for (start, bytes) in [
            (0, vec![1, 2, 3, 4]), (4, long(u32::MAX).to_vec()), (8, short(0).to_vec()),
            (10, short(1).to_vec()), (12, short(1).to_vec()), (14, long(2).to_vec()),
        ] {
            let mut bad = whole.clone();
            bad[start..start + bytes.len()].copy_from_slice(&bytes);
            check(bad);
        }
        check([header.as_slice(), &long(11), &[6, 1, 0], &short(2),
               &entry(1, 3, 1, 7), &entry(0x112, 3, 1, 8)].concat());
    }
}
"""


def oracle(root, source, deps):
    (root / "src").mkdir(exist_ok=True)
    (root / "Cargo.toml").write_text(f"""[package]
name = "cursor_oracle"
version = "0.1.0"
edition = "2024"

[dependencies]
{deps}
""")
    (root / "src/main.rs").write_text(source)
    return subprocess.check_output(
        ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], cwd=root, text=True,
    )


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class CursorTests(unittest.TestCase):
    def test_short_io_and_observed_cursor_positions(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "src/lib.rs").write_text(CURSORS)
            cases = oracle(root, CURSOR_ORACLE, 'byteorder-lite = "=0.1.0"')
            out = root / "port"
            report = translate(root / "Cargo.toml", out)
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("rebind", "escape", "capture"):
                self.assertTrue(todos[name], name)
            for name in ("read_at", "write_at", "empty_at", "word"):
                self.assertIsNone(todos[name], name)
            native(self, out, cases, 7)

    @unittest.skipUnless(image_installed(), "requires the pinned image checkout")
    def test_exif_orientation_and_every_output_byte(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cases = oracle(root, EXIF_ORACLE, f'image = {{ path = "{IMAGE}", default-features = false }}')
            out = root / "port"
            report = translate(IMAGE / "Cargo.toml", out)
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("from_exif_chunk", "remove_from_exif_chunk", "from_exif_chunk_inner",
                         "locate_orientation_entry"):
                self.assertIsNone(todos["metadata__Orientation_" + name], name)
            helper = """
fn code(value: Option<Orientation>) -> u8 {
    match value { .Some(o) => metadata__Orientation_to_exif(o), .None => 0u8 }
}
"""
            native(self, out, helper + cases, 84)
