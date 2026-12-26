import json
import os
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

SOURCE = r"""
fn in_slice(values: &[String], key: &String) -> bool {
    <[String]>::contains(values, key)
}

pub fn names(i: i32) -> u32 {
    let mut v = vec![String::from("café"), String::from(""), String::from("café")];
    let k = if i < 0 { String::from("cafe\u{301}") }
            else if i == 0 { String::new() } else { String::from("café") };
    let found = v.contains(&k);
    let in_view = in_slice(&v, &k);
    if !found { v.push(k); }
    v.len() as u32 * 4 + found as u32 * 2 + in_view as u32
}

pub fn coordinates(x: i32) -> u32 {
    let v = vec![(0, 1), (-1, 2), (x, 3)];
    v.contains(&(x, 1)) as u32 + 2 * [(1, 2), (2, 2)].contains(&(x, 2)) as u32
}

pub fn floats(x: f64) -> u32 {
    [(x, 1)].contains(&(x, 1)) as u32 + 2 * [(0.0, 2)].contains(&(-0.0, 2)) as u32
}

pub fn composite(i: i32) -> u32 {
    let v = vec![vec![i, 1], vec![1]];
    v.contains(&vec![0, 1]) as u32
        + 2 * [[1, 2], [3, 4]].contains(&[i, 2]) as u32
        + 4 * [None, Some(1)].contains(&Some(i)) as u32
}

#[derive(Clone, Copy, PartialEq)]
pub enum Mode { Local = -1, Remote = 7, Both = 13 }
#[derive(Clone, Copy, PartialEq)]
pub struct Point { x: f64, y: i32 }

pub fn derived(x: f64) -> u32 {
    let modes = vec![Mode::Local, Mode::Both];
    let mode = if x < 0.0 { Mode::Remote } else { Mode::Both };
    modes.contains(&mode) as u32
        + 2 * [Point { x, y: 1 }].contains(&Point { x, y: 1 }) as u32
        + 4 * [Point { x, y: 1 }].contains(&Point { x, y: 2 }) as u32
}

pub fn empty(i: i32) -> u32 {
    let mut seen = (i == 1) as u32;
    let v: Vec<Mode> = Vec::new();
    let found = { seen += 1; v }.contains(&{ seen *= 3; Mode::Local });
    seen + found as u32
}
"""

