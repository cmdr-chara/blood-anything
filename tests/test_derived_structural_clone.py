import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from test_peekable_clone import CHECKOUT, CLI, REAL_WITNESS, TOOLCHAIN, blood_env

ROOT = Path(__file__).resolve().parents[1]

STANDALONE = r'''
pub struct Inc(pub u64);
impl Clone for Inc {
    fn clone(&self) -> Self { Inc(self.0 + 1) }
}
#[derive(Clone)]
pub struct Bucket {
    pub xs: Vec<Inc>,
    pub marker: u64,
}
pub fn make_bucket() -> Bucket { Bucket { xs: vec![Inc(1)], marker: 2 } }
pub fn clone_bucket(x: &Bucket) -> Bucket { x.clone() }
pub fn clone_vec_direct<T: Clone>(x: &Vec<T>) -> Vec<T> { x.clone() }
pub fn clone_bucket_temp() -> Bucket { make_bucket().clone() }
pub struct Outer { pub inner: Bucket }
pub fn make_outer() -> Outer { println!("make"); Outer { inner: make_bucket() } }
pub fn clone_nested_temp() -> Bucket { make_outer().inner.clone() }
pub fn clone_nested(x: &Outer) -> Bucket { x.inner.clone() }
pub fn via<T: Clone>(x: &Vec<T>) -> Vec<T> { clone_vec_direct(x) }
pub fn via_inc(x: &Vec<Inc>) -> Vec<Inc> { via(x) }
'''

ORACLE_TAIL = r'''
fn main() {
    let b = Bucket { xs: vec![Inc(1), Inc(3)], marker: 7 };
    let c = clone_bucket(&b);
    let v = clone_vec_direct(&b.xs);
    assert_eq!(via(&b.xs)[0].0, 2);
    assert_eq!(via_inc(&b.xs)[1].0, 4);
    assert_eq!(clone_nested(&Outer { inner: make_bucket() }).xs[0].0, 2);
    println!("{}:{}:{}:{}:{}:{}", c.xs[0].0, c.xs[1].0, b.xs[0].0, b.xs[1].0, v[0].0, v[1].0);
}
'''


DISJOINT_CLONE = r'''
pub struct Wrapper<T> { pub value: T }
impl Clone for Wrapper<u8> {
    fn clone(&self) -> Self { Wrapper { value: self.value } }
}
impl Clone for Wrapper<u16> {
    fn clone(&self) -> Self { Wrapper { value: self.value + 1 } }
}
pub fn clone_wrapper<T>(x: &Wrapper<T>) -> Wrapper<T> where Wrapper<T>: Clone { x.clone() }
pub fn use_u16(x: &Wrapper<u16>) -> Wrapper<u16> { clone_wrapper(x) }
'''

DISJOINT_ORACLE_TAIL = r'''
fn main() {
    println!("{}:{}", use_u16(&Wrapper { value: 10 }).value, clone_wrapper(&Wrapper { value: 20u16 }).value);
}
'''

ORDERED_CLONE = r'''
pub struct PrintClone(pub u64);
impl Clone for PrintClone {
    fn clone(&self) -> Self {
        println!("{}", self.0);
        PrintClone(self.0 + 1)
    }
}
pub struct OutOfOrder { pub a: PrintClone, pub b: PrintClone }
impl Clone for OutOfOrder {
    fn clone(&self) -> Self {
        OutOfOrder { b: self.b.clone(), a: self.a.clone() }
    }
}
pub struct WrongField { pub a: PrintClone, pub b: PrintClone }
impl Clone for WrongField {
    fn clone(&self) -> Self {
        WrongField { a: self.b.clone(), b: self.b.clone() }
    }
}
pub struct Spread { pub a: PrintClone, pub b: u64 }
impl Clone for Spread {
    fn clone(&self) -> Self {
        Spread { a: self.a.clone(), ..*self }
    }
}
#[derive(Clone)]
pub struct HoldsOut { pub inner: OutOfOrder }
#[derive(Clone)]
pub struct HoldsWrong { pub inner: WrongField }
#[derive(Clone)]
pub struct HoldsSpread { pub inner: Spread }
pub fn clone_holds(x: &HoldsOut) -> HoldsOut { x.clone() }
pub fn clone_wrong(x: &HoldsWrong) -> HoldsWrong { x.clone() }
pub fn clone_spread(x: &HoldsSpread) -> HoldsSpread { x.clone() }
'''

