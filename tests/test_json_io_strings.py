"""Differential tests for the string readers of serde_json's IoRead."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

import test_json_io_poll as poll
from test_json_mapkey_bool import CLI, JSON_ROOT, blood_string, installed

# The reader sits after the opening quote. Negative events are those of Feed.
EVENTS = [
    *(list(text) for text in (
        b'"', b'abc" tail"', b'a\\nb\\t\\"\\\\\\/\\b\\f\\r" "', "h\u00e9 \u20ac \U0001f600\" \"".encode(),
        b'\\u00e9\\u20ac\\ud83d\\ude00\\u0000" "', b'\\ud83d"', b'\\ud83dx" "', b'\\ud83d\\n"', b'\\ude00"',
        b'\\ud83d\\u0041"', b'a\nb" "', b'ab\x00"', b'ab\x1f"', b'\\x"', b'\\u12"', b'\\u12G4"', b'\\', b'abc', b'',
        b'\xff" "', b'ok\xc3"', b'\\n\xe2\x82" "', b'12aF00e9', b'12a', b'0x12"', b'\n\n\\q',
    )),
    [-1, 97, -1, 92, -1, 110, -1, 34, 98, 34],
    [97, -2, 98, 34],
    [92, -2, 34],
    [97, -3, 34],
]
OPERATIONS = ["s", "r", "i", "h"]

ORACLE = r"""
/// Observe the value, the cursor and the underlying read count.
pub fn probe_io() {
    use std::cell::Cell;
    use std::{format, println, string::String};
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
    fn bytes(value: &[u8]) -> String {
        let mut out = String::from("=");
        for byte in value { out.push_str(&format!("{},", byte)); }
        out
    }
    for events in [EVENTS] {
        for op in ["s", "r", "i", "h"] {
            let calls = Cell::new(0);
            let mut r = IoRead::new(Feed { events, calls: &calls });
            let mut scratch = Vec::new();
            for _ in 0..2 {
                scratch.clear();
                let value = match op {
                    "s" => r.parse_str(&mut scratch).map(|v| match v {
                        Reference::Borrowed(_) => String::from("borrowed"),
                        Reference::Copied(v) => bytes(v.as_bytes()),
                    }),
                    "r" => r.parse_str_raw(&mut scratch).map(|v| match v {
                        Reference::Borrowed(_) => String::from("borrowed"),
                        Reference::Copied(v) => bytes(v),
                    }),
                    "i" => r.ignore_str().map(|()| String::from("()")),
                    _ => r.decode_hex_escape().map(|v| format!("{}", v)),
                };
                let value = value.unwrap_or_else(|e| format!("!{}", e));
                let pos = r.position();
                println!("{} {} {} {} {} {}", calls.get(), r.byte_offset(), pos.line, pos.column, bytes(&scratch), value);
            }
        }
    }
}
"""


def vector(name, text):
    yield f"    let {name}: Vec<u8> = []"
    for byte in filter(None, text[1:].split(",")):
        yield f"    {name}.push({byte}u8)"


def cases(rows):
    for i, events in enumerate(EVENTS):
        for operation in OPERATIONS:
            yield f'test "strings {i} {operation}" {{'
            yield "    let events: Vec<i32> = []"
            for value in events:
                yield f"    events.push({value}i32)"
            yield "    let reader = read__IoRead_R__new<Feed>(move Feed { events: move events, calls: 0 })"
            yield "    let scratch: Vec<u8> = []"
            for n in range(2):
                calls, offset, line, column, stored, value = next(rows).split(" ", 5)
                yield "    scratch.clear()"
                name, scratch = {
                    "s": ("parse_str", ", mut scratch"), "r": ("parse_str_raw", ", mut scratch"),
                    "i": ("ignore_str", ""), "h": ("decode_hex_escape", ""),
                }[operation]
                yield f"    let result{n} = try read__IoRead_R__{name}<Feed>(mut reader{scratch})"
                if value.startswith("="):
                    yield from vector(f"want{n}", value)
                    view = "{ let x: [u8] = v; x }"
                    pattern, check = ".Ok(.Copied { field0: v })", f"let same = {view} == want{n}[..]\n assert same"
                elif value.startswith("!"):
                    pattern, check = ".Err(e)", f"assert error__Error_fmt(e.value) == {blood_string(value[1:])}"
                elif value == "()":
                    pattern, check = ".Ok(_)", "()"
                else:
                    pattern, check = ".Ok(v)", f"assert v == {value}u16"
                yield f"    match result{n} {{ {pattern} => {{ {check} }}, _ => {{ assert false }} }}"
                yield from vector(f"stored{n}", stored)
                yield f"    assert scratch[..] == stored{n}[..]"
                yield f"    assert reader.iter.iter.inner.calls == {calls}u64"
                yield f"    assert read__IoRead_R__byte_offset<Feed>(reader) == {offset}u64"
                yield f"    let pos{n} = read__IoRead_R__position<Feed>(reader)"
                yield f"    assert pos{n}.line == {line}u64 && pos{n}.column == {column}u64"
            yield "}"


def oracle(root):
    source = root / "json"
    shutil.copytree(JSON_ROOT, source, ignore=shutil.ignore_patterns("target", ".git"))
    events = ", ".join(f"&{row}[..]" for row in EVENTS)
    with (source / "src/read.rs").open("a") as stream:
        stream.write(ORACLE.replace("EVENTS", events))
    with (source / "src/lib.rs").open("a") as stream:
        stream.write("\n#[doc(hidden)] pub use read::probe_io;\n")
    (root / "Cargo.toml").write_text(
        '[package]\nname="io_probe"\nversion="0.1.0"\nedition="2021"\n'
        '[dependencies]\nserde_json={path="json"}\n'
    )
    (root / "src").mkdir()
    (root / "src/main.rs").write_text("fn main() { serde_json::probe_io(); }")
    return subprocess.check_output(
        ["cargo", "+" + poll.TOOLCHAIN, "run", "--quiet"], cwd=root, text=True,
    ).splitlines()


@unittest.skipUnless((JSON_ROOT / "Cargo.toml").is_file() and installed(), "requires JSON and Blood")
class IoStrings(unittest.TestCase):
    def test_strings_match_serde_json(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = oracle(root)
            self.assertEqual(len(rows), 2 * len(EVENTS) * len(OPERATIONS))
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, JSON_ROOT / "Cargo.toml", port], check=True, env=env, stdout=subprocess.DEVNULL)
            (port / "strings_test.blood").write_text("\n".join([poll.WITNESS, *cases(iter(rows))]))
            result = subprocess.run(
                ["blood", "test", "--json", "--db", root / "native.db", "--engine", "native"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout[:3000] + result.stderr[:800])
            report = json.loads(result.stdout)
            self.assertEqual(report["executed"], len(EVENTS) * len(OPERATIONS))
            self.assertEqual(report["passed"], report["executed"])


if __name__ == "__main__":
    unittest.main()
