"""Differential tests for serde_json's input functions and value stream."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

import test_json_io_poll as poll
from test_json_mapkey_bool import CLI, JSON_ROOT, blood_string, installed

TEXTS = [
    "", "  \n ", "true", " false ", "null", "true x", "true]", "tru", "trux", "nul", '"abc"', '"a\\nb"', '"\u00e9\\u20ac"',
    '"abc', '"a\nb"', '"\\q"', '"a""b"', '"a" "b"\n"c"', "true false null", "truefalse", "true,false", "true\nfalse\n\n?",
    "?", "\n  ?", 'null"x"', '"x"null', "true tru true", '"a" "b\\u12', "null\n\n", '"x"true"y"  false,null',
]
RAW = [text.encode() for text in TEXTS] + [b'"\xff"', b"true\xff", b'"ok" "\xc3"', b"\xff"]
# Negative events: -1 interrupted, -2 permanent failure, -3 end of input.
EVENTS = [
    *map(list, RAW),
    [-1, 116, -1, 114, 117, 101, -1],
    [116, -2, 114, 117, 101],
    [34, 97, 34, -2, 34, 98, 34],
    [34, 97, 34, 32, -3, 34, 98, 34],
    [116, 114, 117, 101, 10, -2, 116],
]
STEPS = 5

ORACLE = r"""
use serde_json::{de::{IoRead, SliceRead, StrRead}, Error, StreamDeserializer};
use std::cell::Cell;
use std::io::{Error as Io, ErrorKind, Read};

enum Probe { B(bool), S(String), N }
struct V;
impl<'de> serde::de::Visitor<'de> for V {
    type Value = Probe;
    fn expecting(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result { out.write_str("probe") }
    fn visit_bool<E>(self, v: bool) -> Result<Probe, E> { Ok(Probe::B(v)) }
    fn visit_str<E>(self, v: &str) -> Result<Probe, E> { Ok(Probe::S(v.into())) }
    fn visit_unit<E>(self) -> Result<Probe, E> { Ok(Probe::N) }
}
impl<'de> serde::Deserialize<'de> for Probe {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Probe, D::Error> { d.deserialize_any(V) }
}
struct Feed<'a> { events: &'a [i32], calls: &'a Cell<usize> }
impl Read for Feed<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let at = self.calls.get();
        self.calls.set(at + 1);
        match self.events.get(at).copied().unwrap_or(-3) {
            -1 => Err(ErrorKind::Interrupted.into()),
            -2 => Err(Io::new(ErrorKind::Other, "read failed")),
            -3 => Ok(0),
            byte => { out[0] = byte as u8; Ok(1) }
        }
    }
}
fn show(value: Result<Probe, Error>) -> String {
    match value {
        Ok(Probe::B(v)) => format!("B{v}"),
        Ok(Probe::N) => "N".into(),
        Ok(Probe::S(v)) => format!("S{:?}", v.as_bytes()),
        Err(e) => format!("!{e}"),
    }
}
macro_rules! stream {
    ($reader:expr) => {{
        let mut s = StreamDeserializer::<_, Probe>::new($reader);
        for _ in 0..STEPS {
            let value = s.next().map_or("-".into(), show);
            println!("{}|{}", s.byte_offset(), value);
        }
    }};
}
fn main() {
    let texts: &[&str] = &[TEXTS];
    let raw: &[&[u8]] = &[RAW];
    let events: &[&[i32]] = &[EVENTS];
    for text in texts {
        println!("{}", show(serde_json::from_str(text)));
        stream!(StrRead::new(text));
    }
    for bytes in raw {
        println!("{}", show(serde_json::from_slice(bytes)));
        stream!(SliceRead::new(bytes));
    }
    for events in events {
        let calls = Cell::new(0);
        let value = show(serde_json::from_reader(Feed { events, calls: &calls }));
        println!("{}|{value}", calls.get());
        calls.set(0);
        stream!(IoRead::new(Feed { events, calls: &calls }));
        println!("{}", calls.get());
    }
}
"""

# The probe type and its witnesses play the user's part. Every function of
# serde_json that they call is a translated one.
PROBE = """
pub enum Probe { B { field0: bool }, S { field0: Vec<u8> }, N }

