"""Compare JSON visitor dispatch, exclusive cursor state and overlapping errors."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

from test_json_mapkey_bool import (
    CLI, JSON_ROOT, TOOLCHAIN, WITNESS, blood_string, installed, lane, rust_vec,
)

METHODS = {
    "deserialize_any": "",
    "deserialize_seq": "",
    "deserialize_map": "",
    "deserialize_tuple": "1, ",
    "deserialize_tuple_struct": '"S", 1, ',
    "deserialize_struct": '"S", ["x"], ',
    "tuple_variant": "1, ",
    "struct_variant": '["x"], ',
    "deserialize_bytes": "",
    "deserialize_byte_buf": "",
    "key_deserialize_bytes": "",
    "key_deserialize_byte_buf": "",
}
INPUTS = [
    b"[]", b"  [true]x", b"[false, true]", b"[\ntrue", b"[truX]", b"[",
    b"{}", b" { \n }x", b'{"x":1}', b"{", b" ", b"true", b'"raw"', b'"a\\nb"', b'""',
]

PROBE = r"""
/// Compare the visitor output, depth counter and byte offset.
pub fn probe_cursors() {
    use serde::de::VariantAccess as _;
    use serde::Deserializer as _;
    #[derive(Copy, Clone)]
    struct Visitor(bool);
    impl<'de> serde::de::Visitor<'de> for Visitor {
        type Value = Vec<u8>;
        fn expecting(&self, out: &mut core::fmt::Formatter) -> core::fmt::Result {
            out.write_str("container")
        }
        fn visit_bool<E>(self, v: bool) -> core::result::Result<Vec<u8>, E> {
            Ok(alloc::vec![u8::from(v)])
        }
        fn visit_bytes<E>(self, bytes: &[u8]) -> core::result::Result<Vec<u8>, E> {
            let mut out = alloc::vec![33];
            out.extend_from_slice(bytes);
            Ok(out)
        }
        fn visit_borrowed_bytes<E>(self, bytes: &'de [u8]) -> core::result::Result<Vec<u8>, E> {
            let mut out = alloc::vec![44];
            out.extend_from_slice(bytes);
            Ok(out)
        }
        fn visit_str<E>(self, _: &str) -> core::result::Result<Vec<u8>, E> {
            Ok(alloc::vec![55])
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A)
            -> core::result::Result<Vec<u8>, A::Error> {
            if self.0 { return Err(serde::de::Error::custom("visitor failed")); }
            let item = seq.next_element::<bool>()?;
            Ok(alloc::vec![11, item.map_or(2, u8::from)])
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, _: A)
            -> core::result::Result<Vec<u8>, A::Error> {
            if self.0 { return Err(serde::de::Error::custom("visitor failed")); }
            Ok(alloc::vec![22])
        }
    }
    let inputs: &[&[u8]] = &[INPUTS];
    for input in inputs {
        for reject in [false, true] {
            let visitor = Visitor(reject);
            for index in 0..METHOD_COUNT {
                let mut de = Deserializer::from_slice(input);
                let result = match index {
                    CALLS
                    _ => unreachable!(),
                };
                let value = match result {
                    Ok(bytes) => alloc::format!("{bytes:?}"),
                    Err(error) => alloc::format!("!{error}"),
                };
                std::println!("{}|{}|{value}", de.read.byte_offset(), de.remaining_depth);
            }
        }
    }
}
"""

SEQUENCE = """
    let access = SeqAccessView { de: input.clone(), first: initial }
    let item = try de__SeqAccess__a__R__next_element_seed<CopyBytes, bool, Seed>(mut access, move Seed {})
    input = move access.de
    match move item {
        .Ok(value) => {
            let flag: u8 = match value { .None => 2u8, .Some(b) => if b { 1u8 } else { 0u8 } }
            .Ok([11u8, flag])
        },
        .Err(err) => .Err(err.value)
    }
"""


def oracle(root):
    source = root / "json"
    shutil.copytree(JSON_ROOT, source, ignore=shutil.ignore_patterns("target", ".git"))
    calls = []
    for index, (method, args) in enumerate(METHODS.items()):
        receiver = "VariantAccess::new(&mut de)" if method.endswith("_variant") else "de"
        if method.startswith("key_"):
            method = method.removeprefix("key_")
            receiver = "(MapKey { de: &mut de })"
        args = args.replace('["x"]', '&["x"]')
        calls.append(f"{index} => {receiver}.{method}({args}visitor),")
    probe = PROBE.replace("CALLS", "\n".join(calls))
    probe = probe.replace("METHOD_COUNT", str(len(METHODS)))
    probe = probe.replace("INPUTS", ", ".join(map(rust_vec, INPUTS)))
    with (source / "src/de.rs").open("a") as stream:
        stream.write(probe)
    with (source / "src/lib.rs").open("a") as stream:
        stream.write("\n#[doc(hidden)] pub use de::probe_cursors;\n")
    (root / "Cargo.toml").write_text(
        '[package]\nname="cursor_probe"\nversion="0.1.0"\nedition="2021"\n'
        '[dependencies]\nserde_json={path="json"}\n'
    )
    (root / "src").mkdir()
    (root / "src/main.rs").write_text("fn main() { serde_json::probe_cursors(); }")
    return subprocess.check_output(
        ["cargo", "+" + TOOLCHAIN, "run", "--quiet"], cwd=root, text=True,
    ).splitlines()


def witness(source):
    yield "namespace baport"
    raw = """fn parse_str_raw(mut r: CopyBytes, mut scratch: Vec<u8>) -> std.Result<Reference<Vec<u8>>, Error> {
        let bytes: Vec<u8> = []
        for i in 0u64..r.len { bytes.push(byte_at(r, i)) }
        let reader = SliceRead { baFull_slice: bytes[..], baLen_slice: bytes.len(), index: r.index }
        let result = try read__SliceRead__a__parse_str_raw(mut reader, mut scratch)
        r.index = reader.index
        match move result { .Ok(b) => .Ok(move b), .Err(e) => .Err(e.value) }
    }"""
    reader = re.sub(r"fn parse_str_raw.*", raw, WITNESS)
    text = raw.replace("parse_str_raw", "parse_str").replace("Reference<Vec<u8>>", "Reference<str>")
    yield re.sub(r"fn parse_str\(.*?\n    }", text, reader, flags=re.S)
    yield """
