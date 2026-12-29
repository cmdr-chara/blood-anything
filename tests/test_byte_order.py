import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
use byteorder_lite::{ReadBytesExt, WriteBytesExt, LittleEndian, BigEndian};
use std::io;

pub fn decode(buf: [u8; 5]) -> io::Result<(u8, u16, u16, usize)> {
    let mut r = buf.as_slice();
    let a = r.read_u8()?;
    let b = r.read_u16::<LittleEndian>()?;
    let c = r.read_u16::<BigEndian>()?;
    assert!(r.is_empty());
    Ok((a, b, c, r.len()))
}

pub fn encode(a: u8, b: u16, c: u16) -> io::Result<[u8; 5]> {
    let mut buf = [0; 5];
    let mut w = buf.as_mut_slice();
    w.write_u8(a)?;
    assert_eq!(w.len(), 4);
    w.write_u16::<LittleEndian>(b)?;
    w.write_u16::<BigEndian>(c)?;
    assert!(w.is_empty());
    Ok(buf)
}

pub fn partial(out: &mut [u8; 1], x: u16, calls: &mut u32) -> io::Result<()> {
    let mut buf = [0; 1];
    let mut w = buf.as_mut_slice();
    let result = w.write_u16::<LittleEndian>({ *calls += 1; x });
    assert_eq!(w.len(), 0);
    *out = buf;
    result
}

pub fn short(buf: [u8; 1]) -> io::Result<u16> {
    let mut r = buf.as_slice();
    let result = r.read_u16::<BigEndian>();
    assert!(r.is_empty());
    result
}

pub fn rebind(first: [u8; 2], second: [u8; 2]) -> io::Result<u8> {
    let mut r = first.as_slice();
    let _ = r.read_u8()?;
    r = second.as_slice();
    r.read_u8()
}
"""

ORACLE = r"""
use cursor_fixture::*;

fn main() {
    println!("namespace baport");
    println!("test \"cursor round trip\" {{");
    for n in 0..=u16::MAX {
        let a = n as u8;
        let [lo, hi] = n.to_le_bytes();
        let bytes = encode(a, n, n).unwrap();
        assert_eq!(bytes, [a, lo, hi, hi, lo]);
        assert_eq!(decode(bytes).unwrap(), (a, n, n, 0));
    }
    println!(r#"
    for n in 0u64..65536u64 {{
        let x = n.to_u16()
        let lo = (n % 256u64).to_u8()
        let hi = (n / 256u64).to_u8()
        let bytes = match try encode(lo, x, x) {{ .Ok(v) => v, .Err(_) => {{ assert false }} }}
        assert bytes == [lo, lo, hi, hi, lo]
        let b = match try decode(bytes) {{ .Ok(v) => v, .Err(_) => {{ assert false }} }}
        assert b.0 == lo && b.1 == x && b.2 == x && b.3 == 0u64
    }}
}}"#);
    let mut out = [0];
    let mut calls = 0;
    let write = partial(&mut out, 4660, &mut calls).unwrap_err();
    let read = short([42]).unwrap_err();
    println!(r#"test "partial write" {{
    let out = [0u8]
    let calls = 0u32
    match try partial(mut out, 4660u16, mut calls) {{
        .Ok(_) => {{ assert false }},
        .Err(e) => {{
            assert e.value.kind == BaIoErrorKind.{:?}
            assert e.value.message == "{}"
        }}
    }}
    assert out[0] == {}u8 && calls == {}u32
}}"#, write.kind(), write, out[0], calls);
    println!(r#"test "short read" {{
    match try short([42u8]) {{
        .Ok(_) => {{ assert false }},
        .Err(e) => {{
            assert e.value.kind == BaIoErrorKind.{:?}
            assert e.value.message == "{}"
        }}
    }}
}}"#, read.kind(), read);
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ByteOrder(unittest.TestCase):
    def translate(self, root, source, dependency):
        (root / "src").mkdir()
        (root / "src/lib.rs").write_text(source)
        (root / "Cargo.toml").write_text(f"""[package]
name = "cursor_fixture"
version = "0.1.0"
edition = "2024"

[dependencies]
byteorder-lite = {dependency}
""")
        port = root / "port"
        subprocess.run([*CLI, root / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
        report = json.loads((port / "translation.json").read_text())
        return {item["name"]: item["todo"] for item in report["functions"]}

    def test_slice_cursors_match_cargo(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            items = self.translate(root, SOURCE, '"=0.1.0"')
            self.assertTrue(items.pop("rebind"))
            self.assertEqual(items, dict.fromkeys(["decode", "encode", "partial", "short"]))
            (root / "src/main.rs").write_text(ORACLE)
            tests = subprocess.check_output(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], cwd=root, text=True,
            )
            port = root / "port"
            (port / "cursor_test.blood").write_text(tests)
            subprocess.run(["blood", "check", "--db", root / "check"], cwd=port, check=True)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native"],
                cwd=port, env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
                text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            )
            self.assertEqual(result.returncode, 0, result.stdout)
            self.assertIn("listed=0 picked=3 executed=3 passed=3 failed=0 skipped=0 refused=0", result.stdout)

    def test_unverified_dependency(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            local = root / "local"
            (local / "src").mkdir(parents=True)
            (local / "Cargo.toml").write_text(
                '[package]\nname = "byteorder-lite"\nversion = "0.1.0"\nedition = "2024"\n'
            )
            (local / "src/lib.rs").write_text("""
pub trait ReadBytesExt {
    fn read_u8(&mut self) -> std::io::Result<u8> { Ok(99) }
}
impl ReadBytesExt for &[u8] {}
""")
            items = self.translate(root, """
use byteorder_lite::ReadBytesExt;
pub fn fake(buf: [u8; 2]) -> std::io::Result<u8> {
    let mut r = buf.as_slice();
    r.read_u8()
}
""", '{ path = "local" }')
            self.assertTrue(items["fake"])
