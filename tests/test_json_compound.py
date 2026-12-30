import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
JSON_ROOT = Path(os.environ.get("BLOOD_ANYTHING_SERDE_JSON", ROOT.parent / "clones/json"))

# Rust trait, constructor suffix, extra arguments, generated end suffix.
CASES = [
    ("Seq", "seq", "", ""),
    ("Tuple", "tuple", "", "_2"),
    ("TupleStruct", "tuple_struct", '"T", ', "_3"),
    ("TupleVariant", "tuple_variant", '"T", 0u32, "V", ', "_4"),
    ("Map", "map", "", "_5"),
    ("Struct", "struct", '"T", ', "_6"),
    ("StructVariant", "struct_variant", '"T", 0u32, "V", ', "_7"),
]

RUST_SINK = r"""
use serde::Serializer;
use std::io::{self, Write};

#[derive(Default)]
struct Sink { bytes: Vec<u8>, calls: usize, fail_at: usize }

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.calls += 1;
        if self.calls == self.fail_at {
            if buf.len() > 1 { self.bytes.push(buf[0]); }
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "stop"));
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}
"""

ORACLE = RUST_SINK + r"""
fn main() {
    for fail_at in 0..=14 {
        let mut sink = Sink { fail_at, ..Default::default() };
        let mut s = serde_json::Serializer::with_formatter(&mut sink, serde_json::ser::FORMATTER);
        let stage = match s.CONSTRUCTOR {
            Ok(compound) => match serde::ser::TRAIT::end(compound) {
                Ok(()) => 0,
                Err(e) => {
                    assert_eq!(e.io_error_kind(), Some(io::ErrorKind::BrokenPipe));
                    2
                }
            },
            Err(e) => {
                assert_eq!(e.io_error_kind(), Some(io::ErrorKind::BrokenPipe));
                1
            }
        };
        println!("{} {} {} {:?}", fail_at, stage, sink.calls, sink.bytes);
    }
}
"""

BLOOD_SINK = r"""namespace baport

struct Sink { bytes: Vec<u8>, calls: u64, fail_at: u64 }

impl BaTrait_core_io_Write for Sink {
    fn write_all(mut s: Self, bytes: [u8]) -> std.Result<(), BaIoError> {
        s.calls += 1
        if s.calls == s.fail_at {
            if bytes.len() > 1 { s.bytes.push(bytes[0]) }
            return .Err(BaIoError { kind: .BrokenPipe, message: "stop" })
        }
        for b in bytes { s.bytes.push(b) }
        .Ok(())
    }
}

fn checkError(e: Error) -> bool {
    match e.err.code { .Io { field0: io } => io.message == "stop" && match io.kind {
        .BrokenPipe => true, _ => false
    }, _ => false }
}

"""

BLOOD = BLOOD_SINK + r"""
struct FieldProvider {}

impl BaLoan_Ext_serde__Serialize__serialize_MapKeySerializer<str, Serializer<Sink, CompactFormatter>, Error> for FieldProvider {
    fn run(value: str, mut loan: Serializer<Sink, CompactFormatter>) -> std.Result<(), Error> {
        match (try ser__MapKeySerializer__a__W__F__serialize_str<Sink, CompactFormatter>(mut loan, value)) {
            .Ok(v) => .Ok(v), .Err(e) => .Err(e.value)
        }
    }
}

impl BaLoan_Ext_serde__Serialize__serialize_Ref<bool, Serializer<Sink, CompactFormatter>, Error> for FieldProvider {
    fn run(value: bool, mut loan: Serializer<Sink, CompactFormatter>) -> std.Result<(), Error> {
        match (try __a_mut_ser__Serializer_W__F__serialize_bool<Sink, CompactFormatter>(mut loan, value)) {
            .Ok(v) => .Ok(v), .Err(e) => .Err(e.value)
        }
    }
}

struct KeyProvider {}

impl BaLoan_Ext_serde__Serialize__serialize_MapKeySerializer<bool, Serializer<Sink, CompactFormatter>, Error> for KeyProvider {
    fn run(value: bool, mut loan: Serializer<Sink, CompactFormatter>) -> std.Result<(), Error> {
        match (try ser__MapKeySerializer__a__W__F__serialize_bool<Sink, CompactFormatter>(mut loan, value)) {
            .Ok(v) => .Ok(v), .Err(e) => .Err(e.value)
        }
    }
}

test "direct default override and specialized dispatch" {
    let sink = Sink { bytes: [], calls: 0, fail_at: 0 }
    let compact = CompactFormatter {}
    assert (try begin_array<CompactFormatter, Sink>(mut compact, mut sink)).ok().is_some()
    assert (try ser__PrettyFormatter__a__begin_array<Sink>(mut ser__PrettyFormatter__a__new(), mut sink)).ok().is_some()
    assert BaMethod_begin_array.run<BaWitness<CompactFormatter, Sink>>(mut compact, mut sink).ok().is_some()
    assert sink.calls == 3
    let expected: Vec<u8> = [91u8, 91u8, 91u8]
    assert sink.bytes == expected
}
"""


