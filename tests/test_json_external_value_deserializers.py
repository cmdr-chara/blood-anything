"""Direct Rust/Blood proof for serde_core external primitive deserializers.

The MIR demand path emits serde_core's I128Deserializer/U128Deserializer
forwarding methods and the unit Deserialize body as positional generic
functions. The Rust oracle is linked against the pinned serde_json checkout;
Blood executes the generated functions through concrete parametric witnesses.
"""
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

ORACLE_MAIN = r'''
use serde_core::de::value::{I128Deserializer, U128Deserializer};
use serde_core::de::{self, Deserializer, Visitor};
use std::fmt;

#[derive(Debug)]
struct UnitErr;
impl fmt::Display for UnitErr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str("unit") }
}
impl std::error::Error for UnitErr {}
impl de::Error for UnitErr {
    fn custom<T: fmt::Display>(_: T) -> Self { UnitErr }
}

struct NumVisitor;
impl<'de> Visitor<'de> for NumVisitor {
    type Value = u64;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str("number") }
    fn visit_i128<E>(self, value: i128) -> Result<u64, E>
    where E: de::Error {
        let low = value as u64;
        if low == 13 { Err(E::custom("bad")) } else { Ok(low) }
    }
    fn visit_u128<E>(self, value: u128) -> Result<u64, E>
    where E: de::Error {
        let high = (value >> 64) as u64;
        if high == 13 { Err(E::custom("bad")) } else { Ok(high) }
    }
}

fn emit_i128(label: &str, value: i128) {
    let any = I128Deserializer::<UnitErr>::new(value).deserialize_any(NumVisitor);
    let map = I128Deserializer::<UnitErr>::new(value).deserialize_map(NumVisitor);
    let string = I128Deserializer::<UnitErr>::new(value).deserialize_str(NumVisitor);
    let unit = I128Deserializer::<UnitErr>::new(value).deserialize_unit(NumVisitor);
    for (name, row) in [("any", any), ("map", map), ("str", string), ("unit", unit)] {
        match row {
            Ok(value) => println!("i128 {label} {name} ok {value}"),
            Err(_) => println!("i128 {label} {name} err"),
        }
    }
}

fn emit_u128(label: &str, value: u128) {
    let any = U128Deserializer::<UnitErr>::new(value).deserialize_any(NumVisitor);
    let map = U128Deserializer::<UnitErr>::new(value).deserialize_map(NumVisitor);
    let string = U128Deserializer::<UnitErr>::new(value).deserialize_str(NumVisitor);
    let unit = U128Deserializer::<UnitErr>::new(value).deserialize_unit(NumVisitor);
    for (name, row) in [("any", any), ("map", map), ("str", string), ("unit", unit)] {
        match row {
            Ok(value) => println!("u128 {label} {name} ok {value}"),
            Err(_) => println!("u128 {label} {name} err"),
        }
    }
}

struct ProbeDe { fail: bool }
impl<'de> Deserializer<'de> for ProbeDe {
    type Error = UnitErr;
    fn deserialize_any<V>(self, _visitor: V) -> Result<V::Value, UnitErr>
    where V: Visitor<'de> { Err(UnitErr) }
    fn deserialize_unit<V>(self, visitor: V) -> Result<V::Value, UnitErr>
    where V: Visitor<'de> {
        if self.fail { Err(UnitErr) } else { visitor.visit_unit() }
    }
    serde_core::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit_struct newtype_struct seq tuple tuple_struct
        map struct enum identifier ignored_any
    }
}

fn main() {
    emit_i128("normal", (1i128 << 64) + 42);
    emit_i128("error", 13);
    emit_u128("normal", (1u128 << 64) + 42);
    emit_u128("error", 13u128 << 64);
    for fail in [false, true] {
        let row: Result<(), UnitErr> = serde_core::Deserialize::deserialize(ProbeDe { fail });
        println!("unit fail={fail} {}", if row.is_ok() { "ok" } else { "err" });
    }
}
'''

EXPECTED_ORACLE = [
    "i128 normal any ok 42",
    "i128 normal map ok 42",
    "i128 normal str ok 42",
    "i128 normal unit ok 42",
    "i128 error any err",
    "i128 error map err",
    "i128 error str err",
    "i128 error unit err",
    "u128 normal any ok 1",
    "u128 normal map ok 1",
    "u128 normal str ok 1",
    "u128 normal unit ok 1",
    "u128 error any err",
    "u128 error map err",
    "u128 error str err",
    "u128 error unit err",
    "unit fail=false ok",
    "unit fail=true err",
]


