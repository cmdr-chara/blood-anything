"""Compare line decoding, paths and terminal dispatch with the Rust CLI primitives."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed

MANIFEST = """[package]
name = "appreg"
version = "0.1.0"
edition = "2021"
[dependencies]
libc = "=0.2.192"
"""

SOURCE = r"""
use std::io::BufRead;
use std::path::PathBuf;

pub fn read_paths<R: BufRead>(input: &mut R) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for path in input.lines().filter_map(Result::ok).map(PathBuf::from) {
        paths.push(path);
    }
    paths
}
pub fn same(a: &PathBuf, b: &PathBuf) -> bool { a == b }
pub fn tty(fd: i32) -> bool { unsafe { libc::isatty(fd) != 0 } }
pub fn isatty(_: i32) -> i32 { 7 }
pub fn local() -> i32 { isatty(1) }
pub struct Config { x: u32 }
impl Default for Config { fn default() -> Self { Self { x: 37 } } }
pub fn config() -> u32 { Config::default().x }
pub fn dump(x: i32) { println!("{}", x) }
"""

ORACLE = r"""
use std::os::unix::ffi::OsStrExt;
fn main() {
    let bytes = [97u8, 13, 10, 10, 255, 10, 195, 169, 10, 98, 13];
    let paths = appreg::read_paths(&mut &bytes[..]);
    println!("assert paths.len() == {}u64", paths.len());
    for (i, path) in paths.iter().enumerate() {
        let parts = path.as_os_str().as_bytes();
        println!("assert paths[{i}].encoded.len() == {}u64", parts.len());
        for (j, byte) in parts.iter().enumerate() {
            println!("assert paths[{i}].encoded[{j}] == {byte}u8");
        }
    }
}
"""

NATIVE = r"""namespace baport

struct Tape { bytes: Vec<u8>, at: u64, width: u64, interrupted: bool }

impl BaTrait_std_io_BufRead for Tape {
    fn fill_buf(mut input: Tape) -> std.Result<[u8], BaIoError> {
        if !input.interrupted {
            input.interrupted = true
            return .Err(BaIoError { kind: .Interrupted, message: "try again".clone() })
        }
        let end = input.at + input.width
        .Ok(input.bytes[input.at..if end < input.bytes.len() { end } else { input.bytes.len() }])
    }
    fn consume(mut input: Tape, move n: u64) -> () { input.at += n }
}

layer Output: BaStdout {
    fn write(text: str) { assert text == "-25\n" }
}

test "streamed paths" {
    for width in 1u64..18u64 {
        let tape = Tape { bytes: [97u8, 13, 10, 10, 255, 10, 195, 169, 10, 98, 13], at: 0, width, interrupted: false }
        let paths = read_paths<Tape>(mut tape)
        assert tape.at == 11
        EXPECTED
        assert read_paths<Tape>(mut tape).len() == 0
        let other = Ext_std__path__PathBuf { encoded: [97u8, 47, 46] }
        assert same(paths[0], other)
        assert !same(paths[0], paths[1])
    }
}

test "standard streams and local names" {
    assert config() == 37u32
    assert local() == 7i32
    provide { Output } { dump(-25) }
    provide { std.sys.Host } {
        assert tty(1) == std.sys.Stdio.is_tty(1)
    }
}
"""


@unittest.skipUnless(os.name == "posix" and installed(), "requires Unix, Blood and pinned rustc")
class CliInputPaths(unittest.TestCase):
    def test_streaming_paths_and_terminal(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(MANIFEST)
            (root / "src/lib.rs").write_text(SOURCE)
            (root / "src/main.rs").write_text(ORACLE)
            expected = subprocess.check_output(["cargo", "run", "--quiet"], cwd=root, text=True)
            subprocess.run([*CLI, root / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            for item in report["functions"]:
                self.assertIsNone(item["todo"], item["name"])
            (port / "paths_test.blood").write_text(NATIVE.replace("EXPECTED", expected))
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native"],
                cwd=port, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=2 passed=2", result.stdout + result.stderr)