def generate_tests(oracle):
    yield BLOOD
    for trait, method, args, suffix in CASES:
        for length in (0, 1):
            pretty = trait.endswith("Variant") and length == 1
            formatter = "PrettyFormatter" if pretty else "CompactFormatter"
            rust_len = str(length)
            blood_len = str(length) + "u64"
            if method in ("seq", "map"):
                rust_len = "None" if length else "Some(0)"
                blood_len = "Option<u64>.None" if length else "Option<u64>.Some(0)"
            source = (ORACLE.replace("FORMATTER", "PrettyFormatter::new()" if pretty else formatter)
                      .replace("CONSTRUCTOR", f"serialize_{method}({args}{rust_len})")
                      .replace("TRAIT", "Serialize" + trait))
            (oracle / "src/main.rs").write_text(source)
            rows = subprocess.check_output(["cargo", "run", "--quiet"], cwd=oracle, text=True)
            init = "ser__PrettyFormatter__a__new()" if pretty else "CompactFormatter {}"
            types = f"Sink, {formatter}, BaWitness<{formatter}, Sink>"
            tag = "First" if length else "Empty"
            for row in rows.splitlines():
                fail_at, stage, calls, data = row.split(" ", 3)
                if fail_at != "0" and stage == "0":
                    break
                expected = ", ".join(f"{b}u8" for b in json.loads(data))
                yield f"""
test "{trait} length {length} failure {fail_at}" {{
    let s = Serializer<Sink, {formatter}> {{
        writer: Sink {{ bytes: [], calls: 0, fail_at: {fail_at} }},
        formatter: {init}
    }}
    let stage: u64 = match (try __a_mut_ser__Serializer_W__F__serialize_{method}<{types}>(mut s, {args}{blood_len})) {{
        .Err(e) => {{ assert checkError(e.value); 1u64 }}
        .Ok(state) => {{
            assert match state {{ .{tag} => true, _ => false }}
            match (try ser__Compound__a__W__F__end{suffix}<{types}>(mut s, move state)) {{
                .Ok(_) => 0u64
                .Err(e) => {{ assert checkError(e.value); 2u64 }}
            }}
        }}
    }}
    assert stage == {stage}
    assert s.writer.calls == {calls}
    let expected: Vec<u8> = [{expected}]
    assert s.writer.bytes == expected
}}
"""



