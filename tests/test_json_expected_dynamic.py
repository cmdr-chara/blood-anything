"""serde_json visitors recovered through dyn Expected format real error text."""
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
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
JSON_ROOT = Path(os.environ.get("BLOOD_ANYTHING_SERDE_JSON", ROOT.parent / "clones/json"))
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

PROBE = r'''

/// Probe.
pub fn ba_probe_bool_ref(value: &Value) -> Result<bool, Error> {
    value.deserialize_bool(BaProbeBoolVisitor)
}
/// Probe.
pub fn ba_probe_bool_owned(value: Value) -> Result<bool, Error> {
    value.deserialize_bool(BaProbeBoolVisitor)
}
/// Probe.
pub fn ba_probe_i8_ref(value: &Value) -> Result<i8, Error> {
    value.deserialize_i8(BaProbeI8Visitor)
}
/// Probe.
pub fn ba_probe_string_owned(value: Value) -> Result<String, Error> {
    value.deserialize_string(BaProbeStringVisitor)
}
/// Probe.
pub fn ba_probe_key_bool(key: &'static str) -> Result<bool, Error> {
    let de = MapKeyDeserializer { key: Cow::Borrowed(key) };
    de.deserialize_bool(BaProbeBoolVisitor)
}
/// Probe.
pub fn ba_probe_unit_owned(value: Option<Value>) -> Result<(), Error> {
    VariantAccess::unit_variant(VariantDeserializer { value })
}
/// Probe.
pub fn ba_probe_unit_ref(value: Option<Value>) -> Result<(), Error> {
    VariantAccess::unit_variant(VariantRefDeserializer { value: value.as_ref() })
}
/// Probe.
pub fn ba_probe_i128_value(value: i128) -> Result<Value, Error> {
    let de = serde::de::value::I128Deserializer::<Error>::new(value);
    Value::deserialize(de)
}
/// Probe.
pub fn ba_probe_u128_value(value: u128) -> Result<Value, Error> {
    let de = serde::de::value::U128Deserializer::<Error>::new(value);
    Value::deserialize(de)
}

/// Probe.
pub struct BaProbeBoolVisitor;
impl<'de> Visitor<'de> for BaProbeBoolVisitor {
    type Value = bool;
    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("bool witness")
    }
    fn visit_bool<E>(self, value: bool) -> Result<bool, E> {
        Ok(value)
    }
}

/// Probe.
pub struct BaProbeI8Visitor;
impl<'de> Visitor<'de> for BaProbeI8Visitor {
    type Value = i8;
    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("i8 witness")
    }
    fn visit_i64<E>(self, value: i64) -> Result<i8, E> {
        Ok(value as i8)
    }
    fn visit_u64<E>(self, value: u64) -> Result<i8, E> {
        Ok(value as i8)
    }
    fn visit_f64<E>(self, _value: f64) -> Result<i8, E> {
        Ok(0)
    }
}

/// Probe.
pub struct BaProbeStringVisitor;
impl<'de> Visitor<'de> for BaProbeStringVisitor {
    type Value = String;
    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("string witness")
    }
    fn visit_string<E>(self, value: String) -> Result<String, E> {
        Ok(value)
    }
}
'''

REEXPORT = "\npub use self::de::{ba_probe_bool_owned, ba_probe_bool_ref, ba_probe_i8_ref, ba_probe_key_bool, ba_probe_string_owned, ba_probe_unit_owned, ba_probe_unit_ref, ba_probe_i128_value, ba_probe_u128_value};\n"