GENERIC_MANUAL = r"""
#[derive(Copy, Clone)]
pub struct ReverseEq(pub u64);
impl PartialEq for ReverseEq {
    fn eq(&self, other: &Self) -> bool { self.0 != other.0 }
}
#[derive(Copy, Clone)]
pub struct PositionalEq(pub u64);
impl PartialEq for PositionalEq {
    fn eq(&self, other: &Self) -> bool {
        if self.0 == 1 && other.0 == 7 { true } else { self.0 == other.0 }
    }
}
#[derive(Copy, Clone)]
pub struct EarlyEq(pub u64);
impl PartialEq for EarlyEq {
    fn eq(&self, other: &Self) -> bool {
        if self.0 == 9 && other.0 == 9 { panic!("late comparison") }
        self.0 == other.0
    }
}
#[derive(Copy, PartialEq)]
pub struct SneakyClone(pub u64);
impl Clone for SneakyClone {
    fn clone(&self) -> Self { SneakyClone(99) }
}
#[derive(Copy, Clone, PartialEq, Eq)]
pub struct BuildingId(pub u64);
#[derive(Copy, Clone, PartialEq)]
pub struct Inner(pub u64);
#[derive(Copy, Clone, PartialEq)]
pub struct Outer { pub inner: Inner, pub tag: u8 }
#[derive(Copy, Clone, PartialEq)]
pub enum Choice { A(Inner), B { x: u8 }, C }
#[derive(Copy, Clone, PartialEq)]
pub struct FloatKey(pub f64);
pub fn generic_contains<T: Copy + PartialEq>(xs: &[T], needle: T) -> bool {
    xs.contains(&needle)
}
pub fn push_unique<T: Copy + PartialEq>(xs: &mut Vec<T>, value: T) -> bool {
    if xs.contains(&value) { false } else { xs.push(value); true }
}
pub fn reverse_probe(n: i32) -> i32 {
    let xs = [ReverseEq((n as u64) % 3), ReverseEq(2)];
    generic_contains(&xs, ReverseEq(2)) as i32
}
pub fn positional_probe(n: i32) -> i32 {
    let _ = n;
    let xs = [PositionalEq(1), PositionalEq(2)];
    generic_contains(&xs, PositionalEq(7)) as i32
}
pub fn early_probe(n: i32) -> i32 {
    let _ = n;
    let xs = [EarlyEq(1), EarlyEq(9)];
    generic_contains(&xs, EarlyEq(1)) as i32
}
pub fn clone_probe(n: i32) -> i32 {
    let _ = n;
    let mut xs: Vec<SneakyClone> = Vec::new();
    let added = push_unique(&mut xs, SneakyClone(2));
    (xs[0].0 + added as u64) as i32
}
pub fn id_probe(n: i32) -> i32 {
    let mut xs = vec![BuildingId(1)];
    let added = push_unique(&mut xs, BuildingId((n as u64) % 3));
    (xs.len() as u64 * 10 + added as u64) as i32
}
pub fn choice_probe(n: i32) -> i32 {
    let needle = match (n as u64) % 4 {
        0 => Choice::A(Inner(1)),
        1 => Choice::A(Inner(2)),
        2 => Choice::B { x: 2 },
        _ => Choice::C,
    };
    let xs = [Choice::A(Inner(1)), Choice::B { x: 2 }, Choice::C];
    generic_contains(&xs, needle) as i32
}
pub fn outer_probe(n: i32) -> i32 {
    let needle = Outer { inner: Inner((n as u64) % 3), tag: 2 };
    let xs = [Outer { inner: Inner(1), tag: 2 }, Outer { inner: Inner(2), tag: 3 }];
    generic_contains(&xs, needle) as i32
}
pub fn float_probe(n: i32) -> i32 {
    let _ = n;
    let nan = f64::from_bits(9221120237041090561);
    let xs = [FloatKey(nan), FloatKey(-0.0)];
    (generic_contains(&xs, FloatKey(nan)) as u64 * 2
        + generic_contains(&xs, FloatKey(0.0)) as u64) as i32
}
pub fn u64_probe(n: i32) -> i32 {
    let mut xs = vec![1u64];
    let added = push_unique(&mut xs, (n as u64) % 3);
    (xs.len() as u64 * 10 + added as u64) as i32
}
"""

TRAP_SOURCE = r"""
#[derive(Copy, Clone)]
pub struct TrapEq(pub u64);
impl PartialEq for TrapEq {
    fn eq(&self, other: &Self) -> bool {
        if self.0 == 1 && other.0 == 7 { panic!("lhs item, rhs needle") }
        self.0 == other.0
    }
}
pub fn generic_contains<T: Copy + PartialEq>(xs: &[T], needle: T) -> bool {
    xs.contains(&needle)
}
pub fn trap_probe() -> i32 {
    let xs = [TrapEq(1)];
    generic_contains(&xs, TrapEq(7)) as i32
}
"""

NEGATIVE = """
#[derive(Copy, Clone)]
pub struct Key(pub i32);
impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool { self.0 % 10 == other.0 % 10 }
}
#[derive(Copy, Clone, PartialEq)]
pub struct Wrapped(Key);
pub fn manual(v: &[Key], k: Key) -> bool { v.contains(&k) }
pub fn nested(v: &Vec<(i32, Key)>, k: Key) -> bool { v.contains(&(0,k)) }
pub fn wrapped(v: &[Wrapped], k: Wrapped) -> bool { v.contains(&k) }
pub fn generic<T: PartialEq>(v: &[T], k: &T) -> bool { v.contains(k) }
"""