def generate_updates(oracle):
    # Try another element after the failed write. In particular an error
    # while serializing the value must leave the separator state advanced.
    for trait, method, args, suffix in CASES:
        length = "None" if trait in ("Seq", "Map") else "2"
        constructor = f"serialize_{method}({args}{length})"
        op = "serialize_element" if trait in ("Seq", "Tuple") else "serialize_field"
        if trait == "Map":
            op = "serialize_key"
        key = '"key", ' if trait.startswith("Struct") else ""
        rust_call = f"serde::ser::Serialize{trait}::{op}(&mut c, {key}&true)"
        rust_retry = rust_call.replace("&true", "&false")
        extra = "serde::ser::SerializeMap::serialize_value(&mut c, &true).unwrap();" if trait == "Map" else ""
        body = f"""
        let mut c = s.{constructor}.unwrap();
        let stage = match {rust_call} {{
            Ok(()) => 0,
            Err(e) => {{
                assert_eq!(e.io_error_kind(), Some(io::ErrorKind::BrokenPipe));
                1
            }}
        }};
        {rust_retry}.unwrap();
        {extra}
        serde::ser::Serialize{trait}::end(c).unwrap();
        """
        start = ORACLE.index("let stage")
        end = ORACLE.index("println!")
        source = (ORACLE[:start] + body + ORACLE[end:]).replace("FORMATTER", "CompactFormatter")
        # Skip failures in the constructor (covered separately).
        first = 7 if trait.endswith("Variant") else 2
        writes = 5 if key else 3 if trait == "Map" else 1
        failures = [0, *range(first, first + writes)]
        source = source.replace("0..=14", str(failures))
        (oracle / "src/main.rs").write_text(source)
        rows = subprocess.check_output(["cargo", "run", "--quiet"], cwd=oracle, text=True)
        types = "Sink, CompactFormatter, BaWitness<CompactFormatter, Sink>"
        item_types = "Sink, CompactFormatter, bool, BaWitness<CompactFormatter, Sink>"
        blood_len = "Option<u64>.None" if length == "None" else "2u64"
        overload = "_2" if trait in ("Tuple", "TupleVariant") else ""
        if key:
            overload = "_3" if trait == "Struct" else "_4"
        provider = "KeyProvider" if trait == "Map" else "FieldProvider"
        call = f"ser__Compound__a__W__F__{op}{overload}<{item_types}, {provider}>"
        value = ""
        if trait == "Map":
            value = f"assert (try ser__Compound__a__W__F__serialize_value<{item_types}, FieldProvider>(mut s, true, mut state)).ok().is_some()"
        for row in rows.splitlines():
            fail_at, stage, calls, data = row.split(" ", 3)
            expected = ", ".join(f"{b}u8" for b in json.loads(data))
            yield f"""
test "{trait} retry after failure {fail_at}" {{
    let s = Serializer<Sink, CompactFormatter> {{
        writer: Sink {{ bytes: [], calls: 0, fail_at: {fail_at} }},
        formatter: CompactFormatter {{}}
    }}
    let state = (try __a_mut_ser__Serializer_W__F__serialize_{method}<{types}>(mut s, {args}{blood_len})).ok() ?? State.Empty
    assert match state {{ .First => true, _ => false }}
    let stage: u64 = match (try {call}(mut s, {key}true, mut state)) {{
        .Ok(_) => 0u64, .Err(e) => {{ assert checkError(e.value); 1u64 }}
    }}
    assert stage == {stage}
    assert match state {{ .Rest => true, _ => false }}
    assert (try {call}(mut s, {key}false, mut state)).ok().is_some()
    {value}
    assert (try ser__Compound__a__W__F__end{suffix}<{types}>(mut s, move state)).ok().is_some()
    assert s.writer.calls == {calls}
    let expected: Vec<u8> = [{expected}]
    assert s.writer.bytes == expected
}}
"""


def generate_byte_arrays(oracle):
    source = RUST_SINK + r"""
fn check<F: serde_json::ser::Formatter + Default>(pretty: bool, data: &[u8]) {
    for fail_at in 0..=24 {
        let mut sink = Sink { fail_at, ..Default::default() };
        let mut s = serde_json::Serializer::with_formatter(&mut sink, F::default());
        let result = s.serialize_bytes(data);
        if let Err(e) = &result {
            assert_eq!(e.io_error_kind(), Some(io::ErrorKind::BrokenPipe));
        } else if fail_at != 0 {
            break;
        }
        // The same PrettyFormatter may retain an unfinished indentation level.
        s.serialize_bytes(&[7]).unwrap();
        println!("{} {} {} {} {} {:?}", pretty, data.len(), fail_at,
                 result.is_err(), sink.calls, sink.bytes);
    }
}
fn main() {
    for data in [&[][..], &[0, 10, 255][..]] {
        check::<serde_json::ser::CompactFormatter>(false, data);
        check::<serde_json::ser::PrettyFormatter>(true, data);
    }
}
"""
    (oracle / "src/main.rs").write_text(source)
    rows = subprocess.check_output(["cargo", "run", "--quiet"], cwd=oracle, text=True)
    for row in rows.splitlines():
        pretty, length, fail_at, failed, calls, data = row.split(" ", 5)
        fmt = "PrettyFormatter" if pretty == "true" else "CompactFormatter"
        init = "ser__PrettyFormatter__a__new()" if pretty == "true" else "CompactFormatter {}"
        values = "" if length == "0" else "0u8, 10u8, 255u8"
        expected = ", ".join(f"{b}u8" for b in json.loads(data))
        types = f"Sink, {fmt}, BaWitness<{fmt}, Sink>"
        default = f"write_byte_array<{fmt}, Sink, BaWitness<{fmt}, Sink>>"
        caller = f"__a_mut_ser__Serializer_W__F__serialize_bytes<{types}>"
        yield f"""
test "bytes {fmt} length {length} failure {fail_at}" {{
    let data: Vec<u8> = [{values}]
    let retryData: Vec<u8> = [7u8]
    let expected: Vec<u8> = [{expected}]
    let sink = Sink {{ bytes: [], calls: 0, fail_at: {fail_at} }}
    let formatter = {init}
    let direct = (try {default}(mut formatter, mut sink, data)).ok().is_none()
    assert direct == {failed}
    assert (try {default}(mut formatter, mut sink, retryData)).ok().is_some()
    assert sink.calls == {calls}
    assert sink.bytes == expected
    let s = Serializer<Sink, {fmt}> {{
        writer: Sink {{ bytes: [], calls: 0, fail_at: {fail_at} }},
        formatter: {init}
    }}
    let failed = match (try {caller}(mut s, data)) {{
        .Ok(_) => false, .Err(e) => {{ assert checkError(e.value); true }}
    }}
    assert failed == {failed}
    assert (try {caller}(mut s, retryData)).ok().is_some()
    assert s.writer.calls == {calls}
    assert s.writer.bytes == expected
}}
"""


