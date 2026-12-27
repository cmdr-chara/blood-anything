"""Differential checks of generic variant access and the selected Display paths."""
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
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]
JSON = Path(os.environ.get("BLOOD_ANYTHING_SERDE_JSON", ROOT.parent / "clones/json"))

PROBE = r"""
pub(crate) struct Probe;
impl<'de> serde::de::DeserializeSeed<'de> for Probe {
    type Value = u32;
    fn deserialize<D: serde::Deserializer<'de>>(self, _: D) -> core::result::Result<u32, D::Error> {
        Ok(41)
    }
}
impl<'de> serde::de::Visitor<'de> for Probe {
    type Value = u32;
    fn expecting(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        f.write_str("variant")
    }
    fn visit_enum<A: serde::de::EnumAccess<'de>>(self, data: A) -> core::result::Result<u32, A::Error> {
        use serde::de::VariantAccess as _;
        let (key, payload) = data.variant::<alloc::string::String>()?;
        if key == "unit" {
            return Ok(44);
        }
        let value = payload.newtype_variant::<bool>()?;
        Ok(if key == "first" && value { 42 } else { 43 })
    }
    fn visit_unit<E: serde::de::Error>(self) -> core::result::Result<u32, E> {
        Ok(45)
    }
    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, _: A) -> core::result::Result<u32, A::Error> {
        Err(serde::de::Error::custom("visitor rejected sequence"))
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(self, _: A) -> core::result::Result<u32, A::Error> {
        Ok(46)
    }
}
fn show(result: Result<u32>) {
    match result {
        Ok(n) => std::println!("{}", n),
        Err(e) => std::println!("{}", e),
    }
}
#[doc(hidden)]
pub fn run_probe() {
    crate::de::probe();
    crate::value::probe();
}
"""

UNIT = r"""
    use crate::{show, Probe};
    use serde::de::VariantAccess as _;
    show(ACCESS.newtype_variant_seed(Probe));
    show(ACCESS.tuple_variant(2, Probe));
    show(ACCESS.struct_variant(&["field"], Probe));
"""

VALUES = r"""
    use serde::Deserializer as _;
    show(VariantDeserializer { value: None }.newtype_variant_seed(Probe));
    show(VariantDeserializer { value: Some(Value::Null) }.newtype_variant_seed(Probe));
    show(VariantRefDeserializer { value: None }.newtype_variant_seed(Probe));
    show(VariantRefDeserializer { value: Some(&Value::Null) }.newtype_variant_seed(Probe));
    let mut map = Map::new();
    show(map.clone().deserialize_enum("", &[], Probe));
    show((&map).deserialize_enum("", &[], Probe));
    map.insert("first".into(), Value::Bool(true));
    show(map.clone().deserialize_enum("", &[], Probe));
    show((&map).deserialize_enum("", &[], Probe));
    map.insert("second".into(), Value::Null);
    show(map.clone().deserialize_enum("", &[], Probe));
    show((&map).deserialize_enum("", &[], Probe));
    for value in [
        Value::Null, Value::Bool(true), Value::from(i64::MIN), Value::from(u64::MAX),
        Value::from(-0.0), Value::from(1.25e-22), Value::String("unit".into()),
        Value::Array(alloc::vec![]), Value::Array(alloc::vec![Value::Null]),
        Value::Object(Map::new()), Value::Object(map),
    ] {
        show(value.clone().deserialize_enum("", &[], Probe));
        show((&value).deserialize_enum("", &[], Probe));
        show(VariantDeserializer { value: Some(value.clone()) }.tuple_variant(2, Probe));
        show(VariantDeserializer { value: Some(value.clone()) }.struct_variant(&["field"], Probe));
        show(VariantRefDeserializer { value: Some(&value) }.tuple_variant(2, Probe));
        show(VariantRefDeserializer { value: Some(&value) }.struct_variant(&["field"], Probe));
    }
    show(VariantDeserializer { value: None }.tuple_variant(2, Probe));
    show(VariantDeserializer { value: None }.struct_variant(&["field"], Probe));
    show(VariantRefDeserializer { value: None }.tuple_variant(2, Probe));
    show(VariantRefDeserializer { value: None }.struct_variant(&["field"], Probe));
"""


def oracle(root):
    shutil.copytree(JSON / "src", root / "src")
    for name in ("Cargo.toml", "Cargo.lock", "build.rs"):
        if (JSON / name).is_file():
            shutil.copy2(JSON / name, root / name)
    additions = {
        "lib.rs": PROBE,
        "de.rs": "pub(crate) fn probe() {\nlet mut d = Deserializer::from_slice(b\"[]\");"
                 + UNIT.replace("ACCESS", "UnitVariantAccess::new(&mut d)") + "}",
        "value/mod.rs": "pub(crate) use self::de::probe;",
        "value/de.rs": "pub(crate) fn probe() {" + UNIT.replace("ACCESS", "UnitOnly") + VALUES + "}",
    }
    for file, source in additions.items():
        with (root / "src" / file).open("a") as stream:
            stream.write("\n" + source + "\n")
    (root / "src/main.rs").write_text("fn main() { serde_json::run_probe(); }\n")
    return subprocess.check_output(
        ["cargo", "+nightly-2026-10-01", "run", "--quiet", "--bin", "serde_json"],
        cwd=root, text=True,
    ).splitlines()


