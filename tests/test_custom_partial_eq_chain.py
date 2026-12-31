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
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
SERDE_JSON_ROOT = Path(os.environ.get("BLOOD_ANYTHING_SERDE_JSON", ROOT.parent / "clones" / "json"))
SERDE_JSON = SERDE_JSON_ROOT / "Cargo.toml"

CHAIN = r"""
#[derive(Copy, Clone)]
enum N { Pos(u64), Float(f64) }
impl PartialEq for N {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (N::Pos(a), N::Pos(b)) => a == b,
            (N::Float(a), N::Float(b)) => a == b,
            _ => false,
        }
    }
}
impl Eq for N {}
#[derive(Clone, PartialEq, Eq)]
pub struct Number { n: N }
#[derive(Clone, PartialEq, Eq)]
pub enum Value { Null, Number(Number), Text(String), List(Vec<Value>) }
pub fn compare(left: &Value, right: &Value) -> bool { left == right }
pub fn numbers(left: &Number, right: &Number) -> bool { left == right }
"""


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class CustomPartialEqChain(unittest.TestCase):
    def test_generic_tuple_ne_preserves_override_and_short_circuit(self):
        source = """
#[derive(Clone, Copy)]
pub struct Item { pub value: u8 }
impl PartialEq for Item {
    fn eq(&self, rhs: &Self) -> bool { self.value == rhs.value }
    fn ne(&self, rhs: &Self) -> bool {
        assert!(self.value != 99);
        self.value < rhs.value
    }
}
pub fn differs<T: PartialEq + Copy>(a: (u32, u32, T), b: (u32, u32, T)) -> bool {
    a != b
}
pub fn affine<T: PartialEq>(a: (u32, T), b: (u32, T)) -> bool { a != b }
pub fn probe(x: u32, a: u8, b: u8) -> bool {
    differs((1, x, Item { value: a }), (1, 0, Item { value: b }))
}
"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            path, port = root / "input.rs", root / "port"
            path.write_text(source)
            subprocess.run([*CLI, path, port], check=True, stdout=subprocess.PIPE)
            report = json.loads((port / "translation.json").read_text())
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            self.assertIsNone(todos["differs"])
            self.assertIsNone(todos["probe"])
            self.assertTrue(todos["affine"])

            path.write_text(source + """