def generate_owned_writers(oracle):
    source = RUST_SINK + r"""
struct Payload;
impl serde::Serialize for Payload {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bytes(&[10, 255])
    }
}
impl Drop for Sink {
    fn drop(&mut self) {
        print!("{} {} {:?} ", self.fail_at, self.calls, self.bytes);
    }
}
fn main() {
    for pretty in [false, true] {
        for fail_at in 0..=16 {
            let sink = Sink { bytes: Vec::new(), calls: 0, fail_at };
            let result = if pretty {
                serde_json::to_writer_pretty(sink, &Payload)
            } else {
                serde_json::to_writer(sink, &Payload)
            };
            if let Err(e) = &result {
                assert_eq!(e.io_error_kind(), Some(io::ErrorKind::BrokenPipe));
            }
            println!("{} {}", pretty, result.is_err());
        }
    }
}
"""
    (oracle / "src/main.rs").write_text(source)
    rows = subprocess.check_output(["cargo", "run", "--quiet"], cwd=oracle, text=True)
    yield "\nstruct Payload { expected: Vec<u8>, calls: u64 }\n"
    for fmt in ("CompactFormatter", "PrettyFormatter"):
        yield f"""
struct {fmt}Provider {{}}
impl BaLoan_Ext_serde__Serialize__serialize_Ref<Payload, Serializer<Sink, {fmt}>, Error> for {fmt}Provider {{
    fn run(value: Payload, mut loan: Serializer<Sink, {fmt}>) -> std.Result<(), Error> {{
        let data: Vec<u8> = [10u8, 255u8]
        let result = try __a_mut_ser__Serializer_W__F__serialize_bytes<Sink, {fmt}, BaWitness<{fmt}, Sink>>(mut loan, data)
        assert loan.writer.calls == value.calls
        assert loan.writer.bytes == value.expected
        match result {{ .Ok(v) => .Ok(v), .Err(e) => .Err(e.value) }}
    }}
}}
"""
    for row in rows.splitlines():
        fail_at, calls, tail = row.split(" ", 2)
        data, pretty, failed = tail.rsplit(" ", 2)
        if failed == "false" and fail_at != "0":
            continue
        expected = ", ".join(f"{b}u8" for b in json.loads(data))
        caller = "to_writer_pretty" if pretty == "true" else "to_writer"
        provider = "PrettyFormatterProvider" if pretty == "true" else "CompactFormatterProvider"
        yield f"""
test "owned {caller} failure {fail_at}" {{
    let sink = Sink {{ bytes: [], calls: 0, fail_at: {fail_at} }}
    let payload = Payload {{ expected: [{expected}], calls: {calls} }}
    let failed = match (try {caller}<Sink, Payload, {provider}>(move sink, payload)) {{
        .Ok(_) => false, .Err(e) => {{ assert checkError(e.value); true }}
    }}
    assert failed == {failed}
}}
"""


