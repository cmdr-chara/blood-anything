"""Differential proof for method-generic MIR trait operations in serde_json."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
JSON = Path(os.environ.get("BLOOD_ANYTHING_SERDE_JSON", ROOT.parent / "clones/json"))

ENUM_PROBE = r"""
struct EnumSeed;
impl<'de> serde::de::Visitor<'de> for EnumSeed {
    type Value = u32;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "seed")
    }
    fn visit_enum<A: serde::de::EnumAccess<'de>>(self, _data: A)
        -> core::result::Result<u32, A::Error>
    {
        Ok(7)
    }
}

/// hidden probe
#[doc(hidden)]
pub fn probe_enum_key() {
    use crate::serde::de::Deserializer as _;
    let borrowed = MapKeyDeserializer { key: Cow::Borrowed("variant") };
    let owned = MapKeyDeserializer { key: Cow::Owned(String::from("variant")) };
    for (label, key) in [("borrowed", borrowed), ("owned", owned)] {
        match key.deserialize_enum("E", &["variant"], EnumSeed) {
            Ok(value) => std::println!("enum {} {}", label, value),
            Err(e) => std::println!("enum {} error {}", label, e),
        }
    }
}
"""

SER_PROBE = r"""
#[doc(hidden)]
pub fn probe_ser() {
    use serde::Serialize;
    use std::io::{self, Write};

    struct MarkArrays;
    impl crate::ser::Formatter for MarkArrays {
        fn begin_array<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
            writer.write_all(b"<seq>")
        }
        fn end_array<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
            writer.write_all(b"</seq>")
        }
    }
    let cases = [
        Value::Null,
        Value::Bool(true),
        Value::Number(5u64.into()),
        Value::Number((-7i64).into()),
        Value::String("abc".into()),
        Value::Array(std::vec![Value::Null, Value::Bool(true), Value::String("x".into())]),
        Value::Object({
            let mut map = Map::new();
            map.insert("a".into(), Value::Number(1u64.into()));
            map
        }),
        Value::Number(Number::from_f64(1.5).unwrap()),
        Value::Number(Number::from_f64(0.0).unwrap()),
        Value::Array(std::vec![
            Value::Array(std::vec![Value::Bool(false)]),
            Value::Object({
                let mut map = Map::new();
                map.insert("b".into(), Value::Array(std::vec![Value::Null]));
                map
            }),
        ]),
    ];
    for (index, value) in cases.iter().enumerate() {
        std::println!("ser {} {}", index, crate::to_string(value).unwrap());
    }
    let marked = Value::Array(std::vec![Value::Null, Value::Bool(true)]);
    for value in [&marked, &cases[0], &cases[2]] {
        let mut bytes = std::vec::Vec::new();
        value.serialize(&mut crate::Serializer::with_formatter(&mut bytes, MarkArrays)).unwrap();
        std::println!("marked {}", std::str::from_utf8(&bytes).unwrap());
    }
    let array = Value::Array(std::vec![Value::Null]);
    for value in [&cases[1], &cases[0], &array] {
        let mut full = &mut [0u8; 0][..];
        std::println!("failed {}", crate::to_writer(&mut full, value).is_err());
    }
}
"""


def oracle(root):
    shutil.copytree(JSON / "src", root / "src")
    for name in ("Cargo.toml", "Cargo.lock", "build.rs"):
        if (JSON / name).is_file():
            shutil.copy2(JSON / name, root / name)
    with (root / "src/value/de.rs").open("a") as module:
        module.write("\n" + ENUM_PROBE)
    with (root / "src/value/mod.rs").open("a") as module:
        module.write("\npub use self::de::probe_enum_key;\n")
    with (root / "src/lib.rs").open("a") as lib:
        lib.write("\n" + SER_PROBE)
    (root / "src/main.rs").write_text(
        "fn main() { serde_json::probe_ser(); serde_json::value::probe_enum_key(); }\n")
    return subprocess.check_output(
        ["cargo", "+nightly-2026-10-01", "run", "--quiet", "--bin", "serde_json"],
        cwd=root, text=True,
    ).splitlines()


SERIALIZER = r"""
namespace baport

@derive(Copy)
struct UnitErr {}
@derive(Copy)
struct CopySer {}
struct MapSer { out: str, first: bool }
@derive(Copy)
struct DummySeq {}
@derive(Copy)
struct DummyTuple {}
@derive(Copy)
struct DummyTupleStruct {}
@derive(Copy)
struct DummyTupleVariant {}
@derive(Copy)
struct DummyStruct {}
@derive(Copy)
struct DummyStructVariant {}

