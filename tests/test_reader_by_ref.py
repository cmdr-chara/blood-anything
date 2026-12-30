"""An inherited Read::by_ref is its receiver; an override stays untranslated."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_custom_partial_eq_chain import CLI, TOOLCHAIN, installed

LIB = r"""
use std::io::{self, Read, Seek, SeekFrom};
pub struct Log { pub data: Vec<u8>, pub at: usize, pub calls: u64 }
impl Read for Log {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.calls = self.calls * 10 + 1;
        let mut n = 0;
        while n < buf.len() && self.at < self.data.len() {
            buf[n] = self.data[self.at];
            self.at += 1;
            n += 1;
        }
        Ok(n)
    }
    fn read_exact(&mut self, buf: &mut [u8]) -> io::Result<()> {
        self.calls = self.calls * 10 + 2;
        if self.data.len() - self.at < buf.len() {
            self.at = self.data.len();
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let mut n = 0;
        while n < buf.len() { buf[n] = self.data[self.at]; self.at += 1; n += 1; }
        Ok(())
    }
    //OVERRIDE
}
impl Seek for Log {
    fn seek(&mut self, _pos: SeekFrom) -> io::Result<u64> { self.calls = self.calls * 10 + 3; Ok(self.at as u64) }
    fn seek_relative(&mut self, by: i64) -> io::Result<()> {
        self.calls = self.calls * 10 + 4;
        self.at += by as usize;
        Ok(())
    }
}
pub struct Decoder<R> { reader: R, palette: Option<Vec<[u8; 3]>> }
impl<R: Read + Seek> Decoder<R> {
    fn read_palette(&mut self, size: usize, width: usize) -> io::Result<()> {
        let max_length = 256 * width;
        let length = size * width;
        let mut buf: Vec<u8> = Vec::new();
        buf.resize(std::cmp::min(length, max_length), 0);
        self.reader.by_ref().read_exact(&mut buf)?;
        match length.cmp(&max_length) {
            std::cmp::Ordering::Greater => self.reader.seek_relative((length - max_length) as i64)?,
            std::cmp::Ordering::Less => buf.resize(max_length, 0),
            std::cmp::Ordering::Equal => (),
        }
        let p: Vec<[u8; 3]> = (0..256usize)
            .map(|i| { let b = buf[width * i]; let g = buf[width * i + 1]; let r = buf[width * i + 2]; [r, g, b] })
            .collect();
        self.palette = Some(p);
        Ok(())
    }
}
pub fn run(size: usize, width: usize, bytes: usize) -> u64 {
    let mut data: Vec<u8> = Vec::new();
    let mut n = 0;
    while n < bytes { data.push((n % 251) as u8); n += 1; }
    let mut d = Decoder { reader: Log { data, at: 0, calls: 0 }, palette: None };
    let ok = d.read_palette(size, width).is_ok();
    let mut sum: u64 = 7;
    if let Some(p) = &d.palette {
        for c in p.iter() { sum = (sum * 31 + c[0] as u64 * 65536 + c[1] as u64 * 256 + c[2] as u64) % 1000003; }
    }
    ((sum * 10000 + d.reader.at as u64) * 1000 + d.reader.calls) * 2 + ok as u64
}
"""
OVERRIDE = "fn by_ref(&mut self) -> &mut Self { self.calls += 5; self }"
CASES = [(2, 3, 6), (16, 4, 64), (256, 3, 768), (256, 4, 1024), (300, 4, 1300), (300, 3, 900), (0, 4, 0), (16, 4, 63), (300, 3, 700)]


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ReaderByRef(unittest.TestCase):
    def translate(self, root, text):
        source, port = root / "input.rs", root / "port"
        source.write_text(text)
        subprocess.run([*CLI, source, port], check=True, capture_output=True)
        report = json.loads((port / "translation.json").read_text())
        return port, {i["name"]: i["todo"] for i in report["functions"] if i["todo"]}

    def test_against_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, todo = self.translate(root, LIB)
            self.assertEqual(todo, {})
            oracle, binary = root / "oracle.rs", root / "oracle"
            oracle.write_text(LIB + "fn main() {" + "".join(f'println!("{{}}", run{case});' for case in CASES) + "}")
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            expected = subprocess.check_output([binary], text=True).split()
            self.assertEqual(len(set(expected)), len(CASES))
            self.assertEqual({int(v) % 2 for v in expected}, {0, 1})
            (port / "direct_test.blood").write_text('namespace baport\n\ntest "palette" {\n' + "".join(
                f"    assert run{case} == {value}\n" for case, value in zip(CASES, expected)) + "}\n")
            run = subprocess.run(["blood", "--db", str(root / "db"), "test", "--engine", "native", "direct_test.blood"],
                                 cwd=port, capture_output=True, text=True, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"))
            self.assertIn("executed=1 passed=1 failed=0", run.stdout + run.stderr)

    def test_override_stays_todo(self):
        with tempfile.TemporaryDirectory() as temporary:
            _, todo = self.translate(Path(temporary), LIB.replace("//OVERRIDE", OVERRIDE))
            self.assertTrue(any("read_palette" in name for name in todo), todo)

    def test_inherited_read_exact_is_not_silent(self):
        start = LIB.index("    fn read_exact(")
        text = LIB[:start] + LIB[LIB.index("    //OVERRIDE"):]
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, todo = self.translate(root, text)
            self.assertIn("run", todo)
            check = subprocess.run(["blood", "--db", str(root / "db"), "check", "--all-errors", "."],
                                   cwd=port, capture_output=True, text=True, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"))
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)


if __name__ == "__main__":
    unittest.main()
