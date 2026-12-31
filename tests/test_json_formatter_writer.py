"""Verify the buffered io::Write adapter nested in serde_json's Display impl."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_json_mapkey_bool import CLI, JSON_ROOT, installed

ADAPTER = "_value__Value_as_core__fmt__Display___fmt__WriterFormatter"
PREFIX = ADAPTER + "__a___b__"

PROBE = """
namespace baport

priv layer Sink: BaFormatterWrite {
    let calls: std.sync.Mutex<u64> = std.sync.Mutex.new<u64>(0u64)
    fn invoke(token: u64, text: str) -> std.Result<(), Ext_core__fmt__Error> {
        assert token == 23
        let index = 0u64
        calls.with(|mut count| { index = count; count += 1u64 })
        if index == 0 { assert text == "aø"; return .Ok(()) }
        if index == 1 { assert text == ""; return .Ok(()) }
        if index == 2 { assert text == "LONG_TEXT" }
        else { assert index == 3 && text == "x" }
        .Err(Ext_core__fmt__Error {})
    }
}

test "buffered and direct writes to the original formatter" {
    let w = BUFFER { inner: BaFmtSink { baHost: 23 }, buf: [0u8; 128], len: 0 }
    provide { Sink } {
        assert match (try PREFIXwrite(mut w, [97u8])) { .Ok(1) => true, _ => false }
        assert match (try PREFIXwrite_all(mut w, [195u8, 184u8])) { .Ok(_) => true, _ => false }
        assert w.len == 3
        assert match (try PREFIXflush(mut w)) { .Ok(_) => true, _ => false }
        assert w.len == 0
        let long = [120u8; 129]
        assert match (try PREFIXwrite(mut w, long[..])) {
            .Err(e) => e.value.message == "fmt error", _ => false
        }
        assert w.len == 0
        assert match (try PREFIXwrite(mut w, [120u8])) { .Ok(1) => true, _ => false }
        assert match (try PREFIXflush(mut w)) {
            .Err(e) => e.value.message == "fmt error", _ => false
        }
        assert w.len == 0 && w.inner.baHost == 23
    }
}
"""

NEGATIVE = """
use std::{fmt, io};
fn into_io(_: fmt::Error) -> io::Error {
    io::Error::new(io::ErrorKind::Other, "fmt error")
}
fn helper(f: &mut fmt::Formatter, _: &[u8]) -> io::Result<()> {
    f.write_str("ok").map_err(into_io)
}
fn observe(f: &mut fmt::Formatter, _: &[u8]) -> io::Result<()> {
    if f.alternate() { return Ok(()); }
    f.write_str("ok").map_err(into_io)
}
struct Buffer<'a, 'b> { sink: &'a mut fmt::Formatter<'b>, len: usize }
fn alias(w: &mut Buffer, buf: &[u8]) -> io::Result<()> {
    let sink = &mut *w.sink;
    helper(sink, buf)
}
fn copied(w: &mut Buffer, buf: &[u8]) -> io::Result<()> {
    let other = Buffer { sink: &mut *w.sink, len: 0 };
    helper(other.sink, buf)
}
"""


@unittest.skipUnless(installed(), "requires pinned rustc and Blood")
class FormatterWriter(unittest.TestCase):
    def test_unproven_formatter_uses(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, port = root / "probe.rs", root / "port"
            source.write_text(NEGATIVE)
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.PIPE)
            items = json.loads((port / "translation.json").read_text())["functions"]
            todos = {item["name"]: item["todo"] for item in items}
            self.assertIsNone(todos["helper"])
            for name in ("observe", "alias", "copied"):
                self.assertTrue(todos[name], name)
            subprocess.run(["blood", "check", "--db", root / "db"], cwd=port, check=True)

    @unittest.skipUnless((JSON_ROOT / "Cargo.toml").exists(), "requires pinned serde_json")
    def test_formatter_provider(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            subprocess.run([*CLI, JSON_ROOT / "Cargo.toml", port], check=True, stdout=subprocess.PIPE)
            items = json.loads((port / "translation.json").read_text())["functions"]
            methods = {item["name"]: item for item in items}
            for name in ("write_str", PREFIX + "write", PREFIX + "write_all", PREFIX + "flush"):
                self.assertIsNone(methods[name]["todo"])
                self.assertEqual(methods[name]["needs"], ["BaFormatterWrite"])
            probe = (PROBE.replace("PREFIX", PREFIX).replace("BUFFER", "BaFmtBuffer_Ext_" + ADAPTER)
                     .replace("LONG_TEXT", "x" * 129))
            (port / "formatter_test.blood").write_text(probe)
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native", "formatter_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", run.stdout)