fn main() {
    for (x, a, b) in [(0, 3, 5), (0, 5, 3), (0, 5, 5), (1, 99, 1)] {
        println!("{x} {a} {b} {}", probe(x, a, b));
    }
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "+" + TOOLCHAIN, path, "-o", binary], check=True)
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertEqual(len(rows), 4)
            lines = ['namespace baport', 'test "tuple inequality" {']
            for row in rows:
                x, a, b, result = row.split()
                lines.append(f"    assert probe({x}, {a}, {b}) == {result}")
                lines.append(f"    assert differs<Item>((1u32, {x}u32, Item {{ value: {a} }}), "
                             f"(1u32, 0u32, Item {{ value: {b} }})) == {result}")
            (port / "tuple_test.blood").write_text("\n".join(lines + ["}"]))
            runtime = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db", "tuple_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", runtime.stdout)

    def test_recursive_chain_and_float_semantics(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(CHAIN)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            generated = (port / "port.blood").read_text()
            self.assertRegex(generated, r"while \w+ && \w+ < \w+\.len\(\)")
            self.assertIsNone(items["compare"]["todo"])
            self.assertIsNone(items["numbers"]["todo"])
            derived = {item["name"]: item for item in report["derived"]}
            self.assertIsNone(derived["Number_eq_derived"]["todo"])
            self.assertIsNone(derived["Value_eq_derived"]["todo"])

            (port / "direct_test.blood").write_text(r"""namespace baport

test "recursive custom equality chain" {
    let nan: f64 = 0.0 / 0.0
    assert compare(Value.Null, Value.Null)
    assert !compare(Value.Null, Value.Number(Number { n: N.Pos(0) }))
    assert compare(Value.Number(Number { n: N.Pos(7) }), Value.Number(Number { n: N.Pos(7) }))
    assert !compare(Value.Number(Number { n: N.Pos(7) }), Value.Number(Number { n: N.Pos(8) }))
    assert compare(Value.Number(Number { n: N.Float(1.5) }), Value.Number(Number { n: N.Float(1.5) }))
    assert compare(Value.Number(Number { n: N.Float(0.0) }), Value.Number(Number { n: N.Float(-0.0) }))
    assert !compare(Value.Number(Number { n: N.Float(nan) }), Value.Number(Number { n: N.Float(nan) }))
    assert !compare(Value.Number(Number { n: N.Pos(0) }), Value.Number(Number { n: N.Float(0.0) }))
    assert compare(Value.List([Value.Text("a"), Value.Number(Number { n: N.Pos(2) })]), Value.List([Value.Text("a"), Value.Number(Number { n: N.Pos(2) })]))
    assert !compare(Value.List([Value.Text("a"), Value.Number(Number { n: N.Pos(2) })]), Value.List([Value.Text("a"), Value.Number(Number { n: N.Pos(3) })]))
    assert !compare(Value.List([Value.Text("a")]), Value.List([Value.Text("a"), Value.Text("b")]))
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "direct_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)

            oracle = root / "oracle.rs"
            oracle.write_text(CHAIN + r"""
fn main() {
    let nan = f64::NAN;
    let pos = |n| Value::Number(Number { n: N::Pos(n) });
    let float = |n| Value::Number(Number { n: N::Float(n) });
    println!("{}", compare(&Value::Null, &Value::Null));
    println!("{}", compare(&pos(7), &pos(7)));
    println!("{}", compare(&pos(7), &pos(8)));
    println!("{}", compare(&float(1.5), &float(1.5)));
    println!("{}", compare(&float(0.0), &float(-0.0)));
    println!("{}", compare(&float(nan), &float(nan)));
    println!("{}", compare(&pos(0), &float(0.0)));
    let left = Value::List(vec![Value::Text("a".into()), pos(2)]);
    let same = Value::List(vec![Value::Text("a".into()), pos(2)]);
    let different = Value::List(vec![Value::Text("a".into()), pos(3)]);
    println!("{} {}", compare(&left, &same), compare(&left, &different));
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            self.assertEqual(
                subprocess.check_output([binary], text=True),
                "true\ntrue\nfalse\ntrue\ntrue\nfalse\nfalse\ntrue false\n",
            )

    def test_false_automatically_derived_nested_custom_ne_and_short_circuit_shape(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
#[derive(Clone)]
pub struct Inner { pub value: u64 }
#[automatically_derived]
impl PartialEq for Inner {
    fn eq(&self, other: &Self) -> bool { self.value % 2 == other.value % 2 }
    fn ne(&self, other: &Self) -> bool { self.value / 2 != other.value / 2 }
}
impl Eq for Inner {}
#[derive(Clone, PartialEq, Eq)]
pub struct Outer { pub inner: Inner, pub tail: u64 }
pub fn nested(left: &Outer, right: &Outer) -> bool { left == right }
pub fn inner_eq(left: &Inner, right: &Inner) -> bool { left == right }
pub fn inner_ne(left: &Inner, right: &Inner) -> bool { left != right }
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["nested", "inner_eq", "inner_ne"]:
                self.assertIsNone(items[name]["todo"], name)
            support = {item["name"]: item for item in report["derived"]}
            self.assertIsNone(support["Inner_eq"]["todo"])
            self.assertIsNone(support["Inner_ne"]["todo"])
            generated = (port / "port.blood").read_text()
            self.assertIn("Inner_ne(left, right)", generated)
            self.assertIn("Inner_eq((baEqL6).inner", generated)
            self.assertNotIn("Inner_eq(((baEqL6).inner).clone()", generated)

            (port / "direct_test.blood").write_text(r"""namespace baport

test "fake derived handwritten equality and custom ne" {
    assert nested(Outer { inner: Inner { value: 1u64 }, tail: 4u64 }, Outer { inner: Inner { value: 3u64 }, tail: 4u64 })
    assert !nested(Outer { inner: Inner { value: 1u64 }, tail: 4u64 }, Outer { inner: Inner { value: 2u64 }, tail: 4u64 })
    assert inner_eq(Inner { value: 1u64 }, Inner { value: 3u64 })
    assert inner_ne(Inner { value: 0u64 }, Inner { value: 2u64 })
    assert !inner_ne(Inner { value: 0u64 }, Inner { value: 1u64 })
    assert inner_ne(Inner { value: 1u64 }, Inner { value: 2u64 })
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "direct_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)

            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + r"""
fn main() {
    let one = Inner { value: 1 };
    let two = Inner { value: 2 };
    let three = Inner { value: 3 };
    println!("{} {}", inner_eq(&one, &three), inner_eq(&one, &two));
    println!("{} {} {}", inner_ne(&Inner { value: 0 }, &two), inner_ne(&Inner { value: 0 }, &one), inner_ne(&one, &two));
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            self.assertEqual(subprocess.check_output([binary], text=True), "true false\ntrue false true\n")

    def test_derived_enum_equality_only_calls_reachable_payload_comparisons(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
#[derive(Clone)]
pub struct PanicEq { pub value: u64 }
impl PartialEq for PanicEq {
    fn eq(&self, other: &Self) -> bool {
        assert!(self.value < 10 && other.value < 10);
        self.value == other.value
    }
}
impl Eq for PanicEq {}
#[derive(Clone, PartialEq, Eq)]
pub enum Rec { Item(PanicEq), List(Vec<Rec>) }
pub fn compare(left: &Rec, right: &Rec) -> bool { left == right }
pub fn outer(left: &Rec, right: &Rec) -> bool { compare(left, right) }
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["compare"]["todo"])
            self.assertIsNone(items["outer"]["todo"])
            derived = {item["name"]: item for item in report["derived"]}
            self.assertIsNone(derived["Rec_eq_derived"]["todo"])
            self.assertIn("PanicEq_eq", derived["Rec_eq_derived"]["calls"])

            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + r"""
fn main() {
    let item = |value| Rec::Item(PanicEq { value });
    let list = |first| Rec::List(vec![item(first), item(10)]);
    assert!(outer(&item(2), &item(2)));
    assert!(!outer(&item(10), &list(1)));
    assert!(!outer(&list(1), &list(2)));
    assert!(!outer(&list(1), &Rec::List(vec![item(10)])));
    assert!(std::panic::catch_unwind(|| outer(&list(1), &list(1))).is_err());
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", binary], check=True)
            subprocess.run([binary], check=True, capture_output=True)
            (port / "eq_test.blood").write_text("""namespace baport

priv fn item(value: u64) -> Rec { Rec.Item(PanicEq { value: value }) }
priv fn pair(first: u64) -> Rec { Rec.List([item(first), item(10)]) }

test "skip unreachable payloads" {
    assert outer(item(2), item(2))
    assert !outer(item(10), pair(1))
    assert !outer(pair(1), pair(2))
    assert !outer(pair(1), Rec.List([item(10)]))
}
test "reach panicking payload" {
    let result = outer(pair(1), pair(1))
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(["blood", "check", "--db", root / "check"], cwd=port, env=env, check=True)
            for case, passed in [("skip unreachable", 1), ("reach panicking", 0)]:
                run = subprocess.run(
                    ["blood", "test", "-k", case, "--engine", "native", "--db", root / f"db-{passed}"],
                    cwd=port, env=env, capture_output=True, text=True,
                )
                output = run.stdout + run.stderr
                self.assertEqual(run.returncode == 0, bool(passed), output)
                self.assertIn(
                    f"listed=0 picked=1 executed=1 passed={passed} failed={1 - passed} skipped=0 refused=0",
                    output,
                )
                if not passed:
                    self.assertIn("assertion_failed in baport:baport.PanicEq_eq", output)

    def test_recursive_equality_reads_without_element_copies_and_generic_witness(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(CHAIN + r"""
pub fn vec_eq<T: PartialEq + Copy>(left: &Vec<T>, right: &Vec<T>) -> bool { left == right }
pub fn vec_eq_affine<T: PartialEq>(left: &Vec<T>, right: &Vec<T>) -> bool { left == right }
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["vec_eq"]["todo"])
            self.assertEqual(items["vec_eq_affine"]["todo"], "vector equality element is not clone-inert")
            generated = (port / "port.blood").read_text()
            value_eq = generated[generated.index("pub fn Value_eq_derived"):]
            value_eq = value_eq[:value_eq.index("\n}\n") + 3]
            self.assertIn("Value_eq_derived(baVecEqL", value_eq)
            self.assertNotIn("baVecEqEL", value_eq)
            self.assertNotIn(".clone()", value_eq)
            self.assertIn(
                "BaTrait_std_cmp_PartialEq.ne(baVecEqL",
                generated,
            )
            (port / "generic_test.blood").write_text(r"""namespace baport

test "direct generic vector equality witness" {
    assert vec_eq<u64>([1u64, 2u64], [1u64, 2u64])
    assert !vec_eq<u64>([1u64, 2u64], [1u64, 3u64])
    assert !vec_eq<u64>([1u64], [1u64, 2u64])
    assert compare(Value.List([Value.Number(Number { n: N.Pos(2) })]), Value.List([Value.Number(Number { n: N.Pos(2) })]))
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "generic-db"), "test", "--engine", "native", "generic_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)

            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + r"""
fn main() {
    println!("{} {}", vec_eq(&vec![1u64, 2], &vec![1u64, 2]), vec_eq(&vec![1u64, 2], &vec![1u64, 3]));
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            self.assertEqual(subprocess.check_output([binary], text=True), "true false\n")

    def test_effectful_clone_and_drop_elements_stay_unsupported(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
#[derive(PartialEq)]
pub struct Effect;
impl Clone for Effect {
    fn clone(&self) -> Self {
        std::hint::black_box(());
        Effect
    }
}
#[derive(Clone, PartialEq)]
pub enum RecEffect { Item(Effect), List(Vec<RecEffect>) }
pub fn compare_effect(left: &RecEffect, right: &RecEffect) -> bool { left == right }
#[derive(Clone, PartialEq)]
pub struct Dropper;
impl Drop for Dropper {
    fn drop(&mut self) { std::hint::black_box(()); }
}
#[derive(Clone, PartialEq)]
pub enum RecDrop { Item(Dropper), List(Vec<RecDrop>) }
pub fn compare_dropper(left: &RecDrop, right: &RecDrop) -> bool { left == right }
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["compare_effect"]["todo"], "blocked by RecEffect_eq_derived")
            self.assertEqual(items["compare_dropper"]["todo"], "blocked by RecDrop_eq_derived")
            derived = {item["name"]: item for item in report["derived"]}
            self.assertEqual(derived["RecEffect_eq_derived"]["todo"], "vector equality element is not clone-inert")
            self.assertEqual(derived["RecDrop_eq_derived"]["todo"], "vector equality element is not clone-inert")

    @unittest.skipUnless(SERDE_JSON.exists(), "requires the pinned serde_json clone")
    def test_real_serde_json_map_eq(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", SERDE_JSON, port, "--rustc"],
                check=True,
                stdout=subprocess.DEVNULL,
            )
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["map__Map_alloc__string__String__value__Value__eq"]["todo"])
            derived = {item["name"]: item for item in report["derived"]}
            self.assertIsNone(derived["value__Value_eq_derived"]["todo"])
            self.assertIsNone(derived["number__Number_eq_derived"]["todo"])
            (port / "eq_test.blood").write_text(r"""namespace baport

test "serde map equality nested values" {
    let one: Value = Value.Number { field0: Number { n: N.PosInt { field0: 1u64 } } }
    let truth: Value = Value.Bool { field0: true }
    let left = Map<str, Value> { map: [("a", one), ("b", truth)] }
    let right = Map<str, Value> { map: [("a", Value.Number { field0: Number { n: N.PosInt { field0: 1u64 } } }), ("b", Value.Bool { field0: true })] }
    let different = Map<str, Value> { map: [("a", Value.Number { field0: Number { n: N.PosInt { field0: 1u64 } } }), ("b", Value.Bool { field0: false })] }
    assert map__Map_alloc__string__String__value__Value__eq(left, right)
    assert !map__Map_alloc__string__String__value__Value__eq(Map<str, Value> { map: [("a", Value.Number { field0: Number { n: N.PosInt { field0: 1u64 } } })] }, different)
}

test "serde number equality float semantics" {
    let nan: f64 = 0.0 / 0.0
    assert number__N_eq(N.Float { field0: 1.5 }, N.Float { field0: 1.5 })
    assert !number__N_eq(N.Float { field0: nan }, N.Float { field0: nan })
    assert number__N_eq(N.Float { field0: 0.0 }, N.Float { field0: -0.0 })
    assert !number__N_eq(N.PosInt { field0: 0u64 }, N.Float { field0: 0.0 })
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "eq-db"), "test", "--engine", "native", "eq_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=2", runtime.stdout + runtime.stderr)
            self.assertIn("passed=2", runtime.stdout + runtime.stderr)

            oracle = root / "oracle.rs"
            oracle.write_text(r"""
fn main() {
    let mut left = serde_json::Map::new();
    left.insert("a".to_string(), serde_json::Value::from(1u64));
    left.insert("b".to_string(), serde_json::Value::from(true));
    let mut right = serde_json::Map::new();
    right.insert("a".to_string(), serde_json::Value::from(1u64));
    right.insert("b".to_string(), serde_json::Value::from(true));
    let mut different = right.clone();
    different.insert("b".to_string(), serde_json::Value::from(false));
    println!("{} {}", left == right, left == different);
    println!("{}", serde_json::Number::from_f64(0.0).unwrap() == serde_json::Number::from_f64(-0.0).unwrap());
}
""")
            cargo = root / "oracle-probe"
            subprocess.run(
                ["cargo", "new", "--bin", cargo, "--vcs", "none"],
                check=True,
                stdout=subprocess.DEVNULL,
            )
            manifest = cargo / "Cargo.toml"
            manifest.write_text(
                manifest.read_text()
                + f'\nserde_json = {{ path = "{SERDE_JSON_ROOT.as_posix()}" }}\n'
            )
            (cargo / "src/main.rs").write_text(oracle.read_text())
            output = subprocess.check_output(["cargo", "run", "--quiet"], cwd=cargo, text=True)
            self.assertEqual(output, "true false\ntrue\n")

            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors", "port.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            diagnostics = json.loads(check.stdout)["diagnostics"]
            self.assertEqual(diagnostics, [])


if __name__ == "__main__":
    unittest.main()
