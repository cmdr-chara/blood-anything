import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

BUILTINS = """
pub fn bytes(i: u32) -> u32 {
    let b = b":?";
    (b.get(i as usize) == Some(&b':')) as u32 + 2 * (b.get(i as usize) != Some(&b'?')) as u32
}
pub fn chars(i: u32) -> u32 {
    let cs = vec!['a', '*'];
    (cs.get(i as usize) == Some(&'*')) as u32
}
pub fn opt(x: i32) -> u32 {
    let a = if x > 0 { Some(String::from("ab")) } else { None };
    let b = Some(String::from("ab"));
    (a == b) as u32 + 2 * (a != None) as u32 + 4 * b.is_some() as u32
}
pub fn refs(a: &Option<String>, b: &Option<String>) -> bool { a == b }
pub fn strings(a: &[&str]) -> bool { a.last() == Some(&"") }
pub fn lists(a: &Vec<String>, b: &Vec<String>) -> bool { a != b }
pub fn multi(x: i32) -> u32 {
    let a = (vec![x, 2], String::from("A"));
    let b = (vec![0, 2], String::from("A"));
    (a == b) as u32 + a.0.len() as u32
}
pub fn opt_tuple(x: f64) -> u32 {
    (Some((x, 0.0)) == Some((x, -0.0))) as u32
}
pub fn header(a: Option<&[u8; 4]>) -> bool { a == Some(b"WAVE") }
pub fn slice(a: Option<&[u8]>, b: Option<&[u8]>) -> bool { a == b }
"""

MATRIX = """
#[derive(Clone, Copy, PartialEq)]
pub struct Matrix { pub m: [[f32; 2]; 2] }
pub fn compare(x: f32) -> u32 {
    let a = Matrix { m: [[1.0, 0.0], [x, 1.0]] };
    let b = Matrix { m: [[1.0, -0.0], [0.0, 1.0]] };
    (a == b) as u32 + 2 * (a != b) as u32 + 4 * (a == a) as u32
}
"""

DERIVED = """
#[derive(Copy, Clone, PartialEq)]
pub enum Target {
    Main,
    Chunk(u64),
    Sky(u32, f32),
    Window { north: bool, k: u32 },
}
#[derive(Copy, Clone, PartialEq)]
pub struct Zone(pub i32);
#[derive(PartialEq)]
pub struct Key { pub name: String, pub value: i32 }
pub fn keys(x: &Key, y: &Key) -> bool { x == y }
#[derive(PartialEq)]
pub struct Record { name: String, value: f32 }
pub fn repeated(x: f32) -> u32 {
    let label = Some(String::from("abc"));
    let record = Some(Record { name: String::from("abc"), value: x });
    (label == label) as u32 + 2 * (record != record) as u32
}
pub fn zones(x: i32) -> u32 {
    let a = if x < 0 { None } else { Some(Zone(x)) };
    (a == Some(Zone(0))) as u32 + 2 * (a != None) as u32 + 4 * (a == a) as u32
}
pub fn cmp(x: f32) -> u32 {
    let a = Target::Sky(3, x);
    let b = Target::Sky(3, -0.0);
    (a == b) as u32 + 2 * (a != Target::Main) as u32 + 4 * (a == a) as u32
}
pub fn nested(x: f32) -> u32 {
    let a = Some(Some(Target::Sky(1, x)));
    let b = Some(Some(Target::Sky(1, 0.0)));
    (a == b) as u32 + 2 * (a != None) as u32 + 4 * (a == a) as u32
}
pub fn ord(a: Option<std::cmp::Ordering>, b: Option<std::cmp::Ordering>) -> bool { a == b }
pub fn effects(x: i32) -> u32 {
    let mut count = 1;
    let same = { count += 1; Target::Chunk(x as u64) }
        == { count *= 3; Target::Chunk(0) };
    count + same as u32
}
pub fn windows(a: &Target, b: &Target) -> bool { a != b }
"""