ORACLE = r'''
use serde_json::Value;
use serde_json::value::{ba_probe_bool_owned, ba_probe_bool_ref, ba_probe_i8_ref, ba_probe_key_bool, ba_probe_string_owned, ba_probe_unit_owned, ba_probe_unit_ref, ba_probe_i128_value, ba_probe_u128_value};
fn show<T: std::fmt::Debug>(label: &str, r: Result<T, serde_json::Error>) {
    match r {
        Ok(v) => println!("{label}: ok {v:?}"),
        Err(e) => println!("{label}: err {} line {} col {}", e, e.line(), e.column()),
    }
}
fn show_value(label: &str, r: Result<Value, serde_json::Error>) {
    match r {
        Ok(Value::Number(n)) => {
            if let Some(v) = n.as_i64() {
                println!("{label}: i64 {v}");
            } else if let Some(v) = n.as_u64() {
                println!("{label}: u64 {v}");
            } else {
                println!("{label}: number");
            }
        }
        Ok(v) => println!("{label}: other {v:?}"),
        Err(e) => println!("{label}: err {} line {} col {}", e, e.line(), e.column()),
    }
}
fn main() {
    show("bool_ref_true", ba_probe_bool_ref(&Value::Bool(true)));
    show("bool_ref_null", ba_probe_bool_ref(&Value::Null));
    show("bool_owned_false", ba_probe_bool_owned(Value::Bool(false)));
    show("bool_owned_null", ba_probe_bool_owned(Value::Null));
    show("bool_owned_str", ba_probe_bool_owned(Value::String("abc".into())));
    show("i8_ref_num", ba_probe_i8_ref(&Value::from(7i64)));
    show("i8_ref_bool", ba_probe_i8_ref(&Value::Bool(true)));
    show("string_owned", ba_probe_string_owned(Value::String("abc".into())));
    show("string_owned_bool", ba_probe_string_owned(Value::Bool(false)));
    show("key_bool_true", ba_probe_key_bool("true"));
    show("key_bool_false", ba_probe_key_bool("false"));
    show("key_bool_x", ba_probe_key_bool("x"));
    show("unit_owned_none", ba_probe_unit_owned(None));
    show("unit_owned_null", ba_probe_unit_owned(Some(Value::Null)));
    show("unit_owned_bool", ba_probe_unit_owned(Some(Value::Bool(true))));
    show("unit_ref_null", ba_probe_unit_ref(Some(Value::Null)));
    show("unit_ref_str", ba_probe_unit_ref(Some(Value::String("x".into()))));
    show("unit_ref_seq", ba_probe_unit_ref(Some(Value::Array(Vec::new()))));
    show_value("i128_pos", ba_probe_i128_value(42i128));
    show_value("i128_neg", ba_probe_i128_value(-5i128));
    show_value("i128_u64max", ba_probe_i128_value(u64::MAX as i128));
    show_value("i128_over", ba_probe_i128_value((u64::MAX as i128) + 1));
    show_value("i128_min", ba_probe_i128_value(i128::MIN));
    show_value("u128_pos", ba_probe_u128_value(42u128));
    show_value("u128_max", ba_probe_u128_value(u64::MAX as u128));
    show_value("u128_over", ba_probe_u128_value((u64::MAX as u128) + 1));
}
'''


def visitor_impls(generated, visitor, output, methods):
    trait = "BaTrait_serde_de_Visitor"
    signatures = generated.split(f"pub trait {trait}<Self_Value> {{", 1)[1].split("\n}", 1)[0]
    yield f"impl {trait}<{output}> for {visitor} {{"
    for signature in signatures.strip().splitlines():
        name = signature.split("fn ", 1)[1].split("(", 1)[0]
        body = "assert false"
        if name == "expecting":
            body = f"value__de__{visitor}_expecting(arg0)"
        elif name.removesuffix("_error__Error") in methods:
            method = name.removesuffix("_error__Error")
            body = f"value__de__{visitor}_{method}<Error>(move arg0, arg1)"
        yield signature.replace("Self_Value", output) + " { " + body + " }"
    yield "}"
    yield f"""impl BaShared_serde_de_Error_invalid_type<Error> for {visitor} {{
    fn invoke(input: Ext_serde__de__Unexpected, object: Self) -> Error {{
        let message = "invalid type: ".clone()
        let actual = match input {{
            .Unit => Ext_serde__de__Unexpected.Unit,
            .Bool {{ field0: flag }} => Ext_serde__de__Unexpected.Bool {{ field0: flag }},
            _ => {{ assert false }},
        }}
        message.push(error__JsonUnexpected__a__fmt(JsonUnexpected {{ field0: move actual }}))
        message.push(", expected ")
        message.push(value__de__{visitor}_expecting(object))
        Error {{ err: ErrorImpl {{ code: ErrorCode.Message {{ field0: move message }}, line: 0, column: 0 }} }}
    }}
}}"""