def generate_vector_writers(oracle):
    (oracle / "src/main.rs").write_text(r"""
struct Bytes(Vec<u8>, bool);
impl serde::Serialize for Bytes {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let ok = s.serialize_bytes(&self.0)?;
        if self.1 { Err(serde::ser::Error::custom("stop")) } else { Ok(ok) }
    }
}
fn main() {
    for pretty in [false, true] {
        for length in [0, 2, 50] {
            let mut data = Bytes(vec![255; length], false);
            let encode = if pretty { serde_json::to_vec_pretty } else { serde_json::to_vec };
            let encode_text = if pretty { serde_json::to_string_pretty } else { serde_json::to_string };
            let bytes = encode(&data).unwrap();
            assert_eq!(encode_text(&data).unwrap().as_bytes(), &bytes);
            println!("{pretty} {length} {bytes:?}");
            data.1 = true;
            assert_eq!(encode(&data).unwrap_err().to_string(), "stop");
            assert_eq!(encode_text(&data).unwrap_err().to_string(), "stop");
        }
    }
    let text = "漢字 café 𝄞";
    assert_eq!(serde_json::to_string(text).unwrap(), format!("\"{text}\""));
    assert_eq!(serde_json::to_string_pretty(text).unwrap(), format!("\"{text}\""));
}
""")
    rows = subprocess.check_output(["cargo", "run", "--quiet"], cwd=oracle, text=True)
    yield """
struct Bytes { data: Vec<u8>, failAfter: bool }
impl BaTrait_core_io_Write for Vec<u8> {
    fn write_all(mut s: Self, bytes: [u8]) -> std.Result<(), BaIoError> {
        for b in bytes { s.push(b) }
        .Ok(())
    }
}
"""
    for fmt in ("CompactFormatter", "PrettyFormatter"):
        text_fn = "to_string_pretty" if fmt == "PrettyFormatter" else "to_string"
        yield f"""
struct {fmt}Text {{}}
impl BaLoan_Ext_serde__Serialize__serialize_Ref_borrowed<str, Serializer<Vec<u8>, {fmt}>, Error> for {fmt}Text {{
    fn run(value: str, mut loan: Serializer<Vec<u8>, {fmt}>) -> std.Result<(), Error> {{
        match (try __a_mut_ser__Serializer_W__F__serialize_str<Vec<u8>, {fmt}>(mut loan, value)) {{
            .Ok(v) => .Ok(v), .Err(e) => .Err(e.value)
        }}
    }}
}}
test "UTF-8 {text_fn}" {{
    let text = try {text_fn}<str, {fmt}Text>("漢字 café 𝄞")
    assert match text {{ .Ok(s) => s == "\\"漢字 café 𝄞\\"", .Err(_) => false }}
}}
impl BaLoan_Ext_serde__Serialize__serialize_Ref_borrowed<Bytes, Serializer<Vec<u8>, {fmt}>, Error> for {fmt}Provider {{
    fn run(value: Bytes, mut loan: Serializer<Vec<u8>, {fmt}>) -> std.Result<(), Error> {{
        let result = try __a_mut_ser__Serializer_W__F__serialize_bytes<Vec<u8>, {fmt}, BaWitness<{fmt}, Vec<u8>>>(mut loan, value.data)
        match result {{
            .Ok(v) => if value.failAfter {{
                .Err(Error {{ err: ErrorImpl {{ code: ErrorCode.Message {{ field0: "stop" }}, line: 0, column: 0 }} }})
            }} else {{ .Ok(v) }},
            .Err(e) => .Err(e.value)
        }}
    }}
}}
"""
    for row in rows.splitlines():
        pretty, length, data = row.split(" ", 2)
        expected = ", ".join(f"{b}u8" for b in json.loads(data))
        source = ", ".join(["255u8"] * int(length))
        caller = "to_vec_pretty" if pretty == "true" else "to_vec"
        text_fn = "to_string_pretty" if pretty == "true" else "to_string"
        expected_text = json.dumps(bytes(json.loads(data)).decode())
        fmt = "PrettyFormatter" if pretty == "true" else "CompactFormatter"
        yield f"""
test "borrowed {caller} length {length}" {{
    let input = Bytes {{ data: [{source}], failAfter: false }}
    let expected: Vec<u8> = [{expected}]
    let actual = try {caller}<Bytes, {fmt}Provider>(input)
    assert match actual {{ .Ok(bytes) => bytes == expected, .Err(_) => false }}
    let text = try {text_fn}<Bytes, {fmt}Provider>(input)
    assert match text {{ .Ok(s) => s == {expected_text}, .Err(_) => false }}
    input.failAfter = true
    let failed = try {caller}<Bytes, {fmt}Provider>(input)
    assert match failed {{
        .Ok(_) => false,
        .Err(e) => match e.value.err.code {{ .Message {{ field0: m }} => m == "stop", _ => false }}
    }}
    let textFailed = try {text_fn}<Bytes, {fmt}Provider>(input)
    assert match textFailed {{
        .Ok(_) => false,
        .Err(e) => match e.value.err.code {{ .Message {{ field0: m }} => m == "stop", _ => false }}
    }}
}}
"""