CUSTOM = """
#[derive(Clone, Copy)]
pub struct Key(pub i32);
impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool { self.0 % 10 == other.0 % 10 }
}
#[derive(Clone, Copy)]
pub struct Odd(pub i32);
// Deliberately distinguish an override from negating eq.
impl PartialEq for Odd {
    fn eq(&self, other: &Self) -> bool { self.0 == other.0 }
    fn ne(&self, other: &Self) -> bool { self.0 == other.0 }
}
pub fn probe(x: i32) -> u32 {
    let a = Key(x);
    let b = Key(2);
    (a == b) as u32 + 2 * (a != b) as u32 + 4 * (&a == &b) as u32 + 8 * (&a != &b) as u32
}
pub fn odd(x: i32) -> u32 {
    let a = Odd(x);
    let b = Odd(2);
    (a == b) as u32 + 2 * (a != b) as u32 + 4 * (&a == &b) as u32 + 8 * (&a != &b) as u32
}
pub fn refs(a:&Key, b:&Key) -> bool { a == b }
"""

SCALAR_LEFT = """
#[derive(Clone, Copy)]
pub struct Vec3(pub f64, pub f64, pub f64);
impl std::ops::Mul<f64> for Vec3 {
    type Output = Self;
    fn mul(self, s: f64) -> Self { Vec3(self.0 * s, self.1 * s, self.2 * s) }
}
impl std::ops::Mul<Vec3> for f64 {
    type Output = Vec3;
    fn mul(self, v: Vec3) -> Vec3 { v * self }
}
pub fn scale(x: f64) -> f64 { (x * Vec3(1.0, 2.0, -3.0)).2 }

#[derive(Clone, Copy)]
pub struct Digit(pub i32);
impl PartialEq<Digit> for i32 {
    fn eq(&self, b: &Digit) -> bool { *self % 10 == b.0 }
}
pub fn digit(x: i32) -> u32 {
    (x == Digit(2)) as u32 + 2 * (x != Digit(2)) as u32
        + 4 * (&x == &Digit(2)) as u32 + 8 * (&x != &Digit(2)) as u32
}
"""

SEQUENCES = """
#[derive(Clone, PartialEq)]
pub enum FluidRef { Type(i8), Modded(String) }
#[derive(Clone, PartialEq)]
pub struct Fluid {
    pub fluid: Option<FluidRef>,
    pub color: Option<[f32; 3]>,
    pub amount: f32,
}
pub fn fluids(a: &Vec<Fluid>, b: &Vec<Fluid>) -> bool { a == b }
pub fn values(x: f32) -> u32 {
    let a = vec![Fluid { fluid: Some(FluidRef::Modded(String::from("a"))), color: None, amount: x }];
    let b = vec![Fluid { fluid: Some(FluidRef::Modded(String::from("a"))), color: None, amount: 0.0 }];
    (a == b) as u32 + 2 * (a != Vec::new()) as u32 + 4 * (a == a) as u32
}
#[derive(PartialEq)]
pub struct Handle { name: std::sync::Arc<str>, index: i32 }
pub fn handle(a: Option<Handle>, b: Option<Handle>) -> bool { a == b }
#[derive(Clone, Copy, PartialEq)]
pub struct Zone(pub i32);
pub fn zones(a: &[Zone], b: &[Zone]) -> bool { a != b }
pub fn arrays(x: i32) -> u32 { ([Zone(0),Zone(x)] == [Zone(0),Zone(1)]) as u32 }
#[derive(Clone, Copy, PartialEq)]
pub enum Kind { Water, Milk }
#[derive(PartialEq)]
pub struct Filter { pub values: Vec<Kind>, pub enabled: bool }
pub fn filters(x: i32) -> u32 {
    let k = if x < 0 { Kind::Milk } else { Kind::Water };
    let a = Some(Filter { values: vec![Kind::Water, k], enabled: true });
    let b = Some(Filter { values: vec![Kind::Water, Kind::Milk], enabled: x != -1 });
    (a == b) as u32 + 2 * (a != b) as u32
}
"""