impl BaTrait_serde_ser_Error for UnitErr {}
impl BaTrait_serde_ser_SerializeSeq<str, UnitErr> for DummySeq {}
impl BaTrait_serde_ser_SerializeTuple<str, UnitErr> for DummyTuple {}
impl BaTrait_serde_ser_SerializeTupleStruct<str, UnitErr> for DummyTupleStruct {}
impl BaTrait_serde_ser_SerializeTupleVariant<str, UnitErr> for DummyTupleVariant {}
impl BaTrait_serde_ser_SerializeMap<str, UnitErr> for MapSer {}
impl BaTrait_serde_ser_SerializeStruct<str, UnitErr> for DummyStruct {}
impl BaTrait_serde_ser_SerializeStructVariant<str, UnitErr> for DummyStructVariant {}

fn u64_text(x: u64) -> str {
    if x == 0 { "0" } else if x == 1 { "1" } else if x == 5 { "5" } else { assert false }
}
fn i64_text(x: i64) -> str {
    if x == -1 { "-1" } else if x == -7 { "-7" } else { assert false }
}
fn ser_value(value: Value) -> str {
    match value__Value_serialize<str, UnitErr, DummySeq, DummyTuple, DummyTupleStruct, DummyTupleVariant, MapSer, DummyStruct, DummyStructVariant, CopySer>(value, move CopySer {}) {
        .Ok(s) => s,
        .Err(_) => { assert false }
    }
}
impl BaTrait_serde_Serializer<str, UnitErr, DummySeq, DummyTuple, DummyTupleStruct, DummyTupleVariant, MapSer, DummyStruct, DummyStructVariant> for CopySer {
    fn collect_seq_Vec_Value_(arg0: CopySer, arg1: Vec<Value>) -> std.Result<str, UnitErr> {
        let out = "[".clone()
        let at = 0u64
        while at < arg1.len() {
            if at != 0 { out.push(",") }
            out.push(ser_value(arg1[at].clone()))
            at += 1
        }
        out.push("]")
        .Ok(out)
    }
    fn serialize_bool(move arg0: CopySer, move arg1: bool) -> std.Result<str, UnitErr> { .Ok(if arg1 { "true" } else { "false" }) }
    fn serialize_f64(move arg0: CopySer, move arg1: f64) -> std.Result<str, UnitErr> {
        if arg1 == 1.5 { .Ok("1.5") } else if arg1 == 0.0 { .Ok("0.0") } else { assert false }
    }
    fn serialize_i64(move arg0: CopySer, move arg1: i64) -> std.Result<str, UnitErr> { .Ok(i64_text(arg1)) }
    fn serialize_map(move arg0: CopySer, move arg1: Option<u64>) -> std.Result<MapSer, UnitErr> { .Ok(MapSer { out: "{".clone(), first: true }) }
    fn serialize_map_end(move arg0: MapSer) -> std.Result<str, UnitErr> {
        arg0.out.push("}")
        .Ok(arg0.out)
    }
    fn serialize_map_serialize_entry_alloc__string__String_value__Value(mut arg0: MapSer, arg1: str, arg2: Value) -> std.Result<(), UnitErr> {
        if !arg0.first { arg0.out.push(",") }
        arg0.first = false
        arg0.out.push("\u{22}")
        arg0.out.push(arg1)
        arg0.out.push("\u{22}:")
        arg0.out.push(ser_value(arg2))
        .Ok(())
    }
    fn serialize_str(move arg0: CopySer, arg1: str) -> std.Result<str, UnitErr> {
        let out = "\u{22}".clone()
        out.push(arg1)
        out.push("\u{22}")
        .Ok(out)
    }
    fn serialize_u64(move arg0: CopySer, move arg1: u64) -> std.Result<str, UnitErr> { .Ok(u64_text(arg1)) }
    fn serialize_unit(move arg0: CopySer) -> std.Result<str, UnitErr> { .Ok("null") }
}