BLOOD = """namespace baport
test "contains edge cases" {
    assert names(-1) == 16
    assert names(0) == 15
    assert names(1) == 15
    assert coordinates(0) == 1
    assert coordinates(1) == 2
    assert coordinates(-1) == 0
    assert composite(1) == 6
    assert composite(0) == 1
    let nan = f64.from_bits(9221120237041090561)
    assert floats(nan) == 2
    assert floats(-0.0) == 3
    assert derived(nan) == 1
    assert derived(-1.0) == 2
    assert derived(0.0) == 3
    assert empty(0) == 3
}
"""


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup"), "requires Blood and rustup")
class SliceContains(unittest.TestCase):
    def setUp(self):
        if TOOLCHAIN not in subprocess.check_output(["rustup", "toolchain", "list"], text=True):
            self.skipTest("requires the pinned rustc-dev nightly")
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.source = Path(tmp.name) / "contains.rs"
        self.port = Path(tmp.name) / "port"

    def translate(self, source, *options):
        self.source.write_text(source)
        result = subprocess.run(
            [*CLI, self.source, self.port, *options], capture_output=True, text=True
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return json.loads((self.port / "translation.json").read_text())

    def test_value_equality(self):
        report = self.translate(SOURCE, "--verify", "--edges", "--count", "256")
        symbols = ["names", "coordinates", "floats", "composite", "derived", "empty"]
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], symbols)
        self.assertEqual(report["verified_samples"], len(symbols) * 256)
        (self.port / "contains_test.blood").write_text(BLOOD)
        subprocess.run(["blood", "test", "--engine", "native"], cwd=self.port, check=True)

    def test_custom_or_unknown_equality_stays_blocked(self):
        report = self.translate(NEGATIVE)
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        self.assertIsNone(todos["manual"])
        self.assertIsNone(todos["generic"])
        for name in ("nested", "wrapped"):
            with self.subTest(name=name):
                self.assertIn("contains of a non-scalar element", todos[name])

    def test_generic_copy_partial_eq_dispatches_real_witness(self):
        report = self.translate(GENERIC_MANUAL, "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"],
            [
                "reverse_probe",
                "positional_probe",
                "early_probe",
                "clone_probe",
                "id_probe",
                "choice_probe",
                "outer_probe",
                "float_probe",
                "u64_probe",
            ],
        )
        self.assertEqual(report["verified_samples"], 288)
        generated = self.port.parent / "full"
        result = subprocess.run(
            [*CLI, self.source, generated], capture_output=True, text=True
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        text = (generated / "port.blood").read_text()
        self.assertIn(
            "pub fn generic_contains<T: Copy + BaTrait_std_cmp_PartialEq>", text
        )
        self.assertIn("impl BaTrait_std_cmp_PartialEq for u64", text)
        self.assertNotIn("impl BaTrait_std_cmp_PartialEq for u32", text)
        self.assertNotIn("impl BaTrait_std_cmp_PartialEq for i32", text)
        test = generated / "direct_test.blood"
        test.write_text("""test "direct generic manual partial eq dispatch" {
    assert baport.generic_contains<baport.ReverseEq>([baport.ReverseEq { field0: 1u64 }], move baport.ReverseEq { field0: 3u64 })
    assert !baport.generic_contains<baport.ReverseEq>([baport.ReverseEq { field0: 1u64 }], move baport.ReverseEq { field0: 1u64 })
    assert baport.generic_contains<baport.PositionalEq>([baport.PositionalEq { field0: 1u64 }], move baport.PositionalEq { field0: 7u64 })
    assert baport.generic_contains<baport.EarlyEq>([baport.EarlyEq { field0: 1u64 }, baport.EarlyEq { field0: 9u64 }], move baport.EarlyEq { field0: 1u64 })
    let xs: Vec<u64> = [1u64, 2u64]
    assert !baport.push_unique<u64>(mut xs, 2u64)
    assert xs.len() == 2u64
    assert baport.push_unique<u64>(mut xs, 3u64)
    assert xs.len() == 3u64
    let ids: Vec<baport.BuildingId> = [baport.BuildingId { field0: 1u64 }]
    assert !baport.push_unique<baport.BuildingId>(mut ids, baport.BuildingId { field0: 1u64 })
    assert baport.push_unique<baport.BuildingId>(mut ids, baport.BuildingId { field0: 2u64 })
    assert ids.len() == 2u64
    assert baport.generic_contains<baport.Outer>([baport.Outer { inner: baport.Inner { field0: 1u64 }, tag: 2u8 }], move baport.Outer { inner: baport.Inner { field0: 1u64 }, tag: 2u8 })
    assert !baport.generic_contains<baport.Outer>([baport.Outer { inner: baport.Inner { field0: 1u64 }, tag: 2u8 }], move baport.Outer { inner: baport.Inner { field0: 1u64 }, tag: 3u8 })
    assert baport.generic_contains<baport.Choice>([baport.Choice.A { field0: baport.Inner { field0: 1u64 } }], move baport.Choice.A { field0: baport.Inner { field0: 1u64 } })
    assert !baport.generic_contains<baport.Choice>([baport.Choice.A { field0: baport.Inner { field0: 1u64 } }], move baport.Choice.C {})
    let nan = f64.from_bits(9221120237041090561u64)
    assert !baport.generic_contains<baport.FloatKey>([baport.FloatKey { field0: nan }], move baport.FloatKey { field0: nan })
    assert baport.generic_contains<baport.FloatKey>([baport.FloatKey { field0: -0.0 }], move baport.FloatKey { field0: 0.0 })
}
""")
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", generated / "direct-db", test],
            cwd=generated,
            capture_output=True,
            text=True,
            env={
                **os.environ,
                "BLOOD_CC": "/usr/bin/clang-19",
                "BLOOD_NO_VERDICT_CACHE": "1",
            },
        )
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        self.assertIn("executed=1 passed=1", native.stdout)

    def test_manual_partial_eq_order_trap_matches_rust(self):
        report = self.translate(TRAP_SOURCE)
        functions = {item["rust"]: item for item in report["functions"]}
        self.assertIsNone(functions["trap_probe"]["todo"])
        test = self.port / "trap_test.blood"
        test.write_text("""test "manual partial eq order trap" {
    assert baport.trap_probe() == 0
}
""")
        blood = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.port.parent / "trap-db", test],
            cwd=self.port,
            capture_output=True,
            text=True,
            env={
                **os.environ,
                "BLOOD_CC": "/usr/bin/clang-19",
                "BLOOD_NO_VERDICT_CACHE": "1",
            },
        )
        self.assertNotEqual(blood.returncode, 0, blood.stdout + blood.stderr)
        self.assertIn("blood trap", blood.stdout + blood.stderr)
        self.assertIn("TrapEq_eq", blood.stdout + blood.stderr)

        oracle = self.port.parent / "oracle.rs"
        oracle.write_text(
            f'include!("{self.source}");\nfn main() {{ println!("{{}}", trap_probe()); }}\n'
        )
        binary = self.port.parent / "oracle"
        compile_oracle = subprocess.run(
            ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-o", binary],
            capture_output=True,
            text=True,
        )
        self.assertEqual(compile_oracle.returncode, 0, compile_oracle.stderr)
        rust = subprocess.run([binary], capture_output=True, text=True)
        self.assertNotEqual(rust.returncode, 0)
        self.assertIn("lhs item, rhs needle", rust.stderr)
    def test_unsupported_manual_eq_witness_stays_blocked(self):
        report = self.translate(r"""
#[derive(Copy, Clone)]
pub struct BadEq(pub u64);
impl PartialEq for BadEq {
    fn eq(&self, other: &Self) -> bool {
        unsafe { *(1 as *const u64) == other.0 }
    }
}
pub fn generic_contains<T: Copy + PartialEq>(xs: &[T], needle: T) -> bool {
    xs.contains(&needle)
}
pub fn bad_probe() -> bool {
    let xs = [BadEq(1)];
    generic_contains(&xs, BadEq(1))
}
""")
        functions = {item["rust"]: item for item in report["functions"]}
        self.assertEqual(functions["bad_probe"]["todo"], "blocked by generic_contains__BadEq")
        instance = next(
            item for item in report["instances"] if item["name"] == "generic_contains__BadEq"
        )
        self.assertEqual(instance["todo"], "concrete trait witness")

    def test_noncopy_contains_moves_after_borrow_and_divergent_ne(self):
        report = self.translate(r"""
#[derive(PartialEq)]
pub struct BuildingId(pub u32);
#[derive(Copy, Clone, PartialEq)]
pub struct UnusedId(pub u64);
pub struct ReverseEq(pub u64);
impl PartialEq for ReverseEq {
    fn eq(&self, other: &Self) -> bool { self.0 != other.0 }
}
pub struct Odd(pub u64);
impl PartialEq for Odd {
    fn eq(&self, other: &Self) -> bool { self.0 == other.0 }
    fn ne(&self, _other: &Self) -> bool { true }
}
pub fn push_unique<T: PartialEq>(v: &mut Vec<T>, t: T) {
    if !v.contains(&t) { v.push(t); }
}
pub fn push_unique_id(v: &mut Vec<BuildingId>, t: BuildingId) {
    push_unique(v, t)
}
pub fn generic_contains<T: PartialEq>(xs: &[T], needle: T) -> bool {
    xs.contains(&needle)
}
pub fn generic_ne<T: PartialEq>(a: T, b: T) -> bool { a != b }
pub fn probe(n: i32) -> i32 {
    let mut xs = Vec::new();
    push_unique(&mut xs, BuildingId((n as u32) % 3));
    push_unique(&mut xs, BuildingId(1));
    let reverse = {
        let values = [ReverseEq((n as u64) % 3), ReverseEq(2)];
        generic_contains(&values, ReverseEq(2))
    };
    (xs.len() * 10 + reverse as usize + generic_ne(Odd(1), Odd(1)) as usize) as i32
}
""", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["probe"])
        module = (self.port / "module.blood").read_text()
        self.assertIn(
            "pub fn push_unique<T: BaTrait_std_cmp_PartialEq>(mut v: Vec<T>, move t: T)",
            module,
        )
        self.assertIn("impl BaTrait_std_cmp_PartialEq for BuildingId", module)
        self.assertNotIn("impl BaTrait_std_cmp_PartialEq for UnusedId", module)
        self.assertIn("fn ne(this: Odd, _other: Odd) -> bool { Odd_ne(this, _other) }", module)
        test = self.port / "noncopy_test.blood"
        test.write_text("""test "noncopy contains and divergent ne" {
    let ids: Vec<baport.BuildingId> = []
    baport.push_unique<baport.BuildingId>(mut ids, baport.BuildingId { field0: 1u32 })
    baport.push_unique<baport.BuildingId>(mut ids, baport.BuildingId { field0: 1u32 })
    baport.push_unique_id(mut ids, baport.BuildingId { field0: 2u32 })
    assert ids.len() == 2u64
    assert baport.generic_ne<baport.Odd>(move baport.Odd { field0: 1u64 }, move baport.Odd { field0: 1u64 })
    assert baport.generic_ne<baport.ReverseEq>(move baport.ReverseEq { field0: 2u64 }, move baport.ReverseEq { field0: 2u64 })
}
""")
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.port / "noncopy-db", test],
            cwd=self.port,
            capture_output=True,
            text=True,
            env={
                **os.environ,
                "BLOOD_CC": "/usr/bin/clang-19",
                "BLOOD_NO_VERDICT_CACHE": "1",
            },
        )
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        self.assertIn("executed=1 passed=1", native.stdout)


    def test_cross_crate_primitive_and_derived_witnesses_injected_once(self):
        root = self.port.parent / "workspace"
        (root / "dep/src").mkdir(parents=True)
        (root / "app/src").mkdir(parents=True)
        (root / "Cargo.toml").write_text('[workspace]\nmembers=["dep","app"]\nresolver="2"\n')
        (root / "dep/Cargo.toml").write_text('[package]\nname="depeq"\nversion="0.1.0"\nedition="2021"\n')
        (root / "app/Cargo.toml").write_text('[package]\nname="appeq"\nversion="0.1.0"\nedition="2021"\n[dependencies]\ndepeq={path="../dep"}\n')
        (root / "dep/src/lib.rs").write_text(r"""
#[derive(PartialEq)]
pub struct BuildingId(pub u32);
#[derive(PartialEq)]
pub struct SharedId(pub u32);
#[derive(PartialEq)]
pub struct Level(pub u32, pub (u32, u32));
#[derive(PartialEq)]
pub struct LevelId { pub id: u32, pub level: Level }
pub fn push_unique<T: PartialEq>(v: &mut Vec<T>, t: T) {
    if !v.contains(&t) { v.push(t); }
}
pub fn depuse() -> usize {
    let mut xs = Vec::new();
    push_unique(&mut xs, SharedId(1));
    push_unique(&mut xs, SharedId(1));
    xs.len()
}
""")
        (root / "app/src/lib.rs").write_text(r"""
use depeq::{push_unique, BuildingId, SharedId, Level, LevelId};
pub fn probe(n: i32) -> i32 {
    let mut ys = Vec::new();
    push_unique(&mut ys, (n as u32) % 3);
    push_unique(&mut ys, 1u32);
    ys.len() as i32
}
pub fn idprobe(n: i32) -> i32 {
    let mut xs = Vec::new();
    push_unique(&mut xs, BuildingId((n as u32) % 3));
    push_unique(&mut xs, BuildingId(1));
    xs.len() as i32
}
pub fn sharedprobe(n: i32) -> i32 {
    let mut xs = Vec::new();
    push_unique(&mut xs, SharedId((n as u32) % 3));
    push_unique(&mut xs, SharedId(1));
    xs.len() as i32
}
pub fn nestedprobe(n: i32) -> i32 {
    let mut xs = Vec::new();
    let level = Level(7, (1, 2));
    push_unique(&mut xs, LevelId { id: (n as u32) % 3, level });
    push_unique(&mut xs, LevelId { id: 1, level: Level(7, (1, 2)) });
    xs.len() as i32
}
""")
        port = root / "port"
        result = subprocess.run(
            [*CLI, root / "Cargo.toml", port, "--workspace"],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        report = json.loads((port / "translation.json").read_text())
        functions = {item["name"]: item["todo"] for item in report["functions"]}
        self.assertIsNone(functions["ba_depeq.push_unique"])
        self.assertIsNone(functions["ba_appeq.probe"])
        self.assertIsNone(functions["ba_appeq.idprobe"])
        self.assertIsNone(functions["ba_appeq.sharedprobe"])
        self.assertIsNone(functions["ba_depeq.depuse"])
        self.assertIsNone(functions["ba_appeq.nestedprobe"])
        app = (port / "appeq/mod.blood").read_text()
        dep = (port / "depeq/mod.blood").read_text()
        self.assertEqual(app.count("impl ba_depeq.BaTrait_std_cmp_PartialEq for u32"), 1)
        self.assertEqual(
            app.count("impl ba_depeq.BaTrait_std_cmp_PartialEq for ba_depeq.BuildingId"), 1
        )
        self.assertIn(
            "fn eq(arg0: ba_depeq.BuildingId, arg1: ba_depeq.BuildingId) -> bool { (arg0).field0 == (arg1).field0 }",
            app,
        )
        self.assertEqual(
            app.count("impl ba_depeq.BaTrait_std_cmp_PartialEq for ba_depeq.LevelId"), 1
        )
        self.assertIn("((arg0).level).field0 == ((arg1).level).field0", app)
        self.assertNotIn("impl ba_depeq.BaTrait_std_cmp_PartialEq for ba_depeq.SharedId", app)
        self.assertNotIn("impl ba_depeq.BaTrait_std_cmp_PartialEq for u64", app)
        self.assertNotIn("impl BaTrait_std_cmp_PartialEq for u32", dep)
        self.assertNotIn("impl BaTrait_std_cmp_PartialEq for BuildingId", dep)
        self.assertEqual(dep.count("impl BaTrait_std_cmp_PartialEq for SharedId"), 1)
        test = port / "cross_test.blood"
        test.write_text("""test "cross crate primitive and derived witnesses" {
    assert ba_appeq.probe(0) == 2
    assert ba_appeq.probe(1) == 1
    assert ba_appeq.probe(2) == 2
    assert ba_appeq.idprobe(0) == 2
    assert ba_appeq.idprobe(1) == 1
    assert ba_appeq.idprobe(2) == 2
    assert ba_appeq.sharedprobe(0) == 2
    assert ba_appeq.sharedprobe(1) == 1
    assert ba_appeq.nestedprobe(0) == 2
    assert ba_appeq.nestedprobe(1) == 1
    assert ba_appeq.nestedprobe(2) == 2
    let xs: Vec<u32> = []
    ba_depeq.push_unique<u32>(mut xs, move 1u32)
    ba_depeq.push_unique<u32>(mut xs, move 1u32)
    assert xs.len() == 1u64
    let ids: Vec<ba_depeq.BuildingId> = []
    ba_depeq.push_unique<ba_depeq.BuildingId>(mut ids, move ba_depeq.BuildingId { field0: 1u32 })
    ba_depeq.push_unique<ba_depeq.BuildingId>(mut ids, move ba_depeq.BuildingId { field0: 1u32 })
    assert ids.len() == 1u64
    let shared: Vec<ba_depeq.SharedId> = []
    ba_depeq.push_unique<ba_depeq.SharedId>(mut shared, move ba_depeq.SharedId { field0: 1u32 })
    ba_depeq.push_unique<ba_depeq.SharedId>(mut shared, move ba_depeq.SharedId { field0: 1u32 })
    assert shared.len() == 1u64
    let nested: Vec<ba_depeq.LevelId> = []
    ba_depeq.push_unique<ba_depeq.LevelId>(mut nested, move ba_depeq.LevelId { id: 1u32, level: ba_depeq.Level { field0: 7u32, field1: (1u32, 2u32) } })
    ba_depeq.push_unique<ba_depeq.LevelId>(mut nested, move ba_depeq.LevelId { id: 1u32, level: ba_depeq.Level { field0: 7u32, field1: (1u32, 2u32) } })
    assert nested.len() == 1u64
}
""")
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port / "cross-db", test],
            cwd=port,
            capture_output=True,
            text=True,
            env={
                **os.environ,
                "BLOOD_CC": "/usr/bin/clang-19",
                "BLOOD_NO_VERDICT_CACHE": "1",
            },
        )
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        self.assertIn("executed=1 passed=1", native.stdout)


    def test_cross_crate_fake_derive_witness_stays_blocked(self):
        root = self.port.parent / "fake-workspace"
        (root / "dep/src").mkdir(parents=True)
        (root / "app/src").mkdir(parents=True)
        (root / "Cargo.toml").write_text('[workspace]\nmembers=["dep","app"]\nresolver="2"\n')
        (root / "dep/Cargo.toml").write_text('[package]\nname="depeq"\nversion="0.1.0"\nedition="2021"\n')
        (root / "app/Cargo.toml").write_text('[package]\nname="appeq"\nversion="0.1.0"\nedition="2021"\n[dependencies]\ndepeq={path="../dep"}\n')
        (root / "dep/src/lib.rs").write_text(r"""
pub struct BuildingId(pub u32);
#[automatically_derived]
impl PartialEq for BuildingId {
    fn eq(&self, other: &Self) -> bool { self.0 == other.0 }
}
pub struct ManualPart(pub u32);
impl PartialEq for ManualPart {
    fn eq(&self, other: &Self) -> bool { self.0 % 10 == other.0 % 10 }
}
#[derive(PartialEq)]
pub struct NestedManual { pub part: ManualPart }
pub fn push_unique<T: PartialEq>(v: &mut Vec<T>, t: T) {
    if !v.contains(&t) { v.push(t); }
}
""")
        (root / "app/src/lib.rs").write_text(r"""
use depeq::{push_unique, BuildingId, ManualPart, NestedManual};
pub fn idprobe(n: i32) -> i32 {
    let mut xs = Vec::new();
    push_unique(&mut xs, BuildingId((n as u32) % 3));
    xs.len() as i32
}
pub fn nested_manual_probe(n: i32) -> i32 {
    let mut xs = Vec::new();
    push_unique(&mut xs, NestedManual { part: ManualPart((n as u32) % 3) });
    xs.len() as i32
}
""")
        port = root / "port"
        result = subprocess.run(
            [*CLI, root / "Cargo.toml", port, "--workspace"],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        report = json.loads((port / "translation.json").read_text())
        functions = {item["name"]: item["todo"] for item in report["functions"]}
        self.assertEqual(functions["ba_appeq.idprobe"], "blood check [check] rejected trait_impl")
        self.assertEqual(
            functions["ba_appeq.nested_manual_probe"], "blood check [check] rejected trait_impl"
        )
        app = (port / "appeq/mod.blood").read_text()
        self.assertNotIn("impl ba_depeq.BaTrait_std_cmp_PartialEq for ba_depeq.BuildingId", app)
        self.assertNotIn("impl ba_depeq.BaTrait_std_cmp_PartialEq for ba_depeq.NestedManual", app)


    def test_lifetime_structural_witness_and_fake_derive_negative(self):
        report = self.translate(r"""
#[derive(PartialEq)]
pub struct Level(pub u32, pub (u32, u32));
#[derive(PartialEq)]
pub struct LevelRef<'a> { pub id: u32, pub level: &'a Level }
pub fn generic_contains<T: PartialEq>(xs: &[T], needle: T) -> bool {
    xs.contains(&needle)
}
pub fn level_probe(n: i32) -> i32 {
    let a = Level(7, (1, 2));
    let b = Level(7, (1, 2));
    let c = Level(8, (1, 2));
    let xs = [LevelRef { id: 1, level: &a }, LevelRef { id: 2, level: &c }];
    let needle = LevelRef { id: (n as u32) % 3, level: &b };
    let direct = xs.contains(&needle);
    let generic = generic_contains(&xs, needle);
    (direct as u32 * 2 + generic as u32) as i32
}
""", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["level_probe"])
        self.assertEqual(report["verified_samples"], 32)
        module = (self.port / "module.blood").read_text()
        self.assertIn("impl BaTrait_std_cmp_PartialEq for LevelRef", module)
        self.assertIn("(arg0).id == (arg1).id", module)
        self.assertIn("((arg0).level).field0 == ((arg1).level).field0", module)
        test = self.port / "level_test.blood"
        test.write_text("""test "structural lifetime reference witness" {
    let matching: baport.LevelRef = baport.LevelRef { id: 1u32, level: baport.Level { field0: 7u32, field1: (1u32, 2u32) } }
    let other: baport.LevelRef = baport.LevelRef { id: 1u32, level: baport.Level { field0: 8u32, field1: (1u32, 2u32) } }
    let xs: Vec<baport.LevelRef> = [baport.LevelRef { id: 1u32, level: baport.Level { field0: 7u32, field1: (1u32, 2u32) } }]
    assert baport.generic_contains<baport.LevelRef>(xs, move matching)
    assert !baport.generic_contains<baport.LevelRef>(xs, move other)
}
""")
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.port / "level-db", test],
            cwd=self.port,
            capture_output=True,
            text=True,
            env={
                **os.environ,
                "BLOOD_CC": "/usr/bin/clang-19",
                "BLOOD_NO_VERDICT_CACHE": "1",
            },
        )
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        self.assertIn("executed=1 passed=1", native.stdout)

        negative_source = self.port.parent / "fake_lifetime.rs"
        negative_port = self.port.parent / "fake_lifetime_port"
        negative_source.write_text(r"""
pub struct FakeRef<'a>(pub u32, pub &'a u32);
#[automatically_derived]
impl<'a> PartialEq for FakeRef<'a> {
    fn eq(&self, other: &Self) -> bool { self.0 % 10 == other.0 % 10 }
}
pub fn fake_lifetime_probe() -> i32 {
    let x = 1u32;
    let y = 1u32;
    [FakeRef(1, &x)].contains(&FakeRef(11, &y)) as i32
}
""")
        result = subprocess.run(
            [*CLI, negative_source, negative_port], capture_output=True, text=True
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        negative = json.loads((negative_port / "translation.json").read_text())
        functions = {item["rust"]: item for item in negative["functions"]}
        self.assertEqual(
            functions["fake_lifetime_probe"]["todo"],
            "contains of a non-scalar element",
        )

    def test_fake_derive_negative_and_exact_reference_rhs(self):
        report = self.translate(r"""
pub struct Fake(pub u64);
#[automatically_derived]
impl PartialEq for Fake {
    fn eq(&self, other: &Self) -> bool { self.0 % 10 == other.0 % 10 }
}
pub struct Key(pub u64);
impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool { self.0 == other.0 }
}
impl PartialEq<&Key> for Key {
    fn eq(&self, _other: &&Key) -> bool { false }
}
pub fn fake_probe() -> bool {
    [Fake(1)].contains(&Fake(11))
}
pub fn rhs_probe() -> bool {
    [Key(1)].contains(&Key(1))
}
""")
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        self.assertEqual(todos["fake_probe"], "contains of a non-scalar element")
        self.assertIsNone(todos["rhs_probe"])
        module = (self.port / "port.blood").read_text()
        self.assertNotIn("impl BaTrait_std_cmp_PartialEq for Fake", module)
        witness = re.search(
            r"impl BaTrait_std_cmp_PartialEq for Key \{\n(.*?)\n\}", module, re.S
        )
        self.assertIsNotNone(witness)
        self.assertIn("Key_eq(this, other)", witness[1])
        self.assertNotIn("Key_eq_2", witness[1])
        test = self.port / "rhs_test.blood"
        test.write_text('test "exact self rhs witness" {\n    assert baport.rhs_probe()\n}\n')
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.port / "rhs-db", test],
            cwd=self.port,
            capture_output=True,
            text=True,
            env={
                **os.environ,
                "BLOOD_CC": "/usr/bin/clang-19",
                "BLOOD_NO_VERDICT_CACHE": "1",
            },
        )
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        self.assertIn("executed=1 passed=1", native.stdout)