def oracle(root):
    shutil.copytree(JSON / "src", root / "src")
    for name in ("Cargo.toml", "Cargo.lock", "build.rs"):
        if (JSON / name).is_file():
            shutil.copy2(JSON / name, root / name)
    with (root / "Cargo.toml").open("a") as manifest:
        manifest.write('\n[[bin]]\nname = "serde_json"\npath = "src/main.rs"\n')
    (root / "src/main.rs").write_text(ORACLE_MAIN)
    return subprocess.check_output(
        ["cargo", "+nightly-2026-10-01", "run", "--quiet", "--bin", "serde_json"],
        cwd=root,
        text=True,
    ).splitlines()


def visitor_witness(source):
    methods = re.search(
        r"pub trait BaTrait_serde_de_Visitor<Self_Value, E> \{(.*?)\n\}",
        source,
        re.S,
    )[1]
    lines = [
        "@derive(Copy)",
        "struct UnitErr {}",
        "impl BaTrait_serde_de_Error for UnitErr {",
        "    fn custom__str(arg0: str) -> Self { UnitErr {} }",
        "}",
        "impl BaTrait_core_error_Error for UnitErr {}",
        "impl BaTrait_core_fmt_Display for UnitErr {}",
        "",
        "@derive(Copy)",
        "struct NumVisitor {}",
        "impl BaTrait_serde_de_Visitor<u64, UnitErr> for NumVisitor {",
    ]
    for raw in methods.strip().splitlines():
        signature = raw.strip().replace("Self_Value", "u64")
        signature = re.sub(r"\bE\b", "UnitErr", signature)
        if "fn expecting" in signature:
            body = '"number"'
        elif "fn visit_i128_E" in signature:
            body = "if arg1.0 == 13u64 { .Err(UnitErr {}) } else { .Ok(arg1.0) }"
        elif "fn visit_u128_E" in signature:
            body = "if arg1.1 == 13u64 { .Err(UnitErr {}) } else { .Ok(arg1.1) }"
        else:
            body = "assert false"
        lines.append(f"    {signature} {{ {body} }}")
    lines.append("}")
    return "\n".join(lines)


UNIT_DESERIALIZER = r'''
@derive(Copy)
struct ProbeDe { fail: bool }
impl BaTrait_serde_Deserializer<UnitErr> for ProbeDe {
    fn deserialize_any__number__Number_as_serde__Deserialize__de____deserialize__NumberVisitor(move arg0: Self, move arg1: NumberVisitor) -> std.Result<Number, UnitErr> { assert false }
    fn deserialize_any_value__de___impl_serde__Deserialize__de__for_value__Value___deserialize__ValueVisitor(move arg0: Self, move arg1: ValueVisitor) -> std.Result<Value, UnitErr> { assert false }
    fn deserialize_map__map__Map_alloc__string__String__value__Value__as_serde__Deserialize__de____deserialize__Visitor(move arg0: Self, move arg1: Visitor) -> std.Result<Map<str, Value>, UnitErr> { assert false }
    fn deserialize_str_value__de__KeyClassifier(move arg0: Self, move arg1: KeyClassifier) -> std.Result<KeyClass, UnitErr> { assert false }
    fn deserialize_unit_Ext_serde__de__impls__UnitVisitor(arg0: Self, arg1: Ext_serde__de__impls__UnitVisitor) -> std.Result<(), UnitErr> { if arg0.fail { .Err(UnitErr {}) } else { .Ok(()) } }
}
'''