// A second serializer whose collect_seq deliberately differs from the
// compact default. If the operation did not dispatch through the witness,
// arrays serialized with MarkSer would use CopySer/compact behavior.
@derive(Copy)
struct MarkSer {}
fn ser_value_marked(value: Value) -> str {
    match value__Value_serialize<str, UnitErr, DummySeq, DummyTuple, DummyTupleStruct, DummyTupleVariant, MapSer, DummyStruct, DummyStructVariant, MarkSer>(value, move MarkSer {}) {
        .Ok(s) => s,
        .Err(_) => { assert false }
    }
}
impl BaTrait_serde_Serializer<str, UnitErr, DummySeq, DummyTuple, DummyTupleStruct, DummyTupleVariant, MapSer, DummyStruct, DummyStructVariant> for MarkSer {
    fn collect_seq_Vec_Value_(arg0: MarkSer, arg1: Vec<Value>) -> std.Result<str, UnitErr> {
        let out = "<seq>".clone()
        let at = 0u64
        while at < arg1.len() {
            if at != 0 { out.push(",") }
            out.push(ser_value_marked(arg1[at].clone()))
            at += 1
        }
        out.push("</seq>")
        .Ok(out)
    }
    fn serialize_bool(move arg0: MarkSer, move arg1: bool) -> std.Result<str, UnitErr> { .Ok(if arg1 { "true" } else { "false" }) }
    fn serialize_f64(move arg0: MarkSer, move arg1: f64) -> std.Result<str, UnitErr> { assert false }
    fn serialize_i64(move arg0: MarkSer, move arg1: i64) -> std.Result<str, UnitErr> { .Ok(i64_text(arg1)) }
    fn serialize_map(move arg0: MarkSer, move arg1: Option<u64>) -> std.Result<MapSer, UnitErr> { assert false }
    fn serialize_map_end(move arg0: MapSer) -> std.Result<str, UnitErr> { assert false }
    fn serialize_map_serialize_entry_alloc__string__String_value__Value(mut arg0: MapSer, arg1: str, arg2: Value) -> std.Result<(), UnitErr> { assert false }
    fn serialize_str(move arg0: MarkSer, arg1: str) -> std.Result<str, UnitErr> { assert false }
    fn serialize_u64(move arg0: MarkSer, move arg1: u64) -> std.Result<str, UnitErr> { .Ok(u64_text(arg1)) }
    fn serialize_unit(move arg0: MarkSer) -> std.Result<str, UnitErr> { .Ok("null") }
}

// Every method fails: serialization of any scalar must propagate the error
// out of the generic body instead of swallowing or reordering it.
@derive(Copy)
struct FailSer {}
impl BaTrait_serde_Serializer<str, UnitErr, DummySeq, DummyTuple, DummyTupleStruct, DummyTupleVariant, MapSer, DummyStruct, DummyStructVariant> for FailSer {
    fn collect_seq_Vec_Value_(arg0: FailSer, arg1: Vec<Value>) -> std.Result<str, UnitErr> { .Err(UnitErr {}) }
    fn serialize_bool(move arg0: FailSer, move arg1: bool) -> std.Result<str, UnitErr> { .Err(UnitErr {}) }
    fn serialize_f64(move arg0: FailSer, move arg1: f64) -> std.Result<str, UnitErr> { .Err(UnitErr {}) }
    fn serialize_i64(move arg0: FailSer, move arg1: i64) -> std.Result<str, UnitErr> { .Err(UnitErr {}) }
    fn serialize_map(move arg0: FailSer, move arg1: Option<u64>) -> std.Result<MapSer, UnitErr> { .Err(UnitErr {}) }
    fn serialize_map_end(move arg0: MapSer) -> std.Result<str, UnitErr> { .Err(UnitErr {}) }
    fn serialize_map_serialize_entry_alloc__string__String_value__Value(mut arg0: MapSer, arg1: str, arg2: Value) -> std.Result<(), UnitErr> { .Err(UnitErr {}) }
    fn serialize_str(move arg0: FailSer, arg1: str) -> std.Result<str, UnitErr> { .Err(UnitErr {}) }
    fn serialize_u64(move arg0: FailSer, move arg1: u64) -> std.Result<str, UnitErr> { .Err(UnitErr {}) }
    fn serialize_unit(move arg0: FailSer) -> std.Result<str, UnitErr> { .Err(UnitErr {}) }
}
fn ser_value_failing(value: Value) -> std.Result<str, UnitErr> {
    value__Value_serialize<str, UnitErr, DummySeq, DummyTuple, DummyTupleStruct, DummyTupleVariant, MapSer, DummyStruct, DummyStructVariant, FailSer>(value, move FailSer {})
}
"""


def visitor_witness(source):
    methods = re.search(
        r"pub trait BaTrait_serde_de_Visitor<Self_Value> \{(.*?)\n\}", source, re.S)[1]
    lines = ["@derive(Copy)\nstruct EnumSeed {}",
             "impl BaTrait_serde_de_Visitor<u32> for EnumSeed {"]
    for method in methods.strip().splitlines():
        body = "assert false"
        if "fn expecting" in method:
            body = '"seed"'
        if "visit_enum_Ext_serde__de__value__CowStrDeserializer_Error_" in method:
            body = ".Ok(7)"
        lines.append(method.replace("Self_Value", "u32") + f" {{ {body} }}")
    lines.append("}")
    return "\n".join(lines)


@unittest.skipUnless((JSON / "Cargo.toml").is_file() and shutil.which("blood"),
                     "requires pinned serde_json and native Blood")
class JsonMethodGenericOps(unittest.TestCase):
    def test_method_generic_ops(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc",
                 JSON / "Cargo.toml", port], check=True, stdout=subprocess.PIPE,
            )
            expected = oracle(root)
            ser_rows = [row for row in expected if row.startswith("ser ")]
            enum_rows = [row for row in expected if row.startswith("enum ")]
            self.assertEqual(len(ser_rows), 10, expected)
            self.assertEqual(enum_rows, ["enum borrowed 7", "enum owned 7"], expected)
            self.assertEqual([row for row in expected if row.startswith("marked ")], [
                "marked <seq>null,true</seq>", "marked null", "marked 5",
            ])
            self.assertEqual([row for row in expected if row.startswith("failed ")],
                             ["failed true"] * 3)
            parts = [SERIALIZER, visitor_witness((port / "port.blood").read_text())]
            values = [
                "Value.Null",
                "Value.Bool { field0: true }",
                "Value.Number { field0: Number { n: N.PosInt { field0: 5u64 } } }",
                "Value.Number { field0: Number { n: N.NegInt { field0: -7i64 } } }",
                "Value.String { field0: \"abc\" }",
                None,
                None,
            ]
            array = ("{ let items = Vec<Value>.new()\n"
                     "items.push(Value.Null)\n"
                     "items.push(Value.Bool { field0: true })\n"
                     "items.push(Value.String { field0: \"x\" })\n"
                     "Value.Array { field0: items } }")
            obj = ("{ let pairs = Vec<(str, Value)>.new()\n"
                   "pairs.push((\"a\", Value.Number { field0: Number { n: N.PosInt { field0: 1u64 } } }))\n"
                   "Value.Object { field0: Map { map: pairs } } }")
            values[5] = array
            values[6] = obj
            nested = ("{ let inner = Vec<Value>.new()\n"
                      "inner.push(Value.Bool { field0: false })\n"
                      "let pairs = Vec<(str, Value)>.new()\n"
                      "let hole = Vec<Value>.new()\n"
                      "hole.push(Value.Null)\n"
                      "pairs.push((\"b\", Value.Array { field0: hole }))\n"
                      "let outer = Vec<Value>.new()\n"
                      "outer.push(Value.Array { field0: inner })\n"
                      "outer.push(Value.Object { field0: Map { map: pairs } })\n"
                      "Value.Array { field0: outer } }")
            values.extend([
                "Value.Number { field0: Number { n: N.Float { field0: 1.5f64 } } }",
                "Value.Number { field0: Number { n: N.Float { field0: 0.0f64 } } }",
                nested,
            ])
            for row, value in zip(ser_rows, values, strict=True):
                _, index, text = row.split(" ", 2)
                assert value is not None
                escaped = text.replace("\\", "\\\\").replace('"', '\\"')
                parts.append(f"""