OPTION_IDS = """
use std::marker::PhantomData;
pub struct Id<T> { raw: u32, marker: PhantomData<fn() -> T> }
impl<T> Clone for Id<T> { fn clone(&self) -> Self { *self } }
impl<T> Copy for Id<T> {}
impl<T> PartialEq for Id<T> {
    fn eq(&self, b: &Self) -> bool { self.raw % 10 == b.raw % 10 }
    fn ne(&self, b: &Self) -> bool { self.raw == b.raw }
}
pub fn same<T>(a: Option<Id<T>>, b: Option<Id<T>>) -> bool { a == b }
pub fn probe(x: u32) -> u32 {
    let a: Option<Id<u32>> = if x == 0 { None } else { Some(Id { raw: x, marker: PhantomData }) };
    let b = Some(Id { raw: 2, marker: PhantomData });
    (a == b) as u32 + 2 * (a != b) as u32 + 4 * (a != None) as u32
}
"""

OPTION_REF_MAP = """
use std::collections::HashMap;

#[derive(Clone, Copy, Eq)]
pub struct Handle(pub u32);
impl PartialEq for Handle {
    fn eq(&self, other: &Self) -> bool { self.0 % 10 == other.0 % 10 }
    // Option::ne must use the payload's eq even when ne is overridden.
    fn ne(&self, other: &Self) -> bool { self.0 != other.0 }
}
impl PartialEq<u32> for Handle {
    fn eq(&self, other: &u32) -> bool { self.0 == *other }
}

pub struct Registry<H> { by_id: HashMap<i32, H> }
impl<H: Copy + Eq> Registry<H> {
    pub fn new() -> Self { Registry { by_id: HashMap::new() } }
    pub fn register(&mut self, value: H, id: i32) { self.by_id.insert(id, value); }
    pub fn unregister(&mut self, value: H, id: i32) -> bool {
        if self.by_id.get(&id) != Some(&value) { return false; }
        self.by_id.remove(&id);
        true
    }
    pub fn live(&self, id: i32) -> bool { self.by_id.contains_key(&id) }
}
pub fn release<H: Copy + Eq>(registry: &mut Registry<H>, value: H) -> bool {
    registry.unregister(value, 4)
}
pub fn probe(x: u32) -> u32 {
    let mut registry = Registry::new();
    registry.register(Handle(12), 4);
    release(&mut registry, Handle(x)) as u32 + 2 * registry.live(4) as u32
}
"""

NEGATIVE = """
#[derive(Clone, Copy)]
pub struct Key(pub i32);
impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool { self.0 % 10 == other.0 % 10 }
}
pub fn nested(a: Vec<(i32, Key)>, b: Vec<(i32, Key)>) -> bool { a == b }
pub fn unknown<T: PartialEq>(a: Option<T>, b: Option<T>) -> bool { a == b }
pub fn borrowed<T: Eq>(a: Option<&T>, b: Option<&T>) -> bool { a == b }
#[derive(Clone, Copy, Eq)]
pub struct Host(pub u32);
impl PartialEq for Host {
    fn eq(&self, b: &Self) -> bool { self.0 ^ std::process::id() == b.0 }
}
pub fn unavailable(a: Option<&Host>, b: Option<&Host>) -> bool { a != b }
#[derive(Clone, Copy, PartialEq)]
pub struct Keys { pub data: [[Key; 2]; 2] }
pub fn custom_array(a: Keys, b: Keys) -> bool { a == b }
#[derive(Clone, Copy, PartialEq)]
pub enum Wrapper { Value(Key), Blank }
pub fn custom_option(a: Option<Wrapper>, b: Option<Wrapper>) -> bool { a == b }
#[derive(Clone, Copy)]
pub enum CustomKind { Water, Milk }
impl PartialEq for CustomKind {
    fn eq(&self, _other: &Self) -> bool { true }
}
#[derive(PartialEq)]
pub struct Filter { values: Vec<CustomKind> }
pub fn custom_filter(a: Option<Filter>, b: Option<Filter>) -> bool { a == b }
pub fn nested_probe(n: i32) -> i32 {
    let pair = nested(vec![(1, Key(n))], vec![(1, Key(11))]);
    let option = custom_option(Some(Wrapper::Value(Key(n))), Some(Wrapper::Value(Key(-9))));
    let a = Filter { values: vec![CustomKind::Water] };
    let b = Filter { values: vec![CustomKind::Milk] };
    pair as i32 + 2 * option as i32 + 4 * custom_filter(Some(a), Some(b)) as i32
}
impl std::ops::Add<Key> for u32 {
    type Output = u32;
    fn add(self, _key: Key) -> u32 { self ^ std::process::id() }
}
pub fn unsupported(x: u32) -> u32 { x + Key(1) }
"""

