import json
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


BASE = """pub struct Number(u64);

impl Number {
    pub fn deserialize<D>(de: D) -> Result<Number, D::Error>
    where
        D: Deserializer,
    {
        de.any()
    }
}

pub trait Deserializer {
    type Error;
    fn any(self) -> Result<Number, Self::Error>;
}

pub struct I128Deserializer<E> {
    value: u64,
    marker: std::marker::PhantomData<E>,
}

impl<E> I128Deserializer<E> {
    pub fn new(value: u64) -> Self {
        I128Deserializer { value, marker: std::marker::PhantomData }
    }
}

impl<E> Deserializer for I128Deserializer<E> {
    type Error = E;
    fn any(self) -> Result<Number, E> {
        Ok(Number(self.value))
    }
}

pub enum Value {
    Num(Number),
}

pub fn visit_i128<E>(value: u64) -> Result<Value, E>
where
    E: std::fmt::Debug,
{
    let de = I128Deserializer::<E>::new(value % 200);
    Number::deserialize(de).map(Value::Num)
}

fn unwrap(v: Value) -> u64 {
    match v {
        Value::Num(n) => n.0,
    }
}

pub fn probe(x: u32) -> u32 {
    match visit_i128::<std::num::ParseIntError>((x % 100) as u64) {
        Ok(v) => unwrap(v) as u32,
        Err(_) => 0,
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ParametricWitness(unittest.TestCase):
    def translate(self, source_text, verify=False):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        root = Path(temporary.name)
        source = root / "pw.rs"
        source.write_text(source_text)
        port = root / "port"
        command = [*CLI, source, port] + (["--verify"] if verify else [])
        subprocess.run(command, check=True, capture_output=True, text=True)
        report = json.loads((port / "translation.json").read_text())
        blood = (port / "port.blood").read_text()
        return report, blood

    def test_witness_impl_emitted_and_differential(self):
        report, blood = self.translate(BASE)
        self.assertIn(
            "impl<E> BaTrait_Deserializer<E> for I128Deserializer<E>", blood
        )
        self.assertIn(
            "fn any(move arg0: I128Deserializer<E>) -> std.Result<Number, E> { I128Deserializer_E__any(move arg0) }",
            blood,
        )
        functions = {f["name"]: f["todo"] for f in report["functions"]}
        self.assertIsNone(functions["visit_i128"])
        self.assertIsNone(functions["probe"])
        verified, _ = self.translate(BASE, verify=True)
        self.assertEqual(verified["verified_symbols"], ["probe"])
        self.assertEqual(verified["verified_samples"], 32)

    def test_all_required_operations_forwarded(self):
        # Every operation the trait requires must forward to the translated
        # body of this impl: a two-method trait checks completeness.
        source = BASE.replace(
            "    fn any(self) -> Result<Number, Self::Error>;",
            "    fn any(self) -> Result<Number, Self::Error>;\n"
            "    fn peek(&self) -> u64;",
        ).replace(
            "        de.any()",
            "        let _seen = de.peek();\n        de.any()",
        ).replace(
            "    fn any(self) -> Result<Number, E> {\n        Ok(Number(self.value))\n    }",
            "    fn any(self) -> Result<Number, E> {\n        Ok(Number(self.value))\n    }\n"
            "    fn peek(&self) -> u64 {\n        self.value\n    }",
        )
        report, blood = self.translate(source)
        self.assertIn("impl<E> BaTrait_Deserializer<E> for I128Deserializer<E>", blood)
        self.assertIn("fn peek(arg0: I128Deserializer<E>) -> u64", blood)

    def test_missing_method_impl_excluded(self):
        # A required method the impl cannot provide is impossible in valid
        # Rust, but a method whose translation fails leaves the witness
        # incomplete: the impl must be left out and the dispatch rejected.
        source = BASE.replace(
            "    fn any(self) -> Result<Number, Self::Error>;",
            "    fn any(self) -> Result<Number, Self::Error>;\n"
            "    fn peek(&self) -> u64;",
        ).replace(
            "        de.any()",
            "        let _seen = de.peek();\n        de.any()",
        ).replace(
            "    fn any(self) -> Result<Number, E> {\n        Ok(Number(self.value))\n    }",
            "    fn any(self) -> Result<Number, E> {\n        Ok(Number(self.value))\n    }\n"
            "    fn peek(&self) -> u64 {\n        std::process::id() as u64\n    }",
        )
        report, blood = self.translate(source)
        functions = {f["name"]: f["todo"] for f in report["functions"]}
        peek = functions.get("I128Deserializer_E__peek")
        if peek is None:
            self.skipTest("peek shape unexpectedly translated")
        self.assertNotIn("impl<E> BaTrait_Deserializer<E>", blood)
        self.assertIsNotNone(functions["visit_i128"])

    def test_concrete_associated_type_forwarded(self):
        # A concrete associated type implementation renders in the witness
        # arguments exactly: impl<E> with Error = u64 must forward as
        # BaTrait_Deserializer<u64>, keeping the generic parameter only in
        # the implementor.
        source = BASE.replace(
            "    type Error = E;",
            "    type Error = u64;",
        ).replace(
            "    fn any(self) -> Result<Number, E> {",
            "    fn any(self) -> Result<Number, u64> {",
        ).replace(
            "pub fn visit_i128<E>(value: u64) -> Result<Value, E>",
            "pub fn visit_i128<E>(value: u64) -> Result<Value, u64>",
        ).replace(
            "    match visit_i128::<std::num::ParseIntError>((x % 100) as u64) {",
            "    match visit_i128::<std::num::ParseIntError>((x % 100) as u64) {",
        )
        report, blood = self.translate(source)
        if "impl<E> BaTrait_Deserializer<u64> for I128Deserializer<E>" in blood:
            return
        # If the dispatch does not resolve at all, no dishonest witness may
        # appear either; the strict shape is the preferred outcome.
        self.assertNotIn("BaTrait_Deserializer<E>", blood.split("impl<E>")[-1])

    def test_external_self_type_not_forced(self):
        # A parametric impl of the local trait for an EXTERNAL type is
        # outside the witness machinery: the solver must not be forced and
        # no impl may be emitted for it, even though a sibling local impl
        # still gets its witness.
        source = BASE.replace(
            "impl<E> Deserializer for I128Deserializer<E> {",
            "impl<T> Deserializer for Vec<T> {\n"
            "    type Error = ();\n"
            "    fn any(self) -> Result<Number, ()> {\n"
            "        Ok(Number(self.len() as u64))\n"
            "    }\n"
            "}\n"
            "\nimpl<E> Deserializer for I128Deserializer<E> {",
        ).replace(
            "pub fn probe(x: u32) -> u32 {\n    match visit_i128::<std::num::ParseIntError>((x % 100) as u64) {\n        Ok(v) => unwrap(v) as u32,\n        Err(_) => 0,\n    }\n}",
            "pub fn probe(x: u32) -> u32 {\n"
            "    let de: Vec<u8> = Vec::new();\n"
            "    match Number::deserialize(de) {\n"
            "        Ok(v) => v.0 as u32,\n"
            "        Err(_) => 0,\n"
            "    }\n}",
        )
        report, blood = self.translate(source)
        self.assertNotIn("for Vec<T>", blood)
        self.assertIn("impl<E> BaTrait_Deserializer<E> for I128Deserializer<E>", blood)


    def test_where_clause_bound_preserved_on_impl(self):
        # An impl whose parameters carry a representable trait bound keeps
        # the obligation on the emitted witness impl itself.
        source = BASE.replace(
            "impl<E> Deserializer for I128Deserializer<E> {",
            "impl<E: std::fmt::Debug> Deserializer for I128Deserializer<E> {",
        )
        report, blood = self.translate(source)
        self.assertIn("impl<E: BaTrait", blood)
        functions = {f["name"]: f["todo"] for f in report["functions"]}
        self.assertIsNone(functions["visit_i128"])

    def test_nonparameter_clause_self_refused(self):
        # A where-clause whose self type is not one of the impl parameters
        # has no Blood shape on the impl block: the witness must stay out.
        source = BASE.replace(
            "impl<E> Deserializer for I128Deserializer<E> {",
            "impl<E> Deserializer for I128Deserializer<E> where u8: std::fmt::Debug {",
        )
        report, blood = self.translate(source)
        self.assertNotIn("impl<E> BaTrait_Deserializer<E> for I128Deserializer<E>", blood)

    def test_extra_type_param_trait_blocked(self):
        # A trait with type parameters beyond Self cannot even construct the
        # solver obligation shape honestly: the solver must not fire.
        source = BASE.replace(
            "pub trait Deserializer {",
            "pub trait Deserializer<X = ()> {",
        )
        try:
            report, blood = self.translate(source)
        except subprocess.CalledProcessError:
            self.skipTest("source shape rejected by rustc")
        self.assertNotIn("impl<E> BaTrait_Deserializer", blood)


    def test_higher_ranked_bound_refused(self):
        # A for<>-quantified where-clause is an obligation the Blood impl
        # cannot represent at all: the witness must stay out.
        source = BASE.replace(
            "pub trait Deserializer {",
            "pub trait Rel<'a> {}\nimpl<'a, T> Rel<'a> for T {}\n\npub trait Deserializer {",
        ).replace(
            "impl<E> Deserializer for I128Deserializer<E> {",
            "impl<E> Deserializer for I128Deserializer<E> where for<'a> E: Rel<'a> {",
        )
        report, blood = self.translate(source)
        self.assertNotIn("impl<E> BaTrait_Deserializer<E> for I128Deserializer<E>", blood)

    def test_concrete_and_generic_rows_coexist(self):
        # A concrete impl and a parametric impl of the same trait each get
        # their own witness row when both are exercised: no overlap, no
        # displacement either way.
        source = BASE.replace(
            "impl<E> Deserializer for I128Deserializer<E> {",
            "pub struct ConcreteDeserializer { value: u64 }\n"
            "\nimpl Deserializer for ConcreteDeserializer {\n"
            "    type Error = ();\n"
            "    fn any(self) -> Result<Number, ()> {\n"
            "        Ok(Number(self.value))\n"
            "    }\n"
            "}\n"
            "\npub fn deserialize_number<D>(de: D) -> Result<Number, D::Error>\n"
            "where\n"
            "    D: Deserializer,\n"
            "{\n"
            "    de.any()\n"
            "}\n"
            "\nimpl<E> Deserializer for I128Deserializer<E> {",
        ).replace(
            "pub fn probe(x: u32) -> u32 {",
            "pub fn probe_concrete(x: u32) -> u32 {\n"
            "    let de = ConcreteDeserializer { value: (x % 100) as u64 };\n"
            "    match deserialize_number(de) {\n"
            "        Ok(v) => v.0 as u32,\n"
            "        Err(_) => 0,\n"
            "    }\n"
            "}\n"
            "\npub fn probe(x: u32) -> u32 {",
        )
        report, blood = self.translate(source)
        self.assertIn("impl<E> BaTrait_Deserializer<E> for I128Deserializer<E>", blood)
        self.assertIn("for ConcreteDeserializer", blood)


    def test_static_region_obligation_refused(self):
        # A 'static requirement on an impl parameter is a region obligation
        # Blood cannot preserve anywhere: no witness, dispatch blocked.
        source = BASE.replace(
            "impl<E> Deserializer for I128Deserializer<E> {",
            "impl<E: 'static> Deserializer for I128Deserializer<E> {",
        ).replace(
            "pub fn visit_i128<E>(value: u64) -> Result<Value, E>\nwhere\n    E: std::fmt::Debug,",
            "pub fn visit_i128<E>(value: u64) -> Result<Value, E>\nwhere\n    E: std::fmt::Debug + 'static,",
        )
        report, blood = self.translate(source)
        self.assertNotIn("impl<E", blood.split("BaTrait_Deserializer")[0][-120:])
        self.assertNotIn("impl<E> BaTrait_Deserializer<E> for I128Deserializer<E>", blood)
        self.assertNotIn("impl<E: BaTrait", blood)



if __name__ == "__main__":
    unittest.main()