test "value serialize {index}" {{
    assert ser_value({value}) == "{escaped}"
}}
""")
            parts.append("""
test "value serialize array dispatch witness override" {
    let items = Vec<Value>.new()
    items.push(Value.Null)
    items.push(Value.Bool { field0: true })
    assert ser_value_marked(Value.Array { field0: items }) == "<seq>null,true</seq>"
}
test "value serialize scalar same across witnesses" {
    assert ser_value_marked(Value.Null) == "null"
    assert ser_value_marked(Value.Number { field0: Number { n: N.PosInt { field0: 5u64 } } }) == "5"
}
test "value serialize error propagates bool" {
    let r: std.Result<str, UnitErr> = ser_value_failing(Value.Bool { field0: true })
    assert r.is_err()
}
test "value serialize error propagates null" {
    let r: std.Result<str, UnitErr> = ser_value_failing(Value.Null)
    assert r.is_err()
}
test "value serialize error propagates array" {
    let items = Vec<Value>.new()
    items.push(Value.Null)
    let r: std.Result<str, UnitErr> = ser_value_failing(Value.Array { field0: items })
    assert r.is_err()
}
test "mapkey deserialize enum borrowed" {
    let key = MapKeyDeserializer { key: BaCowStr.Borrowed { field0: "variant" } }
    assert (value__de__MapKeyDeserializer__de__deserialize_enum<u32, EnumSeed>(move key, "E", ["variant"], move EnumSeed {}))? == 7
}
test "mapkey deserialize enum owned" {
    let key = MapKeyDeserializer { key: BaCowStr.Owned { field0: "variant".clone() } }
    assert (value__de__MapKeyDeserializer__de__deserialize_enum<u32, EnumSeed>(move key, "E", ["variant"], move EnumSeed {}))? == 7
}
""")
            (port / "method_generic_ops_test.blood").write_text("\n".join(parts))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            output = ""
            for command in (["check", "--json", "--all-errors"], ["test", "--engine", "native"]):
                run = subprocess.run(["blood", "--db", root / command[0], *command], cwd=port, env=env,
                                     text=True, capture_output=True)
                output = run.stdout + run.stderr
                self.assertEqual(run.returncode, 0, output)
                if command[0] == "check":
                    self.assertTrue(json.loads(run.stdout)["ok"], output)
            count = 10 + 2 + 2 + 3
            self.assertIn(
                f"listed=0 picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