BLOOD = """
test "borrowed and owned equality" {
    assert bytes(0) == 3
    assert bytes(1) == 0
    assert bytes(2) == 2
    assert chars(1) == 1
    assert strings(["a", ""])
    assert !strings([])
    assert lists(["a"], ["b"])
    assert refs(Option<str>.Some("a"), Option<str>.Some("a"))
    assert header(Option<[u8; 4]>.Some([87, 65, 86, 69]))
    let a: [u8] = [1u8, 2u8]
    let b: [u8] = [1u8]
    assert slice(Option<[u8]>.Some(a), Option<[u8]>.Some(a))
    assert !slice(Option<[u8]>.Some(a), Option<[u8]>.Some(b))
    assert opt_tuple(f64.from_bits(9221120237041090561)) == 0
}
"""


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup"), "requires Blood and rustup")
class CompositeOps(unittest.TestCase):
    def setUp(self):
        if TOOLCHAIN not in subprocess.check_output(["rustup", "toolchain", "list"], text=True):
            self.skipTest("requires the pinned rustc-dev nightly")
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.source = Path(tmp.name) / "ops.rs"
        self.port = Path(tmp.name) / "port"

    def translate(self, source, *options):
        self.source.write_text(source)
        result = subprocess.run(
            [*CLI, self.source, self.port, *options], capture_output=True, text=True
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return json.loads((self.port / "translation.json").read_text())

    def verify(self, source, symbols, blood):
        report = self.translate(source, "--verify", "--edges", "--count", "256")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertCountEqual(report["verified_symbols"], symbols)
        self.assertEqual(report["verified_samples"], len(symbols) * 256)
        (self.port / "ops_test.blood").write_text("namespace baport\n" + blood)
        subprocess.run(["blood", "test", "--engine", "native"], cwd=self.port, check=True)

    def test_builtin_equality(self):
        self.verify(BUILTINS, ["bytes", "chars", "opt", "multi", "opt_tuple"], BLOOD)

    def test_matrix_equality(self):
        self.verify(MATRIX, ["compare"], """
test "derived matrix equality" {
    assert compare(-0.0) == 5
    assert compare(0.5) == 6
    assert compare(f32.from_bits(2143289345)) == 2
}
""")

    def test_derived_equality(self):
        self.verify(DERIVED, ["zones", "cmp", "nested", "effects", "repeated"], """
test "variant payloads and derived fields" {
    assert keys(Key { name: "abc", value: 1 }, Key { name: "abc", value: 1 })
    assert !keys(Key { name: "abc", value: 1 }, Key { name: "", value: 1 })
    assert zones(-1) == 4
    assert zones(0) == 7
    assert zones(3) == 6
    assert cmp(-0.0) == 7
    assert nested(f32.from_bits(2143289345)) == 2
    assert effects(0) == 7
    assert effects(2) == 6
    assert repeated(0.0) == 1
    assert repeated(f32.from_bits(2143289345)) == 3
    let a = Target.Window { north: true, k: 3 }
    assert windows(a, Target.Window { north: true, k: 4 })
    assert !windows(a, a)
    assert windows(a, Target.Main)
}
""")

    def test_custom_equality(self):
        self.verify(CUSTOM, ["probe", "odd"], """
test "dispatch eq and ne through shared references" {
    assert probe(12) == 5
    assert probe(11) == 10
    assert odd(2) == 15
    assert odd(3) == 0
    assert refs(Key { field0: 12 }, Key { field0: 2 })
}
""")

    def test_scalar_left_operand(self):
        self.verify(SCALAR_LEFT, ["scale", "digit"], """
test "primitive receiver with a local RHS" {
    assert scale(0.5) == -1.5
    assert scale(0.0).to_bits() == 9223372036854775808
    assert digit(12) == 5
    assert digit(11) == 10
}
""")

    def test_sequences(self):
        self.verify(SEQUENCES, ["values", "arrays", "filters"], """
test "compare structural elements without moving either sequence" {
    assert fluids([], [])
    assert values(-0.0) == 7
    assert values(1.0) == 6
    assert values(f32.from_bits(2143289345)) == 2
    let one = Zone { field0: 1 }
    let two = Zone { field0: 2 }
    assert !zones([one, two], [one, two])
    assert zones([one, two], [one])
    assert zones([one, two], [two, one])
    assert arrays(1) == 1
    assert arrays(-1) == 0
    assert filters(-2) == 1
    assert filters(-1) == 2
    assert filters(0) == 2
    assert handle(Option<Handle>.Some(Handle { name: "a", index: 1 }),
                  Option<Handle>.Some(Handle { name: "a", index: 1 }))
    assert !handle(Option<Handle>.Some(Handle { name: "a", index: 1 }),
                   Option<Handle>.Some(Handle { name: "b", index: 1 }))
}
""")

    def test_optional_custom_payload(self):
        self.verify(OPTION_IDS, ["probe"], """
test "Option dispatches eq in the Some arm" {
    let a = Id<u32> { raw: 2, marker: () }
    let b = Id<u32> { raw: 12, marker: () }
    assert Id_T__eq<u32>(a, b)
    assert same<u32>(Option<Id<u32>>.Some(a), Option<Id<u32>>.Some(b))
    assert same<u32>(Option<Id<u32>>.None, Option<Id<u32>>.None)
    assert !same<u32>(Option<Id<u32>>.None, Option<Id<u32>>.Some(a))
    assert probe(0) == 2
    assert probe(12) == 5
    assert probe(3) == 6
}
""")

    def test_optional_reference_witness(self):
        self.verify(OPTION_REF_MAP, ["probe"], """
test "direct generic map dispatches payload equality" {
    let m = Registry_H__new<Handle>()
    let a = Handle { field0: 12u32 }
    let b = Handle { field0: 2u32 }
    let c = Handle { field0: 1u32 }
    assert !Registry_H__unregister<Handle>(mut m, b, 4)
    Registry_H__register<Handle>(mut m, a, 4)
    assert !Registry_H__unregister<Handle>(mut m, c, 4)
    assert Registry_H__live<Handle>(m, 4)
    assert Registry_H__unregister<Handle>(mut m, b, 4)
    assert !Registry_H__live<Handle>(m, 4)
    assert !release<Handle>(mut m, a)
    Registry_H__register<Handle>(mut m, a, 4)
    assert release<Handle>(mut m, b)
    let p = Registry_H__new<u32>()
    Registry_H__register<u32>(mut p, 12u32, 4)
    assert !release<u32>(mut p, 2u32)
    assert release<u32>(mut p, 12u32)
    assert probe(2) == 1
    assert probe(3) == 2
}
""")

    def test_unsupported_operators(self):
        report = self.translate(NEGATIVE, "--verify", "--edges", "--count", "128")
        self.assertEqual(report["verified_symbols"], ["nested_probe"])
        self.assertEqual(report["verified_samples"], 128)
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        self.assertEqual(todos["custom_array"], "blocked by Keys_eq_derived")
        derived = {item["name"]: item["todo"] for item in report["derived"]}
        self.assertEqual(derived["Keys_eq_derived"], "overloaded binary operation")
        self.assertTrue(todos["unsupported"])
        self.assertIn("blocked by Host_eq", todos["unavailable"])
        for name in ("nested", "custom_option", "custom_filter"):
            self.assertIsNone(todos[name], name)
        for name in ("unknown", "borrowed"):
            with self.subTest(name=name):
                self.assertIn("overloaded binary operation", todos[name])