TESTS = r'''
test "external i128 deserializer methods forward visitor" {
    let de = Ext_serde__de__value__I128Deserializer<UnitErr> { value: (42u64, 1u64), marker: () }
    assert (Ext__serde__de__value__I128Deserializer_E__as_serde__Deserializer__de____deserialize_any_2<UnitErr, u64, NumVisitor>(de, move NumVisitor {}))? == 42u64
    let de = Ext_serde__de__value__I128Deserializer<UnitErr> { value: (42u64, 1u64), marker: () }
    assert (Ext__serde__de__value__I128Deserializer_E__as_serde__Deserializer__de____deserialize_map_2<UnitErr, u64, NumVisitor>(de, move NumVisitor {}))? == 42u64
    let de = Ext_serde__de__value__I128Deserializer<UnitErr> { value: (42u64, 1u64), marker: () }
    assert (Ext__serde__de__value__I128Deserializer_E__as_serde__Deserializer__de____deserialize_str_2<UnitErr, u64, NumVisitor>(de, move NumVisitor {}))? == 42u64
    let de = Ext_serde__de__value__I128Deserializer<UnitErr> { value: (42u64, 1u64), marker: () }
    assert (Ext__serde__de__value__I128Deserializer_E__as_serde__Deserializer__de____deserialize_unit_2<UnitErr, u64, NumVisitor>(de, move NumVisitor {}))? == 42u64
    let de = Ext_serde__de__value__I128Deserializer<UnitErr> { value: (13u64, 0u64), marker: () }
    let r: std.Result<u64, UnitErr> = Ext__serde__de__value__I128Deserializer_E__as_serde__Deserializer__de____deserialize_any_2<UnitErr, u64, NumVisitor>(de, move NumVisitor {})
    assert r.is_err()
}

test "external u128 deserializer methods forward visitor" {
    let de = Ext_serde__de__value__U128Deserializer<UnitErr> { value: (42u64, 1u64), marker: () }
    assert (Ext__serde__de__value__U128Deserializer_E__as_serde__Deserializer__de____deserialize_any_2<UnitErr, u64, NumVisitor>(de, move NumVisitor {}))? == 1u64
    let de = Ext_serde__de__value__U128Deserializer<UnitErr> { value: (42u64, 1u64), marker: () }
    assert (Ext__serde__de__value__U128Deserializer_E__as_serde__Deserializer__de____deserialize_map_2<UnitErr, u64, NumVisitor>(de, move NumVisitor {}))? == 1u64
    let de = Ext_serde__de__value__U128Deserializer<UnitErr> { value: (42u64, 1u64), marker: () }
    assert (Ext__serde__de__value__U128Deserializer_E__as_serde__Deserializer__de____deserialize_str_2<UnitErr, u64, NumVisitor>(de, move NumVisitor {}))? == 1u64
    let de = Ext_serde__de__value__U128Deserializer<UnitErr> { value: (42u64, 1u64), marker: () }
    assert (Ext__serde__de__value__U128Deserializer_E__as_serde__Deserializer__de____deserialize_unit_2<UnitErr, u64, NumVisitor>(de, move NumVisitor {}))? == 1u64
    let de = Ext_serde__de__value__U128Deserializer<UnitErr> { value: (0u64, 13u64), marker: () }
    let r: std.Result<u64, UnitErr> = Ext__serde__de__value__U128Deserializer_E__as_serde__Deserializer__de____deserialize_any_2<UnitErr, u64, NumVisitor>(de, move NumVisitor {})
    assert r.is_err()
}

test "external unit deserialize dispatches witness" {
    let r: std.Result<(), UnitErr> = Ext_serde__de__impls___impl_serde__Deserialize__de__for______deserialize_2<UnitErr, ProbeDe>(move ProbeDe { fail: false })
    assert r.is_ok()
    let r: std.Result<(), UnitErr> = Ext_serde__de__impls___impl_serde__Deserialize__de__for______deserialize_2<UnitErr, ProbeDe>(move ProbeDe { fail: true })
    assert r.is_err()
}
'''


@unittest.skipUnless((JSON / "Cargo.toml").is_file() and shutil.which("blood"),
                     "requires pinned serde_json and native Blood")
class JsonExternalValueDeserializers(unittest.TestCase):
    def test_external_value_deserializers(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc",
                 JSON / "Cargo.toml", port],
                check=True,
                stdout=subprocess.PIPE,
            )
            self.assertEqual(oracle(root), EXPECTED_ORACLE)
            parts = [
                "namespace baport",
                visitor_witness((port / "port.blood").read_text()),
                UNIT_DESERIALIZER,
                TESTS,
            ]
            (port / "external_value_deserializers_test.blood").write_text("\n".join(parts))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            clang = Path.home() / "Android/Sdk/ndk/28.2.13676358/toolchains/llvm/prebuilt/linux-x86_64/bin/clang-19"
            if clang.is_file():
                env.setdefault("BLOOD_CC", str(clang))
            check = subprocess.run(
                ["blood", "check", "external_value_deserializers_test.blood"],
                cwd=port,
                env=env,
                text=True,
                capture_output=True,
            )
            self.assertEqual(check.returncode, 0, (check.stdout + check.stderr)[-2000:])
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--json", "--db", root / "db",
                 "external_value_deserializers_test.blood"],
                cwd=port,
                env=env,
                text=True,
                capture_output=True,
            )
            self.assertEqual(run.returncode, 0, (run.stdout + run.stderr)[-2000:])
            result = json.loads(run.stdout.strip().splitlines()[-1])
            self.assertEqual(result["picked"], 3)
            self.assertEqual(result["executed"], 3)
            self.assertEqual(result["passed"], 3)
            self.assertEqual(result["cached"], 0)
            self.assertEqual(result["failed"], 0)
            self.assertEqual(result["refused"], 0)


if __name__ == "__main__":
    unittest.main()
