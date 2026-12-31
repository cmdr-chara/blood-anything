"""Rust comparisons for JSON input, ordered hashing, errors and streaming output."""

import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_json_compound import BLOOD_SINK, RUST_SINK
from test_json_formatter_writer import ADAPTER, PREFIX
from test_json_from_input import PROBE
from test_json_mapkey_bool import JSON_ROOT, installed
from test_key_table import native, translate
from test_typed import TOOLCHAIN


ORACLE = "#![feature(hasher_prefixfree_extras)]\n" + RUST_SINK + r"""
use serde_json::{Error, Map, Value};
use std::error::Error as _;
use std::hash::{Hash, Hasher};

#[derive(Default)]
struct Trace(Vec<u64>);
impl Hasher for Trace {
    fn finish(&self) -> u64 { 0 }
    fn write(&mut self, _: &[u8]) { panic!("unexpected write") }
    fn write_u8(&mut self, b: u8) { self.0.push(b.into()); }
    fn write_isize(&mut self, tag: isize) { self.0.push(3000 + tag as u64); }
    fn write_length_prefix(&mut self, n: usize) { self.0.push(1000 + n as u64); }
    fn write_str(&mut self, key: &str) {
        self.0.push(2000);
        self.0.extend(key.bytes().map(u64::from));
    }
}

#[derive(Debug)]
struct Nested(io::Error);
impl std::fmt::Display for Nested {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("nested") }
}
impl std::error::Error for Nested {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> { Some(&self.0) }
}

struct Pieces;
impl std::fmt::Display for Pieces {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("head\"")?;
        f.write_str("")?;
        f.write_str("ü\nend")
    }
}

#[derive(Default)]
struct Output { fail: bool, writes: Vec<String> }
impl std::fmt::Write for Output {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.writes.push(s.to_owned());
        if self.fail { Err(std::fmt::Error) } else { Ok(()) }
    }
}

fn main() {
    for pretty in [false, true] {
        for token in 1..=3 {
            let value = if token == 3 { Value::String("x".repeat(129)) }
                        else { serde_json::json!([true, false]) };
            let mut out = Output { fail: token != 1, ..Default::default() };
            let ok = if pretty { std::fmt::write(&mut out, format_args!("{value:#}")) }
                     else { std::fmt::write(&mut out, format_args!("{value}")) }.is_ok();
            println!("display|{pretty}|{token}|{ok}|{:?}", out.writes);
        }
    }
    for fail_at in 0..=10 {
        let mut sink = Sink { fail_at, ..Default::default() };
        let result = serde_json::Serializer::new(&mut sink).collect_str(&Pieces);
        if let Err(e) = &result {
            assert_eq!(e.io_error_kind(), Some(io::ErrorKind::BrokenPipe));
        }
        println!("stream|{fail_at}|{}|{}|{:?}", result.is_ok(), sink.calls, sink.bytes);
    }
    for s in ["true", " false ", "null", "true false", "tr", "", "  null   x"] {
        let v = s.parse::<Value>().map_or_else(|e| e.to_string(), |v| v.to_string());
        println!("scalar|{s}|{v}");
    }
    for s in ["{}", "  {  }  ", "{} false"] {
        let v = s.parse::<Map<String, Value>>().map_or_else(
            |e| e.to_string(), |m| Value::Object(m).to_string());
        println!("object|{s}|{v}");
    }
    let mut m = Map::new();
    for full in [false, true] {
        if full {
            m.insert("ø".into(), Value::Bool(true));
            m.insert("a".into(), Value::Null);
            m.insert("z".into(), Value::Bool(false));
        }
        let mut h = Trace::default();
        m.hash(&mut h);
        println!("hash|{full}|{:?}", h.0);
    }
    for (name, err) in [
        ("syntax", "true x".parse::<Value>().unwrap_err()),
        ("eof", "".parse::<Value>().unwrap_err()),
        ("io", Error::io(io::Error::new(io::ErrorKind::BrokenPipe, "stop"))),
        ("cause", Error::io(io::Error::other(Nested(io::ErrorKind::Other.into())))),
    ] {
        let source = err.source().is_some();
        let std: io::Error = err.into();
        println!("error|{name}|{source}|{:?}|{std}", std.kind());
    }
}
"""