ORDERED_ORACLE_TAIL = r'''
fn main() {
    let h = HoldsOut { inner: OutOfOrder { a: PrintClone(10), b: PrintClone(20) } };
    let c = clone_holds(&h);
    println!("{}:{}", c.inner.a.0, c.inner.b.0);
    let w = HoldsWrong { inner: WrongField { a: PrintClone(30), b: PrintClone(40) } };
    let wc = clone_wrong(&w);
    println!("{}:{}", wc.inner.a.0, wc.inner.b.0);
    let s = HoldsSpread { inner: Spread { a: PrintClone(50), b: 60 } };
    let sc = clone_spread(&s);
    println!("{}:{}", sc.inner.a.0, sc.inner.b);
}
'''

REAL_ORACLE = r'''
use itertools::Itertools;
fn enc2(x: Option<Vec<u64>>) -> u64 {
    match x {
        Some(v) if v.len() == 2 => 100 + v[0] * 10 + v[1],
        Some(v) => 90 + v.len() as u64,
        None => 0,
    }
}
fn encpow(x: Option<Vec<u64>>) -> u64 {
    match x {
        Some(v) => 100 + v.len() as u64 * 10 + v.iter().sum::<u64>(),
        None => 0,
    }
}
fn main() {
    let mut c = (0..4).combinations(2);
    let first = enc2(c.next());
    let mut cc = c.clone();
    let a = enc2(c.next()); let ca = enc2(cc.next());
    let b = enc2(c.next()); let cb = enc2(cc.next());
    let d = enc2(c.next()); let cd = enc2(cc.next());
    let mut p = (0..3).powerset();
    let pf = encpow(p.next());
    let mut pc = p.clone();
    let x = encpow(p.next()); let xc = encpow(pc.next());
    let y = encpow(p.next()); let yc = encpow(pc.next());
    println!("{first}:{a}:{ca}:{b}:{cb}:{d}:{cd},{pf}:{x}:{xc}:{y}:{yc}");
}
'''


def installed():
    return shutil.which("blood") and shutil.which("rustup")