fn probeAny<R: BaTrait_read_Read>(mut de: Deserializer<R>) -> Probe fails { BaError0 } {
    let peek: Option<u8> = de__Deserializer_R__parse_whitespace<R>(mut de)?
    let first: u8 = match peek { .Some(b) => b, .None => fail BaError0 {
        value: de__Deserializer_R__peek_error<R>(de, move ErrorCode.EofWhileParsingValue)
    } }
    if first == 116u8 {
        de__Deserializer_R__eat_char<R>(mut de)
        de__Deserializer_R__parse_ident<R>(mut de, [114u8, 117u8, 101u8])?
        return Probe.B { field0: true }
    }
    if first == 102u8 {
        de__Deserializer_R__eat_char<R>(mut de)
        de__Deserializer_R__parse_ident<R>(mut de, [97u8, 108u8, 115u8, 101u8])?
        return Probe.B { field0: false }
    }
    if first == 110u8 {
        de__Deserializer_R__eat_char<R>(mut de)
        de__Deserializer_R__parse_ident<R>(mut de, [117u8, 108u8, 108u8])?
        return Probe.N
    }
    if first == 34u8 {
        de__Deserializer_R__eat_char<R>(mut de)
        de.scratch.clear()
        let text: std.Result<Reference<str>, Error> = BaTrait_read_Read.parse_str(mut de.read, mut de.scratch)
        let bytes: Vec<u8> = match text {
            .Ok(.Borrowed { field0: v }) => { let x: [u8] = v; x.to_vec() },
            .Ok(.Copied { field0: v }) => { let x: [u8] = v; x.to_vec() },
            .Err(e) => fail BaError0 { value: e.clone() }
        }
        return Probe.S { field0: move bytes }
    }
    fail BaError0 { value: de__Deserializer_R__peek_error<R>(de, move ErrorCode.ExpectedSomeValue) }
}

fn want(value: std.Result<Probe, Error>, kind: str, bytes: [u8], text: str) -> bool {
    match value {
        .Ok(.B { field0: b }) => (kind == "true" && b) || (kind == "false" && !b),
        .Ok(.N) => kind == "N",
        .Ok(.S { field0: s }) => kind == "S" && s[..] == bytes,
        .Err(e) => kind == "!" && error__Error_fmt(e) == text
    }
}

