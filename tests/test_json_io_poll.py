"""Differential tests for the external Bytes<R> operation used by IoRead."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_json_mapkey_bool import CLI, JSON_ROOT, TOOLCHAIN, blood_string, installed

# Negative events encode Interrupted, a permanent error and a short EOF.
EVENTS = [[], [65], [10, 10, 255, 0], [-1, -1, 97, 10, -2, 98], [-2, 99, -3, 0, -2]]
TRACES = ["ppnppdnnnpn", "nnnnnnnnnnn", "pdpdppnnpnp"]

ORACLE = r"""
/// Observe both the public cursor position and the underlying read count.
pub fn probe_io() {
    use std::cell::Cell;
    use std::{format, println, string::{String, ToString}};
    use std::io::{Error, ErrorKind, Read as Io};
    struct Feed<'a> { events: &'a [i32], calls: &'a Cell<usize> }
    impl Io for Feed<'_> {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            assert_eq!(out.len(), 1);
            let at = self.calls.get();
            self.calls.set(at + 1);
            match self.events.get(at).copied().unwrap_or(-3) {
                -1 => Err(ErrorKind::Interrupted.into()),
                -2 => Err(Error::new(ErrorKind::Other, "read failed")),
                -3 => Ok(0),
                byte => { out[0] = byte as u8; Ok(1) }
            }
        }
    }
    for events in [EVENTS] {
        for trace in [TRACES] {
            let calls = Cell::new(0);
            let mut r = IoRead::new(Feed { events, calls: &calls });
            for op in trace.bytes() {
                let result = match op {
                    b'p' => r.peek(),
                    b'n' => r.next(),
                    _ => { r.discard(); Ok(None) }
                };
                let value = match result {
                    Ok(Some(byte)) => byte.to_string(),
                    Ok(None) => String::from("-"),
                    Err(e) => format!("!{}", e),
                };
                let pos = r.position();
                println!("{} {} {} {} {}", calls.get(), r.byte_offset(), pos.line, pos.column, value);
            }
        }
    }
}
"""

WITNESS = """
namespace baport
pub struct Feed { events: Vec<i32>, calls: u64 }
impl BaTrait_alloc_io_Read for Feed {
    fn bytes(move arg0: Self) -> Ext_alloc__io__Bytes<Self> {
        Ext_alloc__io__Bytes<Self> { inner: move arg0 }
    }
}
impl BaPoll_Ext_alloc__io__Bytes for Feed {
    fn next(mut stream: Ext_alloc__io__Bytes<Self>) -> Option<std.Result<u8, BaIoError>> {
        loop {
            let at = stream.inner.calls
            stream.inner.calls += 1
            if at >= stream.inner.events.len() { return .None }
            let event = stream.inner.events[at]
            if event == -1 { continue }
            if event == -3 { return .None }
            if event == -2 {
                return .Some(.Err(BaIoError { kind: .Other, message: "read failed" }))
            }
            return .Some(.Ok(event.to_u8()))
        }
    }
}
"""


def oracle(root):
    source = root / "json"
    shutil.copytree(JSON_ROOT, source, ignore=shutil.ignore_patterns("target", ".git"))
    events = ", ".join(f"&{row}[..]" for row in EVENTS)
    traces = ", ".join(map(json.dumps, TRACES))
    with (source / "src/read.rs").open("a") as stream:
        stream.write(ORACLE.replace("EVENTS", events).replace("TRACES", traces))
    with (source / "src/lib.rs").open("a") as stream:
        stream.write("\n#[doc(hidden)] pub use read::probe_io;\n")
    (root / "Cargo.toml").write_text(
        '[package]\nname="io_probe"\nversion="0.1.0"\nedition="2021"\n'
        '[dependencies]\nserde_json={path="json"}\n'
    )
    (root / "src").mkdir()
    (root / "src/main.rs").write_text("fn main() { serde_json::probe_io(); }")
    return subprocess.check_output(
        ["cargo", "+" + TOOLCHAIN, "run", "--quiet"], cwd=root, text=True,
    ).splitlines()


def cases(rows):
    for i, events in enumerate(EVENTS):
        for trace in TRACES:
            yield f'test "io {i} {trace}" {{'
            yield "    let events: Vec<i32> = []"
            for value in events:
                yield f"    events.push({value}i32)"
            yield "    let reader = read__IoRead_R__new<Feed>(move Feed { events: move events, calls: 0 })"
            for n, operation in enumerate(trace):
                calls, offset, line, column, value = next(rows).split(" ", 4)
                if operation == "d":
                    yield "    read__IoRead_R__discard<Feed>(mut reader)"
                else:
                    name = "next" if operation == "n" else "peek"
                    yield f"    let result{n} = try read__IoRead_R__{name}<Feed>(mut reader)"
                    if value.startswith("!"):
                        pattern = ".Err(e)"
                        check = f"assert error__Error_fmt(e.value) == {blood_string(value[1:])}"
                    else:
                        pattern = ".Ok(.None)" if value == "-" else ".Ok(.Some(byte))"
                        check = "()" if value == "-" else f"assert byte == {value}u8"
                    yield f"    match result{n} {{ {pattern} => {{ {check} }}, _ => {{ assert false }} }}"
                yield f"    assert reader.iter.iter.inner.calls == {calls}u64"
                yield f"    assert read__IoRead_R__byte_offset<Feed>(reader) == {offset}u64"
                yield f"    let pos{n} = read__IoRead_R__position<Feed>(reader)"
                yield f"    assert pos{n}.line == {line}u64 && pos{n}.column == {column}u64"
            yield "}"


@unittest.skipUnless((JSON_ROOT / "Cargo.toml").is_file() and installed(), "requires JSON and Blood")
class IoPoll(unittest.TestCase):
    def test_external_bytes(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = oracle(root)
            self.assertEqual(len(rows), len(EVENTS) * sum(map(len, TRACES)))
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, JSON_ROOT / "Cargo.toml", port], check=True, env=env, stdout=subprocess.DEVNULL)
            (port / "io_test.blood").write_text("\n".join([WITNESS, *cases(iter(rows))]))
            result = subprocess.run(
                ["blood", "test", "--json", "--db", root / "native.db", "--engine", "native"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout[:1200] + result.stderr[:800])
            report = json.loads(result.stdout)
            self.assertEqual(report["executed"], len(EVENTS) * len(TRACES))
            self.assertEqual(report["passed"], report["executed"])

    def test_forwarding_requires_only_next(self):
        header = """