def run_native_and_check(port, test):
    env = blood_env()
    native = subprocess.run(
        ["blood", "test", "--engine", "native", "--db", port / "native-db", test],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    return native, subprocess.run(
        ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )


@unittest.skipUnless(installed(), "requires Blood and rustup")
class DerivedStructuralClone(unittest.TestCase):
    def test_shared_variant_clones_disjoint_fields_at_the_constructor(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "variant.rs"
            source.write_text("""
pub struct Inc(pub u64);
impl Clone for Inc {
    fn clone(&self) -> Self { Inc(self.0 + 1) }
}
#[derive(Clone)]
pub struct Slot<T> { pub top: Option<T>, pub value: T }
pub enum State<T> { Both(usize, Slot<T>, Slot<T>), Empty }
pub fn duplicate<T: Clone>(s: &State<T>) -> State<T> {
    match s {
        State::Both(n, x, y) => State::Both(*n, x.clone(), y.clone()),
        State::Empty => State::Empty,
    }
}
pub fn direct(s: &State<Inc>) -> State<Inc> { duplicate(s) }
pub fn indirect(s: &State<Inc>) -> State<Inc> { direct(s) }
pub fn scalar(s: &State<u64>) -> State<u64> { duplicate(s) }
pub fn repeated<T: Clone>(s: &State<T>) -> State<T> {
    match s {
        State::Both(n, x, _) => State::Both(*n, x.clone(), x.clone()),
        State::Empty => State::Empty,
    }
}
pub fn repeated_inc(s: &State<Inc>) -> State<Inc> { repeated(s) }
pub struct Counter { count: std::cell::Cell<u64> }
impl Clone for Counter {
    fn clone(&self) -> Self {
        self.count.set(self.count.get() + 1);
        Counter { count: std::cell::Cell::new(self.count.get()) }
    }
}
pub enum Record { Value(Counter), Empty }
pub fn mutating(s: &Record) -> Record {
    match s {
        Record::Value(c) => Record::Value(c.clone()),
        Record::Empty => Record::Empty,
    }
}
""")
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            blocked = {item["rust"] for item in report["functions"] if item["todo"]}
            self.assertEqual(blocked, {"repeated_inc", "mutating"})
            test = port / "variant_test.blood"
            test.write_text("""namespace baport
priv fn verifyClone(s: State<Inc>, delta: u64) {
    match s {
        .Both { field0: n, field1: x, field2: y } => {
            assert n == 7
            assert x.value.field0 == 11 + delta
            assert y.value.field0 == 12 + delta
            assert y.top is .None
            match x.top { .Some(t) => { assert t.field0 == 3 + delta }, .None => { assert false } }
        },
        .Empty => { assert false }
    }
}
test "structural clone preserves both field witnesses" {
    let s = State<Inc>.Both {
        field0: 7,
        field1: Slot<Inc> { top: .Some(Inc { field0: 3 }), value: Inc { field0: 11 } },
        field2: Slot<Inc> { top: .None, value: Inc { field0: 12 } }
    }
    verifyClone(duplicate<Inc>(s), 1)
    verifyClone(direct(s), 1)
    verifyClone(indirect(s), 1)
    verifyClone(s, 0)
    let empty = State<u64>.Empty
    assert duplicate<u64>(empty) is .Empty
    assert duplicate__u64(empty) is .Empty
    assert scalar(empty) is .Empty
}
""")
            native, check = run_native_and_check(port, test)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)

    def test_projected_clones_dispatch_each_element_after_one_receiver_read(self):
        source_text = r"""
use std::marker::PhantomData;
pub struct Key<T> { value: u32, tag: PhantomData<fn() -> T> }
impl<T> Copy for Key<T> {}
impl<T> Clone for Key<T> {
    fn clone(&self) -> Self {
        assert!(self.value != 77);
        Self { value: self.value * 2 + 3, tag: PhantomData }
    }
}
#[derive(Clone)]
pub struct Group {
    entries: Vec<Key<u8>>,
    last: Option<Key<u32>>,
}
pub struct Storage { data: Vec<Group> }
impl Storage {
    fn get(&self, pos: usize) -> &Group { &self.data[pos] }
}
fn decode(values: &[Key<u8>]) -> u32 {
    let mut out = 0;
    for x in values { out = out * 64 + x.value; }
    out
}
pub fn inspect(i: u8) -> u32 {
    let k = Key::<u8> { value: (i % 9) as u32, tag: PhantomData };
    let a = Group {
        entries: vec![k, Key { value: 11, tag: PhantomData }],
        last: Some(Key { value: 1, tag: PhantomData }),
    };
    let b = Group { entries: Vec::new(), last: None };
    let mut store = Storage { data: vec![a,b] };
    let pos = (i % 2) as usize;
    let mut seen = 1u32;
    let direct = store.data[{ seen += 3; pos }].entries.clone();
    let via_get = store.get({ seen *= 5; pos }).clone();
    let full = store.data[{ seen += 1; pos }].clone();
    store.data[pos].entries.push(k);
    decode(&direct) + decode(&via_get.entries) * 100 + decode(&full.entries) * 10000
        + decode(&store.data[pos].entries) + (match via_get.last { Some(v) => v.value, None => 9 }) * 100000000
        + seen
}
pub struct Indirect { inner: Group }
impl std::ops::Deref for Indirect {
    type Target = Group;
    fn deref(&self) -> &Group { panic!("must call") }
}
pub fn overloaded(data: &[Indirect]) -> Vec<Key<u8>> {
    data[0].entries.clone()
}
#[derive(Clone)]
pub struct Borrowed<'a> { entries: Vec<Key<u8>>, active: &'a u32 }
pub fn borrowed<'a>(data: &[Borrowed<'a>]) -> Borrowed<'a> {
    data[0].clone()
}
"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "projected.rs"
            source.write_text(source_text)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, source, port, "--verify", "--count", "256", "--edges"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_symbols"], ["inspect"])
            self.assertEqual(report["verified_samples"], 256)
            self.assertEqual(
                {f["name"] for f in report["functions"] if f["todo"]},
                {"overloaded", "borrowed"},
            )
            test = port / "projected_test.blood"
            test.write_text(r"""
namespace baport
test "element clone direct and specialized" {
    let x = Key<u8> { value: 7, tag: () }
    assert Key_T__clone<u8>(x).value == 17
    assert Key_T__clone__u8(x).value == 17
    assert Key_T__clone__u32(Key<u32> { value: 11, tag: () }).value == 25
    assert x.value == 7
}
""")
            native, check = run_native_and_check(port, test)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)

    def test_derived_vec_clone_deep_effects_direct_generic_and_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "derived_clone.rs"
            source.write_text(STANDALONE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(STANDALONE + ORACLE_TAIL)
            oracle_bin = root / "oracle-bin"
            compiled = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle_source, "-o", oracle_bin],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            oracle = subprocess.run([oracle_bin], capture_output=True, text=True)
            self.assertEqual(oracle.stdout.strip(), "2:4:1:3:2:4")

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["clone_bucket"]["todo"])
            self.assertIsNone(items["clone_vec_direct"]["todo"])
            self.assertIsNotNone(items["clone_bucket_temp"]["todo"])
            self.assertEqual(items["clone_nested_temp"]["todo"], "structural Clone requires a stable receiver")
            self.assertIsNone(items["clone_nested"]["todo"])

            test = port / "derived_clone_test.blood"
            test.write_text(
                "namespace baport\n"
                + r'''
test "derived vec clone deep effects" {
    let b = Bucket { xs: [Inc { field0: 1 }, Inc { field0: 3 }], marker: 7 }
    let c = clone_bucket(b)
    assert b.xs[0].field0 == 1
    assert b.xs[1].field0 == 3
    assert c.xs[0].field0 == 2
    assert c.xs[1].field0 == 4
    assert c.marker == 7
    let v = clone_vec_direct<Inc>(b.xs)
    assert v[0].field0 == 2
    assert v[1].field0 == 4
    assert via<Inc>(b.xs)[0].field0 == 2
    assert via_inc(b.xs)[1].field0 == 4
    let outer = Outer { inner: Bucket { xs: [Inc { field0: 1 }], marker: 2 } }
    assert clone_nested(outer).xs[0].field0 == 2
}
'''
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    def test_disjoint_impls_exact_dispatch_and_generic_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "disjoint_clone.rs"
            source.write_text(DISJOINT_CLONE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(DISJOINT_CLONE + DISJOINT_ORACLE_TAIL)
            oracle_bin = root / "oracle-bin"
            compiled = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle_source, "-o", oracle_bin],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            oracle = subprocess.run([oracle_bin], capture_output=True, text=True)
            self.assertEqual(oracle.stdout.strip(), "11:21")

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(items["clone_wrapper"]["todo"], "clone of a type with a handwritten Clone impl")
            self.assertIsNone(items["use_u16"]["todo"])
            blood = (port / "port.blood").read_text()
            self.assertIn("pub fn clone_wrapper__u16(x: Wrapper<u16>) -> Wrapper<u16> {\n    Wrapper_u16__clone(x)\n}", blood)
            self.assertNotIn("pub fn clone_wrapper<T", blood)

            test = port / "disjoint_clone_test.blood"
            test.write_text(
                "namespace baport\n"
                + r'''
test "disjoint clone exact dispatch" {
    let direct = clone_wrapper__u16(Wrapper<u16> { value: 20 })
    assert direct.value == 21
    let indirect = use_u16(Wrapper<u16> { value: 10 })
    assert indirect.value == 11
}
'''
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    def test_handwritten_field_order_wrong_field_and_spread_are_not_structural(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "ordered_clone.rs"
            source.write_text(ORDERED_CLONE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(ORDERED_CLONE + ORDERED_ORACLE_TAIL)
            oracle_bin = root / "oracle-bin"
            compiled = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle_source, "-o", oracle_bin],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            oracle = subprocess.run([oracle_bin], capture_output=True, text=True)
            self.assertEqual(oracle.stdout, "20\n10\n11:21\n40\n40\n41:41\n50\n51:60\n")

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in ["clone_holds", "clone_wrong", "clone_spread"]:
                self.assertIsNone(items[name]["todo"], name)
            blood = (port / "port.blood").read_text()
            self.assertIn("let baCloneField0_inner = OutOfOrder_clone(x.inner)", blood)
            self.assertIn("let baCloneField0_inner = WrongField_clone(x.inner)", blood)
            self.assertIn("let baCloneField0_inner = Spread_clone(x.inner)", blood)

            test = port / "ordered_clone_test.blood"
            test.write_text(
                "namespace baport\n"
                + r'''
service InspectStdout { fn verify(); }
layer RecordStdout: BaStdout, InspectStdout {
    let count: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn write(text: str) {
        let at = count.fetch_add(1u64, std.sync.Ordering.AcqRel)
        if at == 0u64 { assert text == "20\n" } else if at == 1u64 { assert text == "10\n" } else if at == 2u64 { assert text == "40\n" } else if at == 3u64 { assert text == "40\n" } else if at == 4u64 { assert text == "50\n" } else { assert false }
    }
    fn verify() { assert count.load(std.sync.Ordering.Acquire) == 5u64 }
}

test "handwritten clone field control order and spread" {
    provide { RecordStdout } {
        let h = HoldsOut { inner: OutOfOrder { a: PrintClone { field0: 10 }, b: PrintClone { field0: 20 } } }
        let c = clone_holds(h)
        assert c.inner.a.field0 == 11
        assert c.inner.b.field0 == 21
        let w = HoldsWrong { inner: WrongField { a: PrintClone { field0: 30 }, b: PrintClone { field0: 40 } } }
        let wc = clone_wrong(w)
        assert wc.inner.a.field0 == 41
        assert wc.inner.b.field0 == 41
        let s = HoldsSpread { inner: Spread { a: PrintClone { field0: 50 }, b: 60 } }
        let sc = clone_spread(s)
        assert sc.inner.a.field0 == 51
        assert sc.inner.b == 60
        InspectStdout.verify()
    }
}
'''
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_clone_states_and_remaining_sequences(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="derived-clone-oracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            (root / "oracle/src/main.rs").write_text(REAL_ORACLE)
            oracle_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root / "oracle",
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            self.assertEqual(oracle_run.stdout.strip(), "101:102:102:103:103:112:112,100:110:110:111:111")

            port = root / "port"
            translated = subprocess.run(
                [*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in [
                "<combinations::CombinationsGeneric<I, Idx> as std::clone::Clone>::clone",
                "<kmerge_impl::KMergeBy<I, F> as std::clone::Clone>::clone",
                "<merge_join::MergeBy<I, J, F> as std::clone::Clone>::clone",
                "<permutations::Permutations<I> as std::clone::Clone>::clone",
                "<powerset::Powerset<I> as std::clone::Clone>::clone",
            ]:
                self.assertIsNone(items[name]["todo"], name)

            test = port / "derived_structural_clone_test.blood"
            test.write_text(
                "namespace baport\n"
                + REAL_WITNESS
                + r'''
fn encvec2(x: Option<Vec<u64>>) -> u64 {
    match x {
        .Some(v) => if v.len() == 2 { 100u64 + v[0] * 10u64 + v[1] } else { 90u64 + v.len() },
        .None => 0u64,
    }
}

fn encpow(x: Option<Vec<u64>>) -> u64 {
    match x {
        .Some(v) => {
            let sum: u64 = 0
            for item in v { sum += item }
            100u64 + v.len() * 10u64 + sum
        },
        .None => 0u64,
    }
}

fn lazy_two() -> LazyBuffer<Wheel, u64> {
    LazyBuffer<Wheel, u64> {
        it: Ext_std__iter__Fuse<Wheel> { iter: Option<Wheel>.Some(Wheel { next: 2, end: 5 }) },
        buffer: [10u64, 20u64],
    }
}

fn merge_left() -> PutBack<Ext_std__iter__Fuse<Wheel>, u64> {
    PutBack<Ext_std__iter__Fuse<Wheel>, u64> {
        top: Option<u64>.Some(5u64),
        iter: Ext_std__iter__Fuse<Wheel> { iter: Option<Wheel>.Some(Wheel { next: 6, end: 8 }) },
    }
}

fn merge_right() -> PutBack<Ext_std__iter__Fuse<Wheel>, u64> {
    PutBack<Ext_std__iter__Fuse<Wheel>, u64> {
        top: Option<u64>.None,
        iter: Ext_std__iter__Fuse<Wheel> { iter: Option<Wheel>.Some(Wheel { next: 1, end: 3 }) },
    }
}

test "combinations clone remaining sequence" {
    let c = combinations<u64, Wheel>(move Wheel { next: 0, end: 4 }, 2)
    assert encvec2(combinations__CombinationsGeneric_I__Idx__next__I_std__vec__Vec_usize_<u64, Wheel>(mut c)) == 101
    let cc = combinations__CombinationsGeneric_I__Idx__clone<u64, Wheel, Vec<u64>>(c)
    assert encvec2(combinations__CombinationsGeneric_I__Idx__next__I_std__vec__Vec_usize_<u64, Wheel>(mut c)) == 102
    assert encvec2(combinations__CombinationsGeneric_I__Idx__next__I_std__vec__Vec_usize_<u64, Wheel>(mut cc)) == 102
    assert encvec2(combinations__CombinationsGeneric_I__Idx__next__I_std__vec__Vec_usize_<u64, Wheel>(mut c)) == 103
    assert encvec2(combinations__CombinationsGeneric_I__Idx__next__I_std__vec__Vec_usize_<u64, Wheel>(mut cc)) == 103
    assert encvec2(combinations__CombinationsGeneric_I__Idx__next__I_std__vec__Vec_usize_<u64, Wheel>(mut c)) == 112
    assert encvec2(combinations__CombinationsGeneric_I__Idx__next__I_std__vec__Vec_usize_<u64, Wheel>(mut cc)) == 112
}

test "powerset clone remaining sequence" {
    let p = powerset<u64, Wheel>(move Wheel { next: 0, end: 3 })
    assert encpow(powerset__Powerset_I__next<u64, Wheel>(mut p)) == 100
    let pc = powerset__Powerset_I__clone<u64, Wheel>(p)
    assert encpow(powerset__Powerset_I__next<u64, Wheel>(mut p)) == 110
    assert encpow(powerset__Powerset_I__next<u64, Wheel>(mut pc)) == 110
    assert encpow(powerset__Powerset_I__next<u64, Wheel>(mut p)) == 111
    assert encpow(powerset__Powerset_I__next<u64, Wheel>(mut pc)) == 111
}

test "structural clone real adapter states" {
    let comb = CombinationsGeneric<Wheel, u64, u64> { indices: 7u64, pool: lazy_two(), first: true }
    let combc = combinations__CombinationsGeneric_I__Idx__clone<u64, Wheel, u64>(comb)
    assert combc.indices == 7
    assert combc.pool.buffer.len() == 2
    assert combc.pool.buffer[1] == 20
    assert combc.pool.it.iter.is_some() == true

    let perm = Permutations<Wheel, u64> { vals: lazy_two(), state: PermutationState.Start { k: 2u64 } }
    let permc = permutations__Permutations_I__clone<u64, Wheel>(perm)
    assert permc.vals.buffer.len() == 2
    assert permc.vals.buffer[0] == 10

    let ht = HeadTail<Wheel, u64> { head: 30u64, tail: Wheel { next: 3, end: 4 } }
    let km = KMergeBy<Wheel, u64, u64> { heap: [ht], less_than: 0u64 }
    let kmc = kmerge_impl__KMergeBy_I__F__clone<u64, Wheel, u64>(km)
    assert kmc.heap.len() == 1
    assert kmc.heap[0].head == 30
    assert kmc.heap[0].tail.next == 3
    assert kmc.less_than == 0

    let mg = MergeBy<Wheel, Wheel, u64, u64, u64> { left: merge_left(), right: merge_right(), cmp_fn: 9u64 }
    let mgc = merge_join__MergeBy_I__J__F__clone<u64, Wheel, u64, Wheel, u64>(mg)
    assert mgc.left.top == Option<u64>.Some(5u64)
    assert mgc.right.top == Option<u64>.None
    assert mgc.cmp_fn == 9

    let powcmb = CombinationsGeneric<Wheel, Vec<u64>, u64> { indices: [0u64, 1u64], pool: lazy_two(), first: false }
    let pow = Powerset<Wheel, u64> { combs: powcmb }
    let powc = powerset__Powerset_I__clone<u64, Wheel>(pow)
    assert powc.combs.indices.len() == 2
    assert powc.combs.indices[1] == 1
    assert powc.combs.pool.buffer[0] == 10
}
'''
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=3 executed=3 passed=3 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