def installed():
    if not shutil.which("rustup") or not shutil.which("blood") or not shutil.which("cargo"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(
    (JSON_ROOT / "Cargo.toml").exists() and installed(),
    "requires serde_json, Blood, cargo and the pinned rustc-dev nightly",
)
class JsonExpectedDynamic(unittest.TestCase):
    def test_dyn_expected_recovers_concrete_visitor_error_text(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "serde_json"
            shutil.copytree(
                JSON_ROOT,
                source,
                ignore=shutil.ignore_patterns("target", ".git"),
                symlinks=True,
            )
            de = source / "src/value/de.rs"
            de.write_text(de.read_text() + PROBE)
            value_mod = source / "src/value/mod.rs"
            value_mod.write_text(value_mod.read_text() + REEXPORT)

            oracle_crate = root / "oracle"
            (oracle_crate / "src").mkdir(parents=True)
            (oracle_crate / "Cargo.toml").write_text(
                '[package]\nname="jsonexpectedoracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\nserde_json={path="' + str(source) + '"}\n'
            )
            (oracle_crate / "src/main.rs").write_text(ORACLE)
            oracle_output = subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=oracle_crate, text=True
            ).splitlines()
            self.assertEqual(len(oracle_output), 26)
            oracle = {}
            for line in oracle_output:
                label, result = line.split(": ", 1)
                oracle[label] = result
            self.assertEqual(oracle["bool_ref_true"], "ok true")
            self.assertEqual(oracle["i8_ref_num"], "ok 7")
            self.assertEqual(
                oracle["key_bool_x"],
                'err invalid type: string "x", expected bool witness line 0 col 0',
            )
            self.assertEqual(oracle["i128_pos"], "i64 42")
            self.assertEqual(oracle["i128_neg"], "i64 -5")
            self.assertEqual(oracle["i128_u64max"], f"u64 {2**64 - 1}")
            self.assertEqual(oracle["u128_pos"], "i64 42")
            self.assertEqual(oracle["u128_max"], f"u64 {2**64 - 1}")
            for label in ["i128_over", "i128_min", "u128_over"]:
                self.assertEqual(oracle[label], "err JSON number out of range line 0 col 0")

            port = root / "port"
            translated = subprocess.run(
                [*CLI, source / "Cargo.toml", port], text=True, capture_output=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f for f in report["functions"]}
            for name in [
                "ba_probe_bool_ref",
                "ba_probe_bool_owned",
                "ba_probe_i8_ref",
                "ba_probe_string_owned",
                "ba_probe_key_bool",
                "ba_probe_unit_owned",
                "ba_probe_unit_ref",
                "value__de___impl_serde__Deserialize__de__for_value__Value___deserialize__ValueVisitor_visit_i128",
                "value__de___impl_serde__Deserialize__de__for_value__Value___deserialize__ValueVisitor_visit_u128",
                "value__de__VariantDeserializer_unit_variant",
                "value__de__VariantRefDeserializer__de__unit_variant",
            ]:
                self.assertIsNone(functions[name]["todo"], name)
            self.assertEqual(
                functions["de__VariantAccess__a__R__unit_variant"]["todo"],
                "call to serde::de::impls::<impl serde::Deserialize<'de> for ()>::deserialize",
            )
            instances = {f["name"]: f for f in report["instances"]}
            for name in [
                "__de_value__Value_deserialize_bool__value__de__BaProbeBoolVisitor",
                "value__Value_deserialize_bool__value__de__BaProbeBoolVisitor",
                "__de_value__Value_deserialize_i8__value__de__BaProbeI8Visitor",
                "value__Value_deserialize_string__value__de__BaProbeStringVisitor",
                "value__de__MapKeyDeserializer__de__deserialize_bool__value__de__BaProbeBoolVisitor",
            ]:
                self.assertIsNone(instances[name]["todo"], name)
            generated = (port / "port.blood").read_text()
            self.assertIn("value__de__BaProbeBoolVisitor_expecting", generated)

            def error_text(call):
                return (
                    "match (try " + call + ") { .Ok(_) => { assert false }, .Err(e) => "
                    "error__Error_fmt(e.value) }"
                )

            lines = [
                "namespace baport",
                "impl BaTrait_serde_de_Error for Error {",
                "    fn custom__str(arg0: str) -> Error { error__Error_custom<str>(move (arg0).clone()) }",
                "    fn custom_str(arg0: str) -> Error { error__Error_custom<str>(move (arg0).clone()) }",
                "}",
                *visitor_impls(generated, "BaProbeBoolVisitor", "bool", {"visit_bool"}),
                *visitor_impls(generated, "BaProbeI8Visitor", "i8", {"visit_i64", "visit_u64", "visit_f64"}),
                "",
                'test "expected dynamic visitors" {',
                "    assert (__de_value__Value_deserialize_bool<bool, BaProbeBoolVisitor>(Value.Bool { field0: true }, move BaProbeBoolVisitor {}))? == true",
                "    assert (value__Value_deserialize_bool<bool, BaProbeBoolVisitor>(move Value.Bool { field0: false }, move BaProbeBoolVisitor {}))? == false",
                "    assert (__de_value__Value_deserialize_i8<i8, BaProbeI8Visitor>(value__Value_from_4(7i64), move BaProbeI8Visitor {}))? == 7i8",
                "    assert (__de_value__Value_deserialize_i8__value__de__BaProbeI8Visitor(value__Value_from_4(7i64), move BaProbeI8Visitor {}))? == 7i8",
                '    let generic_key = MapKeyDeserializer { key: BaCowStr.Borrowed { field0: "true" } }',
                "    assert (value__de__MapKeyDeserializer__de__deserialize_bool<bool, BaProbeBoolVisitor>(move generic_key, move BaProbeBoolVisitor {}))? == true",
                "    assert (ba_probe_bool_ref(Value.Bool { field0: true }))? == true",
                "    assert (ba_probe_bool_owned(move Value.Bool { field0: false }))? == false",
                "    assert (ba_probe_i8_ref(value__Value_from_4(7i64)))? == 7i8",
                '    assert (ba_probe_string_owned(move Value.String { field0: "abc" }))? == "abc"',
                '    assert (ba_probe_key_bool("true"))? == true',
                '    assert (ba_probe_key_bool("false"))? == false',
                "    assert (__de_value__Value_deserialize_bool__value__de__BaProbeBoolVisitor(Value.Bool { field0: true }, move BaProbeBoolVisitor {}))? == true",
                "    assert (value__Value_deserialize_bool__value__de__BaProbeBoolVisitor(move Value.Bool { field0: false }, move BaProbeBoolVisitor {}))? == false",
                '    assert (value__Value_deserialize_string__value__de__BaProbeStringVisitor(move Value.String { field0: "abc" }, move BaProbeStringVisitor {}))? == "abc"',
                '    let keyde = MapKeyDeserializer { key: BaCowStr.Borrowed { field0: "true" } }',
                "    assert (value__de__MapKeyDeserializer__de__deserialize_bool__value__de__BaProbeBoolVisitor(move keyde, move BaProbeBoolVisitor {}))? == true",
                "    assert (ba_probe_unit_owned(Option<Value>.None))? == ()",
                "    assert (ba_probe_unit_owned(Option<Value>.Some(Value.Null)))? == ()",
                "    assert (ba_probe_unit_ref(Option<Value>.Some(Value.Null)))? == ()",
                "    assert (value__de__VariantDeserializer_unit_variant(move VariantDeserializer { value: Option<Value>.None }))? == ()",
                "    assert (value__de__VariantDeserializer_unit_variant(move VariantDeserializer { value: Option<Value>.Some(Value.Null) }))? == ()",
                "    assert (value__de__VariantRefDeserializer__de__unit_variant(move VariantRefDeserializer { value: Option<Value>.Some(Value.Null) }))? == ()",
            ]
            lines.extend([
                "    let pi128: std.Result<Value, Error> = value__de___impl_serde__Deserialize__de__for_value__Value___deserialize__ValueVisitor_visit_i128<Error>(move ValueVisitor {}, (42u64, 0u64))",
                "    match pi128 { .Ok(v) => assert value__Value_as_u64(v) == Option<u64>.Some(42u64), .Err(_) => assert false }",
                "    let ni128: std.Result<Value, Error> = value__de___impl_serde__Deserialize__de__for_value__Value___deserialize__ValueVisitor_visit_i128<Error>(move ValueVisitor {}, (18446744073709551611u64, 18446744073709551615u64))",
                "    match ni128 { .Ok(v) => assert value__Value_as_i64(v) == Option<i64>.Some(-5i64), .Err(_) => assert false }",
                "    let mi128: std.Result<Value, Error> = value__de___impl_serde__Deserialize__de__for_value__Value___deserialize__ValueVisitor_visit_i128<Error>(move ValueVisitor {}, (18446744073709551615u64, 0u64))",
                "    match mi128 { .Ok(v) => assert value__Value_as_u64(v) == Option<u64>.Some(18446744073709551615u64), .Err(_) => assert false }",
                "    let pu128: std.Result<Value, Error> = value__de___impl_serde__Deserialize__de__for_value__Value___deserialize__ValueVisitor_visit_u128<Error>(move ValueVisitor {}, (42u64, 0u64))",
                "    match pu128 { .Ok(v) => assert value__Value_as_u64(v) == Option<u64>.Some(42u64), .Err(_) => assert false }",
                "    let mu128: std.Result<Value, Error> = value__de___impl_serde__Deserialize__de__for_value__Value___deserialize__ValueVisitor_visit_u128<Error>(move ValueVisitor {}, (18446744073709551615u64, 0u64))",
                "    match mu128 { .Ok(v) => assert value__Value_as_u64(v) == Option<u64>.Some(18446744073709551615u64), .Err(_) => assert false }",
                "    let oi128: std.Result<Value, Error> = value__de___impl_serde__Deserialize__de__for_value__Value___deserialize__ValueVisitor_visit_i128<Error>(move ValueVisitor {}, (0u64, 1u64))",
                "    match oi128 { .Ok(_) => assert false, .Err(e) => assert error__Error_fmt(e) == \"JSON number out of range\" }",
                "    let min128: std.Result<Value, Error> = value__de___impl_serde__Deserialize__de__for_value__Value___deserialize__ValueVisitor_visit_i128<Error>(move ValueVisitor {}, (0u64, 9223372036854775808u64))",
                "    match min128 { .Ok(_) => assert false, .Err(e) => assert error__Error_fmt(e) == \"JSON number out of range\" }",
                "    let ou128: std.Result<Value, Error> = value__de___impl_serde__Deserialize__de__for_value__Value___deserialize__ValueVisitor_visit_u128<Error>(move ValueVisitor {}, (0u64, 1u64))",
                "    match ou128 { .Ok(_) => assert false, .Err(e) => assert error__Error_fmt(e) == \"JSON number out of range\" }",
            ])
            errors = [
                ("__de_value__Value_deserialize_bool<bool, BaProbeBoolVisitor>(Value.Null, move BaProbeBoolVisitor {})", oracle["bool_ref_null"]),
                ("value__Value_deserialize_bool<bool, BaProbeBoolVisitor>(move Value.Null, move BaProbeBoolVisitor {})", oracle["bool_owned_null"]),
                ("__de_value__Value_deserialize_i8<i8, BaProbeI8Visitor>(Value.Bool { field0: true }, move BaProbeI8Visitor {})", oracle["i8_ref_bool"]),
                ('value__de__MapKeyDeserializer__de__deserialize_bool<bool, BaProbeBoolVisitor>(move MapKeyDeserializer { key: BaCowStr.Borrowed { field0: "x" } }, move BaProbeBoolVisitor {})', oracle["key_bool_x"]),
                ("ba_probe_bool_ref(Value.Null)", oracle["bool_ref_null"]),
                ('ba_probe_bool_owned(move Value.String { field0: "abc" })', oracle["bool_owned_str"]),
                ("ba_probe_i8_ref(Value.Bool { field0: true })", oracle["i8_ref_bool"]),
                ("ba_probe_string_owned(move Value.Bool { field0: false })", oracle["string_owned_bool"]),
                ('ba_probe_key_bool("x")', oracle["key_bool_x"]),
                ('ba_probe_unit_owned(Option<Value>.Some(Value.Bool { field0: true }))', oracle["unit_owned_bool"]),
                ('ba_probe_unit_ref(Option<Value>.Some(Value.String { field0: "x" }))', oracle["unit_ref_str"]),
                ('value__de__VariantDeserializer_unit_variant(move VariantDeserializer { value: Option<Value>.Some(Value.Bool { field0: true }) })', oracle["unit_owned_bool"]),
                ('value__de__VariantRefDeserializer__de__unit_variant(move VariantRefDeserializer { value: Option<Value>.Some(Value.Array { field0: [] }) })', oracle["unit_ref_seq"]),
            ]
            for call, result in errors:
                prefix = "err "
                self.assertTrue(result.startswith(prefix), result)
                expected = result[len(prefix):].removesuffix(" line 0 col 0")
                lines.append(
                    "    assert " + error_text(call) + " == " + json.dumps(expected)
                )
            lines.append("}")
            (port / "behavior.blood").write_text("\n".join(lines) + "\n")

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port, env=env, text=True, capture_output=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, text=True, capture_output=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)


if __name__ == "__main__":
    unittest.main()