def oracle(root):
    (root / "Cargo.toml").write_text(f"""[package]
name = "json-boundaries"
version = "0.1.0"
edition = "2024"

[dependencies]
serde = "1"
serde_json = {{ path = {json.dumps(str(JSON_ROOT))} }}
""")
    (root / "src").mkdir()
    (root / "src/main.rs").write_text(ORACLE)
    return subprocess.check_output(
        ["cargo", "+" + TOOLCHAIN, "run", "--quiet"], cwd=root, text=True,
    ).splitlines()


def display_case(pretty, token, ok, writes):
    [text] = json.loads(writes)
    value = 'Value.Array { field0: [Value.Bool { field0: true }, Value.Bool { field0: false }] }'
    if token == "3":
        assert text == '"'
        value = 'Value.String { field0: "' + "x" * 129 + '" }'
    return f"""priv layer Output: BaFormatterWrite {{
    let calls: std.sync.Mutex<u64> = std.sync.Mutex.new<u64>(0u64)
    fn invoke(token: u64, text: str) -> std.Result<(), Ext_core__fmt__Error> {{
        if token == 0 {{
            calls.with(|mut count| {{ assert count == {int(token != "3")} }})
            return .Ok(())
        }}
        calls.with(|mut count| {{ count += 1u64 }})
        assert token == {token} && text == {json.dumps(text)}
        if token == 1 {{ .Ok(()) }} else {{ .Err(Ext_core__fmt__Error {{}}) }}
    }}
}}

test "display {pretty} token {token}" {{
    provide {{ Output }} {{
        let value = {value}
        let result = try value__Value_fmt<ProbePrettyFormatter, ProbeCompactFormatter>(value, move BaFmtSink {{ baHost: {token} }}, {pretty})
        assert result.ok().is_some() == {ok}
        assert BaFormatterWrite.invoke(0, "").ok().is_some()
    }}
}}""".replace("Output", f"Output{pretty}{token}")


def fixture(rows):
    for line in rows:
        kind, arg, *expected = line.split("|")
        if kind in ("scalar", "object"):
            yield f"assert {kind}Result({json.dumps(arg)}) == {json.dumps(expected[0])}"
        elif kind == "display":
            yield display_case(arg, *expected)
        elif kind == "stream":
            ok, calls, data = expected
            for method in ("__a_mut_ser__Serializer_W__F__collect_str",
                           "ser__MapKeySerializer__a__W__F__collect_str"):
                yield f"""let ser = ser__Serializer_W__new<Sink>(move Sink {{ bytes: [], calls: 0, fail_at: {arg} }})
    let ok = match (try {method}<Sink, CompactFormatter, Pieces>(mut ser, Pieces {{}})) {{
        .Ok(_) => true, .Err(x) => {{ assert checkError(x.value); false }}
    }}
    assert ok == {ok}
    assert ser.writer.calls == {calls}
    let expected: Vec<u8> = {data}
    assert ser.writer.bytes == expected"""
        elif kind == "hash":
            yield f"let events: Vec<u64> = {expected[0]}\n    assert hashEvents({arg}) == events"
        elif kind == "error":
            cause, variant, text = expected
            err = {
                "syntax": "error__Error_syntax(move ErrorCode.TrailingCharacters, 1, 6)",
                "eof": "error__Error_syntax(move ErrorCode.EofWhileParsingValue, 1, 0)",
                "io": 'error__Error_io(move BaIoError { kind: .BrokenPipe, message: "stop" })',
                "cause": 'error__Error_io(move BaIoError { kind: .Other, message: "nested" })',
            }[arg]
            supplied = str(arg == "cause" or arg == "syntax").lower()
            yield f"""assert hasCause(move {err}, {supplied}) == {cause}
    let converted = core__io__Error_from(move {err})
    assert converted.kind == BaIoErrorKind.{variant}
    assert converted.message == {json.dumps(text)}"""
        else:
            raise AssertionError(line)