fn writable(mut source: [u8]) -> [u8] from { source } { source }
"""


def wrapper(name, reader):
    result = "match (try probeAny<%s>(mut input)) { .Ok(v) => .Ok(%s { value: v }), .Err(e) => .Err(e.value) }" % (reader, name)
    yield f"pub struct {name} {{ value: Probe }}"
    yield f"impl BaTrait_serde_Deserialize for {name} {{\n    fn deserialize_value__Value(move arg0: Value) -> std.Result<{name}, Error> {{ assert false }}\n}}"
    for trait in ("from_trait", "de__StreamDeserializer__de__R__T__next"):
        yield (f"impl BaLoan_{trait}_deserialize<Deserializer<{reader}>, std.Result<{name}, Error>> for {name} {{\n"
               f"    fn invoke(mut input: Deserializer<{reader}>) -> std.Result<{name}, Error> {{ {result} }}\n}}")


def expected(row):
    if row.startswith("!"):
        return '"!"', "[]", blood_string(row[1:])
    if row.startswith("S"):
        return '"S"', "[" + ", ".join(f"{b}u8" for b in json.loads(row[1:])) + "]", '""'
    return f'"{row.removeprefix("B")}"', "[]", '""'


def check(name, result, row):
    kind, items, text = expected(row)
    yield f"    let bytes: Vec<u8> = {items}"
    yield f"    let got: std.Result<Probe, Error> = match move {result} {{ .Ok(v) => .Ok(v.value), .Err(e) => .Err(e) }}"
    yield f"    assert want(got, {kind}, bytes, {text})"


def stream(name, reader, rows):
    yield f"    let stream: StreamDeserializer<{reader}, {name}> = de__StreamDeserializer__de__R__T__new<{reader}, {name}>(move reader)"
    for step in range(STEPS):
        offset, value = next(rows).split("|", 1)
        yield f"    let item{step}: Option<std.Result<{name}, Error>> = de__StreamDeserializer__de__R__T__next<{reader}, {name}>(mut stream)"
        yield f"    assert stream.offset == {offset}u64"
        if value == "-":
            yield f"    match item{step} {{ .None => (), _ => {{ assert false }} }}"
            continue
        kind, items, text = expected(value)
        yield f"    let bytes{step}: Vec<u8> = {items}"
        yield (f"    match move item{step} {{ .Some(.Ok(v)) => {{ let r: std.Result<Probe, Error> = .Ok(v.value)\n assert want(r, {kind}, bytes{step}, {text}) }}, "
               f".Some(.Err(e)) => {{ let r: std.Result<Probe, Error> = .Err(e)\n assert want(r, {kind}, bytes{step}, {text}) }}, .None => {{ assert false }} }}")


def cases(rows):
    from_result = "(match (try {}) {{ .Ok(v) => .Ok(v), .Err(e) => .Err(e.value) }})"
    for kind, name, inputs in (("str", "PStr", TEXTS), ("slice", "PSlice", RAW)):
        reader = "StrRead" if kind == "str" else "SliceRead"
        for i, value in enumerate(inputs):
            raw = value.encode() if kind == "str" else value
            data = "[" + ", ".join(f"{b}u8" for b in raw) + "]"
            source = f"    let text: str = {blood_string(value)}" if kind == "str" else f"    let data: Vec<u8> = {data}"
            yield f'test "{kind} {i}" {{\n{source}'
            argument = "text" if kind == "str" else "data"
            yield f"    let out: std.Result<{name}, Error> = " + from_result.format(f"from_{kind}<{name}>({argument})")
            yield from check(name, "out", next(rows))
            yield f'}}\ntest "{kind} stream {i}" {{\n    let data: Vec<u8> = {data}'
            inner = "SliceRead { baFull_slice: writable(mut data), baLen_slice: data_len, index: 0 }"
            yield "    let data_len: u64 = data.len()"
            yield f"    let reader: {reader} = " + (f"StrRead {{ delegate: {inner} }}" if kind == "str" else inner)
            yield from stream(name, reader, rows)
            yield "}"
    for i, events in enumerate(EVENTS):
        items = "[" + ", ".join(f"{v}i32" for v in events) + "]"
        calls, value = next(rows).split("|", 1)
        yield f'test "reader {i}" {{\n    let events: Vec<i32> = {items}'
        yield "    let out: std.Result<PIo, Error> = " + from_result.format("from_reader<Feed, PIo>(move Feed { events: move events, calls: 0 })")
        yield from check("PIo", "out", value)
        yield f'}}\ntest "reader stream {i}" {{\n    let events: Vec<i32> = {items}'
        yield "    let reader: IoRead<Feed> = read__IoRead_R__new<Feed>(move Feed { events: move events, calls: 0 })"
        yield from stream("PIo", "IoRead<Feed>", rows)
        yield f"    assert stream.de.read.iter.iter.inner.calls == {next(rows)}u64\n}}"


def rust_bytes(value):
    return "&[" + ", ".join(f"{b}u8" for b in value) + "]"


def oracle(root):
    source = ORACLE.replace("&[TEXTS]", "&[" + ", ".join("std::str::from_utf8(%s).unwrap()" % rust_bytes(t.encode()) for t in TEXTS) + "]")
    source = source.replace("&[RAW]", "&[" + ", ".join(rust_bytes(b) for b in RAW) + "]")
    source = source.replace("&[EVENTS]", "&[" + ", ".join("&" + str(e) for e in EVENTS) + "]").replace("STEPS", str(STEPS))
    (root / "Cargo.toml").write_text(
        '[package]\nname="from_probe"\nversion="0.1.0"\nedition="2021"\n'
        f'[dependencies]\nserde="1"\nserde_json={{path={json.dumps(str(JSON_ROOT))}}}\n'
    )
    (root / "src").mkdir()
    (root / "src/main.rs").write_text(source)
    return subprocess.check_output(["cargo", "+" + poll.TOOLCHAIN, "run", "--quiet"], cwd=root, text=True).splitlines()


@unittest.skipUnless((JSON_ROOT / "Cargo.toml").is_file() and installed(), "requires JSON and Blood")
class FromInput(unittest.TestCase):
    def test_inputs_match_serde_json(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = iter(oracle(root))
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, JSON_ROOT / "Cargo.toml", port], check=True, env=env, stdout=subprocess.DEVNULL)
            wrappers = [line for pair in (("PStr", "StrRead"), ("PSlice", "SliceRead"), ("PIo", "IoRead<Feed>")) for line in wrapper(*pair)]
            (port / "from_test.blood").write_text("\n".join([poll.WITNESS, PROBE, *wrappers, *cases(rows)]))
            self.assertEqual(list(rows), [])
            result = subprocess.run(
                ["blood", "test", "--json", "--db", root / "native.db", "--engine", "native"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            try:
                report = json.loads(result.stdout)
            except json.JSONDecodeError:
                self.fail(result.stdout[:3000] + result.stderr[:800])
            failures = [
                {"name": choice.get("name"), "refusal": choice.get("refusal"),
                 "observation": choice.get("observation")}
                for choice in report.get("choices", [])
                if choice.get("refusal") or (choice.get("observation") or {}).get("stop") != "Complete"
            ]
            self.assertEqual(result.returncode, 0, json.dumps(failures, ensure_ascii=False)[:12000] + result.stderr[:800])
            self.assertEqual(report["executed"], 2 * (len(TEXTS) + len(RAW) + len(EVENTS)))
            self.assertEqual(report["passed"], report["executed"])


if __name__ == "__main__":
    unittest.main()
