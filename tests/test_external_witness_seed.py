import json
import subprocess
import tempfile
import unittest
from pathlib import Path

CLI = [
    "python3",
    "/tmp/ba-extwit/skills/blood-anything/scripts/ba.py",
    "translate",
    "--rustc",
]

DEP = '''
pub struct Number(pub u64);
pub trait Deserializer {
    type Error;
    fn any(self) -> Result<Number, Self::Error>;
    fn unused_extra(self) -> Result<Number, Self::Error>;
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
    fn unused_extra(self) -> Result<Number, E> {
        Ok(Number(self.value + 1))
    }
}
'''

APP = '''
use depwit::{Deserializer, I128Deserializer, Number};
pub enum Value { Num(Number) }
pub fn visit_i128<E>(value: u64) -> Result<Value, E> where E: std::fmt::Debug {
    let de = I128Deserializer::<E>::new(value % 200);
    deserialize_number(de).map(Value::Num)
}
pub fn deserialize_number<D>(de: D) -> Result<Number, D::Error> where D: Deserializer {
    de.any()
}
fn unwrap(v: Value) -> u64 { match v { Value::Num(n) => n.0 } }
pub fn probe(x: u32) -> u32 {
    match visit_i128::<std::num::ParseIntError>((x % 100) as u64) {
        Ok(v) => unwrap(v) as u32,
        Err(_) => 0,
    }
}
'''

# Reference outputs computed by compiling the same chain in Rust:
# probe(x) = x for x in 0..32 because x % 100 == x % 200 == x there.
REFERENCE = {0: 0, 1: 1, 17: 17, 31: 31}


def write_fixture(root: Path):
    dep = root / "dep"
    app = root / "app"
    (dep / "src").mkdir(parents=True)
    (app / "src").mkdir(parents=True)
    (dep / "Cargo.toml").write_text(
        '[package]\nname = "depwit"\nversion = "0.1.0"\nedition = "2021"\n'
    )
    (dep / "src" / "lib.rs").write_text(DEP)
    (app / "Cargo.toml").write_text(
        '[package]\nname = "appwit"\nversion = "0.1.0"\nedition = "2021"\n'
        "\n[dependencies]\ndepwit = { path = \"../dep\" }\n"
    )
    (app / "src" / "lib.rs").write_text(APP)
    return app / "Cargo.toml"