def map_fields(oracle):
    (oracle / "src/main.rs").write_text(r"""
use serde::ser::{SerializeMap, SerializeStruct};
use serde::Serializer;
struct Bad;
impl serde::Serialize for Bad {
    fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
        Err(serde::ser::Error::custom("bad field"))
    }
}
fn main() {
    let mut map = serde_json::value::Serializer.serialize_struct("Example", 3).unwrap();
    map.serialize_key("key").unwrap();
    map.serialize_value(&"old").unwrap();
    map.serialize_key("key").unwrap();
    map.serialize_value("old").unwrap();
    map.serialize_field("key", "new").unwrap();
    assert_eq!(map.serialize_field("absent", &Bad).unwrap_err().to_string(), "bad field");
    map.serialize_field("last", "done").unwrap();
    let value = SerializeStruct::end(map).unwrap();
    assert_eq!(value.as_object().unwrap().len(), 2);
    assert_eq!(value["key"], "new");
    assert_eq!(value["last"], "done");
}
""")
    subprocess.run(["cargo", "run", "--quiet"], cwd=oracle, check=True)
    return r"""
impl BaTrait_serde_Serialize for str {
    fn serialize_value__ser__MapKeySerializer(value: str, move s: MapKeySerializer_2) -> std.Result<str, Error> {
        match (try value__ser__MapKeySerializer_serialize_str(move s, value)) {
            .Ok(v) => .Ok(v), .Err(e) => .Err(e.value)
        }
    }
    fn serialize_value__ser__Serializer(value: str, move s: Serializer_2) -> std.Result<Value, Error> {
        match (try value__ser__Serializer_serialize_str(move s, value)) {
            .Ok(v) => .Ok(v), .Err(e) => .Err(e.value)
        }
    }
}

struct Bad {}
impl BaTrait_serde_Serialize for Bad {
    fn serialize_value__ser__MapKeySerializer(value: Bad, move s: MapKeySerializer_2) -> std.Result<str, Error> {
        .Err(Error { err: ErrorImpl { code: ErrorCode.Message { field0: "bad field" }, line: 0, column: 0 } })
    }
    fn serialize_value__ser__Serializer(value: Bad, move s: Serializer_2) -> std.Result<Value, Error> {
        .Err(Error { err: ErrorImpl { code: ErrorCode.Message { field0: "bad field" }, line: 0, column: 0 } })
    }
}

test "map default generic key concrete text and retry" {
    let m = SerializeMap.Map { map: map__Map_alloc__string__String__value__Value__new(), next_key: Option<str>.None }
    assert (try value__ser__SerializeMap_serialize_key<str>(mut m, "key")).ok().is_some()
    assert (try value__ser__SerializeMap_serialize_value<str>(mut m, "old")).ok().is_some()
    assert (try value__ser__SerializeMap_serialize_key__str(mut m, "key")).ok().is_some()
    assert (try value__ser__SerializeMap_serialize_value<str>(mut m, "old")).ok().is_some()
    assert (try value__ser__SerializeMap_serialize_field<str>(mut m, "key", "new")).ok().is_some()
    let failure = try value__ser__SerializeMap_serialize_field<Bad>(mut m, "absent", Bad {})
    assert match failure {
        .Err(e) => match e.value.err.code { .Message { field0: msg } => msg == "bad field", _ => false },
        .Ok(_) => false
    }
    assert match m { .Map { next_key: pending, .. } => pending.is_none() }
    assert (try value__ser__SerializeMap_serialize_field<str>(mut m, "last", "done")).ok().is_some()
    let result = try value__ser__SerializeMap_end_2(move m)
    assert match result {
        .Ok(v) => match v {
            .Object { field0: obj } => {
                assert map__Map_alloc__string__String__value__Value__len(obj) == 2
                let first = map__Map_alloc__string__String__value__Value__get(obj, "key")
                let last = map__Map_alloc__string__String__value__Value__get(obj, "last")
                assert match first { .Some(a) => match a { .String { field0: s } => s == "new", _ => false }, _ => false }
                match last { .Some(b) => match b { .String { field0: s } => s == "done", _ => false }, _ => false }
            },
            _ => false
        },
        .Err(_) => false
    }
}
"""