def witnesses(port):
    # The translator collects trait methods across the entire crate. An
    # unexpected callback produces a distinct sentinel and fails the test.
    source = (port / "port.blood").read_text()
    yield "struct Probe {}"
    for trait in ("DeserializeSeed", "Visitor"):
        name = "BaTrait_serde_de_" + trait
        methods = re.search(r"pub trait " + name + r"<Self_Value> \{(.*?)\n\}", source, re.S)[1]
        yield f"impl {name}<u32> for Probe {{"
        for method in methods.strip().splitlines():
            result = ".Ok(99)"
            if "fn expecting(" in method:
                result = '"variant"'
            elif re.search(r"fn deserialize_{1,2}value__Value\(", method):
                result = ".Ok(41)"
            elif "fn visit_enum_value__de__Enum" in method:
                result = """
                    let valid = match arg1.value {
                        .Some(.Bool { field0: flag }) => flag,
                        _ => false
                    }
                    .Ok(if arg1.variant == "unit" { 44 } else if arg1.variant == "first" && valid { 42 } else { 43 })
                """
            elif "fn visit_unit_error__Error(" in method:
                result = ".Ok(45)"
            elif "fn visit_seq_value__de__" in method:
                result = '.Err(error__Error_syntax(ErrorCode.Message { field0: "visitor rejected sequence" }, 0, 0))'
            elif "fn visit_map_value__de__" in method:
                result = ".Ok(46)"
            yield method.replace("Self_Value", "u32") + f" {{ {result} }}"
        yield "}"


def cases():
    for prefix, types, receiver in (
        ("de__UnitVariantAccess__a__R__", "SliceRead, u32, Probe", "mut d"),
        ("value__de__UnitOnly_", "u32, Probe", "move UnitOnly {}"),
    ):
        for method, args in (("newtype_variant_seed", ""), ("tuple_variant", "2, "),
                             ("struct_variant", '["field"], ')):
            yield f"{prefix}{method}<{types}>({receiver}, {args}move Probe {{}})"
    for kind, suffix in (("VariantDeserializer", "_"), ("VariantRefDeserializer", "__de__")):
        for payload in ("None", "Some(Value.Null)"):
            yield (f"value__de__{kind}{suffix}newtype_variant_seed<u32, Probe>"
                   f"(move {kind} {{ value: Option<Value>.{payload} }}, move Probe {{}})")
    for length in range(3):
        entries = ", ".join(('("first", Value.Bool { field0: true })', '("second", Value.Null)')[:length])
        for prefix, mode in (("", "move "), ("__de_", "")):
            yield (f"{prefix}map__Map_alloc__string__String__value__Value__deserialize_enum<u32, Probe>"
                   f'({mode}Map<str, Value> {{ map: [{entries}] }}, "", [], move Probe {{}})')
    for value in (
        "Value.Null", "Value.Bool { field0: true }",
        "Value.Number { field0: Number { n: N.NegInt { field0: -9223372036854775807i64 - 1i64 } } }",
        "Value.Number { field0: Number { n: N.PosInt { field0: 18446744073709551615u64 } } }",
        "Value.Number { field0: Number { n: N.Float { field0: -0.0f64 } } }",
        "Value.Number { field0: Number { n: N.Float { field0: 1.25e-22f64 } } }",
        'Value.String { field0: "unit" }', "Value.Array { field0: [] }",
        "Value.Array { field0: [Value.Null] }",
        "Value.Object { field0: Map<str, Value> { map: [] } }",
        f"Value.Object {{ field0: Map<str, Value> {{ map: [{entries}] }} }}",
        None,
    ):
        if value is not None:
            for prefix, mode in (("", "move "), ("__de_", "")):
                yield (f'{prefix}value__Value_deserialize_enum<u32, Probe>'
                       f'({mode}{value}, "", [], move Probe {{}})')
        payload = f"Some({value})" if value is not None else "None"
        for kind, suffix in (("VariantDeserializer", "_"), ("VariantRefDeserializer", "__de__")):
            for method, arg in (("tuple_variant", "2"), ("struct_variant", '["field"]')):
                yield (f"value__de__{kind}{suffix}{method}<u32, Probe>"
                       f"(move {kind} {{ value: Option<Value>.{payload} }}, {arg}, move Probe {{}})")


@unittest.skipUnless((JSON / "Cargo.toml").is_file() and shutil.which("blood"),
                     "requires pinned serde_json and native Blood")
class JsonExpected(unittest.TestCase):
    def test_known_variants(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            subprocess.run([*CLI, JSON / "Cargo.toml", port], check=True, stdout=subprocess.PIPE)
            expected = oracle(root)
            self.assertEqual(len(expected), 86)
            tests = ["namespace baport", *witnesses(port)]
            for i, (call, result) in enumerate(zip(cases(), expected, strict=True)):
                if result.isdigit():
                    assertion = f"assert match outcome {{ .Ok(n) => n == {result}, .Err(_) => false }}"
                else:
                    assertion = f"""
    let text: str = match outcome {{
        .Ok(_) => "",
        .Err(e) => error__Error_fmt(e.value)
    }}
    assert text == {json.dumps(result)}
"""
                setup = check = ""
                if "mut d" in call:
                    setup = "let d = de__Deserializer_read__SliceRead__a___from_slice([91, 93])"
                    check = "assert d.read.index == 0"
                tests.append(f"""
test "variant {i}" {{
    {setup}
    let outcome = try {call}
    {check}
    {assertion}
}}
""")
            (port / "variant_test.blood").write_text("\n".join(tests))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            for command in (["check", "--json", "--all-errors"], ["test", "--engine", "native"]):
                run = subprocess.run(["blood", *command, "--db", root / command[0]], cwd=port, env=env,
                                     text=True, capture_output=True)
                output = run.stdout + run.stderr
                self.assertEqual(run.returncode, 0, output)
            self.assertIn("executed=86 passed=86 failed=0", output, output)