class ExternalWitnessSeed(unittest.TestCase):
    def translate(self, root: Path):
        manifest = write_fixture(root)
        out = root / "out"
        subprocess.run(
            [*CLI, str(manifest), str(out)],
            capture_output=True,
            text=True,
            check=True,
            timeout=600,
        )
        return out

    def test_external_method_seeded_and_differential(self):
        with tempfile.TemporaryDirectory() as temporary:
            out = self.translate(Path(temporary))
            report = json.loads((out / "translation.json").read_text())
            by_name = {f["name"]: f for f in report["functions"]}
            seeded = [n for n in by_name if "I128Deserializer" in n and n.endswith("__any")]
            self.assertEqual(len(seeded), 1, f"missing seeded method: {list(by_name)}")
            unused = [n for n in by_name if "unused_extra" in n]
            self.assertEqual(unused, [], "unexercised impl method must not be seeded")
            self.assertIsNone(by_name[seeded[0]].get("todo"))
            self.assertIsNone(by_name["visit_i128"].get("todo"))
            self.assertIsNone(by_name["probe"].get("todo"))
            blood = (out / "port.blood").read_text()
            # The witness impl forwards to the seeded external body.
            self.assertIn("impl<E> BaTrait_depwit_Deserializer<E> for Ext_depwit__I128Deserializer<E>", blood)
            checks = "\n".join(
                f"    assert probe({x}u32) == {y}u32" for x, y in REFERENCE.items()
            )
            (out / "direct_test.blood").write_text(
                'namespace baport\n\ntest "external witness chain matches rust" {\n'
                + checks
                + "\n}\n"
            )
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--json", "--db", out / "db"],
                cwd=out,
                capture_output=True,
                text=True,
                timeout=600,
            )
            outcome = json.loads(result.stdout)
            self.assertEqual(outcome["passed"], 1)
            self.assertEqual(outcome["failed"], 0)
            self.assertEqual(outcome["executed"], 1)

    def test_unreached_external_impl_not_seeded(self):
        # Without a solver-proven forwarding need, no external method enters
        # the translation: seeding is witness-driven only.
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            manifest = write_fixture(root)
            app = manifest.parent / "src" / "lib.rs"
            app.write_text(
                "use depwit::Number;\npub fn probe(x: u32) -> u32 {\n"
                "    let n = Number(x as u64);\n    n.0 as u32\n}\n"
            )
            out = root / "out"
            subprocess.run(
                [*CLI, str(manifest), str(out)],
                capture_output=True,
                text=True,
                check=True,
                timeout=600,
            )
            report = json.loads((out / "translation.json").read_text())
            seeded = [f["name"] for f in report["functions"] if "I128Deserializer" in f["name"]]
            self.assertEqual(seeded, [])


    def test_serde_shape_lifetime_bound_chain(self):
        # The real serde shape: lifetime-parametric trait with a bounded
        # associated error type, static generic Number::deserialize, and a
        # concrete marker impl of the bound trait. The whole chain must
        # translate, check, and match the Rust reference outputs.
        dep = """
pub trait Error: Sized {}

pub trait Deserializer<'de>: Sized {
    type Error: Error;
    fn deserialize_any_u64(self) -> Result<u64, Self::Error>;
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

impl<'de, E> Deserializer<'de> for I128Deserializer<E>
where
    E: Error,
{
    type Error = E;
    fn deserialize_any_u64(self) -> Result<u64, E> {
        Ok(self.value)
    }
}
"""
        app = """
use depwit::{Deserializer, Error, I128Deserializer};

pub struct Number(pub u64);

pub struct NumError;
impl Error for NumError {}

pub trait Deserialize<'de>: Sized {
    fn deserialize_number<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>;
}

impl<'de> Deserialize<'de> for Number {
    fn deserialize_number<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any_u64().map(Number)
    }
}

pub fn visit_i128<E>(value: u64) -> Result<Number, E>
where
    E: Error,
{
    let de = I128Deserializer::<E>::new(value % 200);
    Number::deserialize_number(de)
}

pub fn probe(x: u32) -> u32 {
    match visit_i128::<NumError>((x % 100) as u64) {
        Ok(n) => n.0 as u32,
        Err(_) => 0,
    }
}
"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            depd = root / "dep"
            appd = root / "app"
            (depd / "src").mkdir(parents=True)
            (appd / "src").mkdir(parents=True)
            (depd / "Cargo.toml").write_text(
                '[package]\nname = "depwit"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (depd / "src" / "lib.rs").write_text(dep)
            (appd / "Cargo.toml").write_text(
                '[package]\nname = "appwit"\nversion = "0.1.0"\nedition = "2021"\n'
                "\n[dependencies]\ndepwit = { path = \"../dep\" }\n"
            )
            (appd / "src" / "lib.rs").write_text(app)
            out = root / "out"
            subprocess.run(
                [*CLI, str(appd / "Cargo.toml"), str(out)],
                capture_output=True,
                text=True,
                check=True,
                timeout=600,
            )
            report = json.loads((out / "translation.json").read_text())
            by_name = {f["name"]: f for f in report["functions"]}
            self.assertIsNone(by_name["probe"].get("todo"))
            self.assertIsNone(by_name["visit_i128"].get("todo"))
            blood = (out / "port.blood").read_text()
            # The impl bound is preserved on the witness, propagated into the
            # generic caller, and the concrete marker row is emitted.
            self.assertIn("impl<E: BaTrait_depwit_Error>", blood)
            self.assertIn("E: BaTrait_depwit_Error", blood)
            self.assertIn("impl BaTrait_depwit_Error for NumError", blood)
            checks = "\n".join(
                f"    assert probe({x}u32) == {y}u32" for x, y in REFERENCE.items()
            )
            (out / "direct_test.blood").write_text(
                'namespace baport\n\ntest "serde-shape chain matches rust" {\n'
                + checks
                + "\n}\n"
            )
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--json", "--db", out / "db"],
                cwd=out,
                capture_output=True,
                text=True,
                timeout=600,
            )
            outcome = json.loads(result.stdout)
            self.assertEqual(outcome["passed"], 1)
            self.assertEqual(outcome["failed"], 0)


if __name__ == "__main__":
    unittest.main()