def generate_direct_loans(oracle):
    source = RUST_SINK + r"""
use serde::ser::SerializeMap;

struct Wrapped;
impl serde::Serialize for Wrapped {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_newtype_struct("Wrapped", &true)
    }
}

fn main() {
    for method in 0..5 {
        for fail_at in 0..=16 {
            let offset = usize::from(method >= 3);
            let mut sink = Sink {
                fail_at: if fail_at == 0 { 0 } else { fail_at + offset },
                ..Default::default()
            };
            let mut s = serde_json::Serializer::new(&mut sink);
            let result = match method {
                0 => s.serialize_some(&true),
                1 => s.serialize_newtype_struct("Wrapped", &true),
                2 => s.serialize_newtype_variant("Wrap", 0, "V", &true),
                3 => s.serialize_map(None).unwrap().serialize_key(&Some(true)),
                _ => s.serialize_map(None).unwrap().serialize_key(&Wrapped),
            };
            if let Err(e) = &result {
                assert_eq!(e.io_error_kind(), Some(io::ErrorKind::BrokenPipe));
            } else if fail_at != 0 {
                break;
            }
            println!("{} {} {} {} {:?}", method, fail_at, result.is_err(),
                     sink.calls - offset, &sink.bytes[offset..]);
        }
    }
}
"""
    (oracle / "src/main.rs").write_text(source)
    rows = subprocess.check_output(["cargo", "run", "--quiet"], cwd=oracle, text=True)
    for row in rows.splitlines():
        index, fail_at, failed, calls, data = row.split(" ", 4)
        key = int(index) >= 3
        prefix = "ser__MapKeySerializer__a__W__F__" if key else "__a_mut_ser__Serializer_W__F__"
        provider = "KeyProvider" if key else "FieldProvider"
        method, args = [
            ("some", ""),
            ("newtype_struct", '"Wrapped", '),
            ("newtype_variant", '"Wrap", 0u32, "V", '),
        ][int(index) % 3]
        if method == "newtype_variant":
            provider = "BaWitness<CompactFormatter, Sink>, " + provider
        expected = ", ".join(f"{b}u8" for b in json.loads(data))
        yield f"""
test "direct loan {index} failure {fail_at}" {{
    let s = Serializer<Sink, CompactFormatter> {{
        writer: Sink {{ bytes: [], calls: 0, fail_at: {fail_at} }},
        formatter: CompactFormatter {{}}
    }}
    let failed = match (try {prefix}serialize_{method}<Sink, CompactFormatter, bool, {provider}>(mut s, {args}true)) {{
        .Ok(_) => false, .Err(e) => {{ assert checkError(e.value); true }}
    }}
    assert failed == {failed}
    assert s.writer.calls == {calls}
    let expected: Vec<u8> = [{expected}]
    assert s.writer.bytes == expected
}}
"""