fn tagged_bytes(tag: u8, data: [u8]) -> std.Result<Vec<u8>, Error> {
    let out: Vec<u8> = [tag]
    for i in 0u64..data.len() { out.push(data[i]) }
    .Ok(move out)
}
"""
    yield "@derive(Copy)\nstruct CursorVisitor { reject: bool }"
    yield "@derive(Copy)\nstruct Seed {}"
    for trait, value, name in [
        ("BaTrait_serde_de_Visitor", "Vec<u8>", "CursorVisitor"),
        ("BaTrait_serde_de_DeserializeSeed", "bool", "Seed"),
    ]:
        yield f"impl {trait}<{value}> for {name} {{"
        rows = source.split(f"pub trait {trait}<Self_Value> {{", 1)[1].split("\n}", 1)[0]
        for signature in rows.strip().splitlines():
            method = signature.split("fn ", 1)[1].split("(")[0]
            body = {
                "visit_borrowed_bytes_error__Error": "tagged_bytes(44u8, arg1)",
                "visit_bytes_error__Error": "tagged_bytes(33u8, arg1)",
                "visit_str_error__Error": ".Ok([55u8])",
                "visit_borrowed_str_error__Error": ".Ok([55u8])",
                "expecting": '"container"',
                "visit_bool_error__Error": ".Ok([if arg1 { 1u8 } else { 0u8 }])",
            }.get(method, "assert false")
            yield signature.replace("Self_Value", value) + " { " + body + " }"
        yield "}"
    yield """
impl BaLoan_de__SeqAccess__a__R__next_element_seed_deserialize<Deserializer<CopyBytes>, std.Result<bool, Error>> for Seed {
    fn invoke(move seed: Self, mut input: Deserializer<CopyBytes>) -> std.Result<bool, Error> {
        match (try _mut_de__Deserializer_R__deserialize_bool<CopyBytes, Vec<u8>, CursorVisitor>(mut input, move CursorVisitor { reject: false })) {
            .Ok(bytes) => .Ok(bytes[0u64] == 1u8), .Err(e) => .Err(e.value)
        }
    }
}
"""
    for operation, kind in re.findall(r"pub trait (BaLoan_\w+_visit_(seq|map)_\d+)<", source):
        yield f"impl {operation}<Deserializer<CopyBytes>, std.Result<Vec<u8>, Error>> for CursorVisitor {{"
        yield """
    fn invoke(move visitor: Self, mut input: Deserializer<CopyBytes>, initial: bool) -> std.Result<Vec<u8>, Error> {
        assert initial
        if visitor.reject { return .Err(error__Error_custom___str("visitor failed")) }
"""
        yield SEQUENCE if kind == "seq" else "        .Ok([22u8])"
        yield "    }\n}"


def cases(rows):
    for i, data in enumerate(INPUTS):
        assert len(data) <= 16
        for reject in ("false", "true"):
            for method, args in METHODS.items():
                offset, depth, value = next(rows).split("|", 2)
                prefix = "de__VariantAccess__a__R__" if method.endswith("_variant") else "_mut_de__Deserializer_R__"
                if method.startswith("key_"):
                    prefix = "de__MapKey__a__R__"
                target = prefix + method.removeprefix("key_")
                yield f"""
test "{method} {i} {reject}" {{
    let de = de__Deserializer_R__new<CopyBytes>(move {lane(data)})
    let v = CursorVisitor {{ reject: {reject} }}
    let result = try {target}<CopyBytes, Vec<u8>, CursorVisitor>(mut de, {args}move v)
    assert de.read.index == {offset}u64 && de.remaining_depth == {depth}u8
"""
                if value.startswith("!"):
                    yield f"    match result {{ .Ok(_) => {{ assert false }}, .Err(e) => {{ assert error__Error_fmt(e.value) == {blood_string(value[1:])} }} }}"
                else:
                    payload = json.loads(value)
                    yield "    match result { .Err(_) => { assert false }, .Ok(bytes) => {"
                    yield f"        assert bytes.len() == {len(payload)}u64"
                    for k, byte in enumerate(payload):
                        yield f"        assert bytes[{k}u64] == {byte}u8"
                    yield "    } }"
                yield "}"


@unittest.skipUnless(installed() and JSON_ROOT.exists(), "requires pinned JSON, rustc and Blood")
class CursorVisitors(unittest.TestCase):
    def test_visitors(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = oracle(root)
            count = len(INPUTS) * len(METHODS) * 2
            self.assertEqual(len(rows), count)
            port = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, JSON_ROOT / "Cargo.toml", port], check=True, env=env, stdout=subprocess.DEVNULL)
            source = (port / "port.blood").read_text()
            harness = [*witness(source), *cases(iter(rows))]
            (port / "cursor_test.blood").write_text("\n".join(harness))
            tested = subprocess.run(
                ["blood", "test", "--db", root / "native.db", "--engine", "native", "--json"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertEqual(tested.returncode, 0, tested.stdout[-1600:] + tested.stderr[:1200])
            result = json.loads(tested.stdout)
            self.assertEqual(result["executed"], count)
            self.assertEqual(result["passed"], count)