@unittest.skipUnless(installed() and (JSON_ROOT / "Cargo.toml").exists(), "requires pinned JSON and Blood")
class JsonBoundaries(unittest.TestCase):
    def test_generic_hash_and_observable_drop(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            source.write_text("""
use std::{collections::BTreeMap, fmt, io};
use std::hash::{Hash, Hasher};

pub fn generic<T: Hash, H: Hasher>(data: &BTreeMap<u32, T>, state: &mut H) {
    data.hash(state);
}
#[derive(Debug)]
pub struct Notice;
impl std::error::Error for Notice {}
impl fmt::Display for Notice {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("notice") }
}
impl Drop for Notice {
    fn drop(&mut self) { eprintln!("dropped"); }
}
pub fn convert(value: Notice) -> io::Error {
    io::Error::new(io::ErrorKind::Other, value)
}
""")
            report = translate(source, root / "port")
            items = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertTrue(items["generic"])
            self.assertTrue(items["convert"])
            self.assertNotIn("BaTreeHash", (root / "port/port.blood").read_text())

    def test_unproven_json_boundaries(self):
        # Mutate a temporary checkout. Each change invalidates a distinct
        # proof even though the library still type-checks in Rust.
        edits = [
            ("value/mod.rs", "let alternate = f.alternate();",
             "let alternate = f.alternate(); let _width = f.width();"),
            ("ser.rs", "fn write_str(&mut self, s: &str) -> fmt::Result {",
             "fn write_fmt(&mut self, _: fmt::Arguments) -> fmt::Result { Ok(()) } "
             "fn write_str(&mut self, s: &str) -> fmt::Result {"),
            ("error.rs", "ErrorCode::Io(err) => err.source(),",
             "ErrorCode::Io(err) if self.err.line == 0 => err.source(),"),
            ("error.rs", "Display::fmt(&*self.err, f)",
             'if self.err.line == 7 { panic!("format") } Display::fmt(&*self.err, f)'),
            ("value/de.rs", "crate::from_str(s)", "if s.is_empty() { crate::from_str(s) } "
             "else { crate::from_str(s) }"),
        ]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ("Cargo.toml", "build.rs", "Cargo.lock"):
                if (JSON_ROOT / name).exists():
                    shutil.copy(JSON_ROOT / name, root / name)
            shutil.copytree(JSON_ROOT / "src", root / "src")
            for name, old, new in edits:
                path = root / "src" / name
                source = path.read_text()
                self.assertIn(old, source)
                path.write_text(source.replace(old, new, 1))
            report = translate(root / "Cargo.toml", root / "port")
            items = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("value__Value_fmt", "__a_mut_ser__Serializer_W__F__collect_str",
                         "error__Error_source", "core__io__Error_from", "value__Value_from_str"):
                self.assertTrue(items[name], name)
            self.assertIsNone(items["map__Map_alloc__string__String__value__Value__from_str"])
            subprocess.run(["blood", "check", "--db", root / "check.db"], cwd=root / "port", check=True)

    def test_pinned_json_boundaries(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            out = root / "port"
            report = translate(JSON_ROOT / "Cargo.toml", out)
            self.assertEqual(len(report["functions"]), 1009)
            self.assertEqual([f["name"] for f in report["functions"] if f["todo"]], [])
            checks = list(fixture(oracle(root)))
            self.assertEqual(len(checks), 44)
            helpers = Path(__file__).with_name("json_boundaries.blood").read_text()
            display = Path(__file__).with_name("json_display.blood").read_text()
            for mode in ("PrettyFormatter", "CompactFormatter"):
                helpers += display.replace("FORMATTER", mode)
            helpers = helpers.replace("BUFFER", "BaFmtBuffer_Ext_" + ADAPTER).replace("PREFIX", PREFIX)
            cases = [code if code.startswith("priv layer") else f'test "boundary {i}" {{\n    {code}\n}}' for i, code in enumerate(checks)]
            native(self, out, PROBE + BLOOD_SINK.removeprefix("namespace baport") + helpers + "\n".join(cases), len(cases))