use std::io::{Read, Bytes, Result};
pub fn step<I: Iterator<Item = Result<u8>>>(it: &mut I) -> Option<Result<u8>> {
    it.next()
}
pub fn pull<R: Read>(it: &mut Bytes<R>) -> Option<Result<u8>> { step(it) }
pub fn forward<R: Read>(it: &mut Bytes<R>) -> Option<Result<u8>> { pull(it) }
"""
        other = """
pub fn consume<I: Iterator<Item = Result<u8>>>(it: I) -> usize { it.count() }
pub fn length<R: Read>(it: Bytes<R>) -> usize { consume(it) }
"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            manifest = root / "Cargo.toml"
            manifest.write_text('[package]\nname="poll"\nversion="0.1.0"\nedition="2024"\n')
            for name, code in (("next_only", header), ("mixed", header + other)):
                (root / "src/lib.rs").write_text(code)
                port = root / name
                subprocess.run([*CLI, manifest, port], check=True, stdout=subprocess.DEVNULL)
                source = (port / "port.blood").read_text()
                if name == "next_only":
                    for method in ("pull", "forward"):
                        self.assertIn(f"fn {method}<R: BaPoll_Ext_std__io__Bytes>", source)
                else:
                    for method in ("pull", "forward", "length"):
                        self.assertIn(f"// TODO {method} ", source)
                    self.assertNotIn("BaPoll_", source)
                subprocess.run(["blood", "check", "--db", root / (name + ".db")], cwd=port, check=True)