@unittest.skipUnless((JSON_ROOT / "Cargo.toml").exists() and shutil.which("blood"), "requires serde_json and Blood")
class Compound(unittest.TestCase):
    def test_split_loan_guards(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "control"
            dep = source / "dep"
            for crate in (source, dep):
                (crate / "src").mkdir(parents=True)
                (crate / "Cargo.toml").write_text(
                    f'[package]\nname="{crate.name}"\nversion="0.1.0"\nedition="2021"\n'
                )
            with (source / "Cargo.toml").open("a") as manifest:
                manifest.write('[dependencies]\ndep={path="dep"}\n')
            (dep / "src/lib.rs").write_text(r"""
pub trait SendValue {
    fn send<S>(&self, target: S) -> Result<(), u8>;
}
pub trait Apply {
    fn update<T>(&mut self, value: &T) -> Result<(), u8>;
    fn observe(&mut self);
    fn repeat<T>(&mut self, value: &T) -> Result<(), u8> {
        match self.update(value) {
            Ok(()) => self.update(value),
            Err(e) => Err(e),
        }
    }
    fn extra<T>(&mut self, value: &T) -> Result<(), u8> {
        self.observe();
        self.update(value)
    }
    fn swallow<T>(&mut self, value: &T) -> Result<(), u8> {
        let _ = self.update(value);
        self.update(value)
    }
}
""")
            (source / "src/lib.rs").write_text(r"""
use dep::Apply;
pub struct Holder<W> { pub inner: W }
pub fn wrap<W>(raw: W) -> Holder<W> { Holder { inner: raw } }
pub fn inspect<W>(raw: W) -> Holder<W> {
    assert!(std::mem::size_of::<W>() > 0);
    Holder { inner: raw }
}
pub fn forward<W, T: dep::SendValue>(writer: W, value: &T) -> Result<(), u8> {
    let mut out = wrap(writer);
    value.send(&mut out)
}
pub fn observe_type<W, T: dep::SendValue>(writer: W, value: &T) -> Result<(), u8> {
    let mut out = inspect(writer);
    value.send(&mut out)
}
pub fn preserve<T: dep::SendValue>(value: &T) -> Vec<u8> {
    let mut storage = Vec::new();
    let _ = forward(&mut storage, value);
    storage
}
pub fn type_dependent<T: dep::SendValue>(value: &T) -> Vec<u8> {
    let mut storage = Vec::new();
    let _ = observe_type(&mut storage, value);
    storage
}
pub struct Dropping<W> { pub inner: W }
impl<W> Drop for Dropping<W> {
    fn drop(&mut self) { println!("dropping"); }
}
pub fn dropping<W, T: dep::SendValue>(writer: W, value: &T) -> Result<(), u8> {
    let mut out = Dropping { inner: writer };
    value.send(&mut out)
}
pub fn reuse<W, T: dep::SendValue>(writer: W, value: &T) -> Result<(), u8> {
    let mut out = Holder { inner: writer };
    value.send(&mut out)?;
    value.send(&mut out)
}
pub struct Counter { pub count: u8 }
impl Apply for Counter {
    fn observe(&mut self) { self.count = 9; }
    fn update<T>(&mut self, _: &T) -> Result<(), u8> {
        self.count = 3;
        Ok(())
    }
}
pub fn side_effect<T>(counter: &mut Counter, value: &T) -> Result<(), u8> {
    Apply::extra(counter, value)
}
pub fn computed(counter: &mut Counter, value: &[&u8]) -> Result<(), u8> {
    Apply::repeat(counter, value[0])
}
pub enum Step { Start, Next }
pub enum Loan<'a> { Held { counter: &'a mut Counter, step: Step } }
pub enum Guard<'a> { Held { counter: &'a mut Counter, step: Step } }

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        let Guard::Held { counter, .. } = self;
        counter.count = 99;
    }
}

pub fn guarded(c: &mut Counter) -> Result<Guard<'_>, u8> {
    Ok(Guard::Held { counter: c, step: Step::Start })
}

pub fn foreign<'a>(_c: &'a mut Counter, other: &'a mut Counter) -> Result<Loan<'a>, u8> {
    Ok(Loan::Held { counter: other, step: Step::Start })
}

impl Apply for Loan<'_> {
    fn observe(&mut self) {
        match self { Loan::Held { counter, .. } => counter.count = 9 }
    }
    fn update<T>(&mut self, _value: &T) -> Result<(), u8> {
        match self {
            Loan::Held { counter, step } => {
                *step = Step::Next;
                counter.count = 3;
                Ok(())
            }
        }
    }
}

pub fn twice<T>(loan: &mut Loan<'_>, value: &T) -> Result<(), u8> {
    Apply::repeat(loan, value)
}

pub fn effect<T>(loan: &mut Loan<'_>, value: &T) -> Result<(), u8> {
    Apply::extra(loan, value)
}

pub fn ignored<T>(loan: &mut Loan<'_>, value: &T) -> Result<(), u8> {
    Apply::swallow(loan, value)
}
""")
            port = root / "port"
            subprocess.run([sys.executable, ROOT / "skills/blood-anything/scripts/ba.py",
                            "translate", "--rustc", source / "Cargo.toml", port],
                           check=True, stdout=subprocess.DEVNULL)
            text = (port / "port.blood").read_text()
            self.assertIn("pub fn twice<T>", text)
            self.assertIn("pub fn preserve<T,", text)
            for name in ("guarded", "foreign", "effect", "ignored", "dropping", "reuse", "type_dependent"):
                self.assertIn(f"// TODO {name} at", text)
            self.assertRegex(text, r"// TODO computed at .*computed default argument")
            for name in ("effect", "ignored", "side_effect"):
                self.assertRegex(text, rf"// TODO {name} at .*unproven fallible state default")

    def test_compound(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            port = root / "port"
            subprocess.run([sys.executable, ROOT / "skills/blood-anything/scripts/ba.py",
                            "translate", "--rustc", JSON_ROOT / "Cargo.toml", port],
                           check=True, stdout=subprocess.DEVNULL)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                '[package]\nname = "compound-check"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\nserde = "1"\nserde_json = { path = "' + JSON_ROOT.as_posix() + '" }\n'
            )
            tests = "".join(generate_tests(oracle)) + "".join(generate_updates(oracle))
            tests += "".join(generate_direct_loans(oracle))
            tests += "".join(generate_byte_arrays(oracle))
            tests += "".join(generate_owned_writers(oracle))
            tests += "".join(generate_vector_writers(oracle))
            tests += map_fields(oracle)
            (port / "compound.blood").write_text(tests)
            result = subprocess.run(["blood", "--db", str(root / "db"), "test", "--engine", "native", "compound.blood"],
                                    cwd=port, capture_output=True, text=True,
                                    env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"))
            report = result.stdout + result.stderr
            self.assertEqual(result.returncode, 0, report)
            count = tests.count('\ntest "')
            self.assertIn(f"executed={count} passed={count} ", report)


if __name__ == "__main__":
    unittest.main()
