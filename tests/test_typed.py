import json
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


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        self.assertEqual(report["parser"], "rustc_driver")
        return report, {f["name"]: f for f in report["functions"]}

    def test_expanded_hir_and_differential_verification(self):
        port = self.root / "port"
        report, items = self.translate(ROOT / "examples/translate/typed.rs", port, "--verify")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_samples"], 192)
        self.assertCountEqual(
            report["verified_symbols"], ["square", "twice", "dispatch", "total", "recover", "recurse"]
        )
        self.assertEqual(items["update"]["mut_params"], [0])
        self.assertEqual(items["twice"]["mut_params"], [])
        self.assertEqual(items["checked_next"]["fails"], ["BaError0"])
        self.assertEqual(items["recover"]["fails"], [])
        self.assertCountEqual(items["apply"]["calls"], ["Offset_score", "Scale_score"])
        (port / "behavior.blood").write_text('''namespace baport

test "translated values and mutation" {
    assert (try checked_next(2)).ok().unwrap_or(0) == 5
    assert (try checked_next(-7)).is_err()
    assert choose(.Some(42)) == 42
    assert choose(.None) == -1
    let data: [i32; 2] = [4, 7]
    bump(mut data)
    assert data[0] == 5
    assert data[1] == 8
}
''')
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_only_registered_trait_variants_are_constructed(self):
        source = self.root / "dispatch.rs"
        source.write_text("""
trait Read { fn read(&self) -> i32; }
struct A(i32);
impl Read for A { fn read(&self) -> i32 { self.0 } }
struct B<T>(T);
impl<T> Read for B<T> { fn read(&self) -> i32 { 2 } }
fn caller(x: &dyn Read) -> i32 { x.read() }
pub fn generic(n: i32) -> i32 { caller(&B(n)) }
pub fn concrete(n: i32) -> i32 { caller(&A(n)) }
""")
        report, items = self.translate(source, self.root / "port", "--verify")
        self.assertIn("missing dispatch variant", items["generic"]["todo"])
        self.assertEqual(report["verified_symbols"], ["concrete"])

    def test_specialized_copy_does_not_satisfy_generic_blood_bound(self):
        source = self.root / "specialized.rs"
        source.write_text("""
struct Inner<T>(T);
impl Copy for Inner<i32> {}
impl Clone for Inner<i32> { fn clone(&self) -> Self { *self } }
struct Outer<T: Copy>(T);
fn nested(x: Outer<Inner<i32>>) -> i32 { x.0.0 }
fn indirect(x: Outer<Option<Inner<i32>>>) -> i32 { 1 }
fn supported(x: Outer<i32>) -> i32 { x.0 }
""")
        _, items = self.translate(source, self.root / "port")
        for name in ("nested", "indirect"):
            self.assertIn("non-Copy generic argument", items[name]["todo"])
        self.assertIsNone(items["supported"]["todo"])

    def test_vector_repetition(self):
        source = self.root / "repeated.rs"
        source.write_text("""
pub fn repeated(n: i32) -> i32 {
    let mut step = n;
    let mut data = vec![{ step += 1; step }; { step += 2; 3 }];
    data[0] = step;
    data[0] + data[1] + data[2]
}
pub fn empty(n: i32) -> i32 {
    let mut count = n;
    let data = vec![{ count += 1; 3 }; 0];
    count + data.len() as i32
}
pub fn matrix(n: i32) -> i32 {
    let mut rows = vec![vec![n; 2]; 3];
    rows[0][1] = 19;
    rows[1][1] + rows[0][1]
}
pub fn options(n: i32) -> i32 {
    let mut data = vec![Some(n); 3];
    data[1] = None;
    data[2].unwrap_or(5)
}
struct Special(i32);
impl Clone for Special {
    fn clone(&self) -> Self { Special(self.0 + 1) }
}
pub fn custom(n: i32) -> i32 { vec![Special(n); 3][0].0 }
""")
        report, items = self.translate(source, self.root / "port", "--verify")
        self.assertCountEqual(report["verified_symbols"], ["repeated", "empty", "matrix", "options"])
        self.assertIn("vector repetition requires Clone", items["custom"]["todo"])

    def test_local_generic_structs_and_enums(self):
        source = self.root / "generic.rs"
        source.write_text("""
#[derive(Clone, Copy)]
struct Point<T> { x: T, y: T }
#[derive(Clone, Copy)]
struct Pair { a: Point<i32>, b: Point<i32> }
#[derive(Clone, Copy)]
enum Choice<A, B> { Left(A), Right(B) }
fn replace<T: Copy>(dst: &mut Point<T>, src: &Point<T>) { *dst = *src; }
fn left<A, B>(item: Choice<A, B>) -> Option<A> {
    match item { Choice::Left(x) => Some(x), _ => None }
}
pub fn points(n: i32) -> i32 {
    let p = Point { x: n, y: 3 };
    let mut pair = Pair { a: p, b: Point { x: 1, y: 2 } };
    replace(&mut pair.b, &p);
    pair.b.x + pair.a.y
}
pub fn choose(n: i32) -> i32 {
    let item = if n < 0 { Choice::Left(n) } else { Choice::Right(1u32) };
    left(item).unwrap_or(42)
}
fn text(p: Point<String>) -> String { p.x }
fn borrowed(p: Point<&i32>) -> i32 { *p.x }
fn add<T: std::ops::AddAssign>(p: &mut Point<T>, x: T) { p.x += x; }
""")
        report, items = self.translate(source, self.root / "port", "--verify")
        self.assertCountEqual(report["verified_symbols"], ["points", "choose"])
        self.assertEqual(report["verified_samples"], 64)
        self.assertIn("non-Copy generic argument", items["text"]["todo"])
        self.assertIn("borrowed generic argument", items["borrowed"]["todo"])
        self.assertIn("overloaded compound assignment", items["add"]["todo"])

    def test_float_bits_preserve_payloads(self):
        source = self.root / "bits.rs"
        source.write_text("""
pub fn bits32(x: u32) -> u32 { f32::to_bits(f32::from_bits(x)) }
pub fn bits64(x: u64) -> u64 { f64::from_bits(x).to_bits() }
pub fn negative_zero() -> u32 { f32::to_bits(-0.0) }
""")
        port = self.root / "port"
        report, _ = self.translate(source, port, "--verify", "--edges")
        self.assertCountEqual(report["verified_symbols"], ["bits32", "bits64", "negative_zero"])
        # Check integer representations so NaN comparisons include the payload.
        assertions = ["namespace baport", "", 'test "IEEE 754 round trips" {']
        for width, patterns in [
            (32, [0x80000000, 0x7F800000, 0xFF800000, 0x7FC12345, 0x7F812345, 1]),
            (64, [0x8000000000000000, 0x7FF0000000000000, 0xFFF0000000000000,
                  0x7FF8123456789ABC, 0x7FF0123456789ABC, 1]),
        ]:
            for bits in patterns:
                assertions.append(f"    assert bits{width}({bits}) == {bits}")
        assertions.append("}")
        (port / "bits.blood").write_text("\n".join(assertions) + "\n")
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_cargo_modules_effects_and_blocked_callers(self):
        manifest = self.root / "Cargo.toml"
        manifest.write_text('[package]\nname="example"\nversion="0.1.0"\nedition="2021"\n')
        src = self.root / "src"
        src.mkdir()
        (src / "lib.rs").write_text("""
mod inner;
use inner::lookup;
pub fn outer() -> Option<String> { lookup() }
pub fn caller(n: i32) -> i32 { inner::unsupported(n) }
pub fn independent(n: i32) -> i32 { (0..n).fold(0, |a, b| a + b) }
""")
        (src / "inner.rs").write_text("""
pub fn lookup() -> Option<String> { std::env::var("BA_TEST").ok() }
pub fn unsupported(n: i32) -> i32 { unsafe { std::ptr::read(&n) } }
""")
        for name in ("first", "cached"):
            port = self.root / name
            report, items = self.translate(manifest, port)
            self.assertEqual(report["blocked"], 2)
            self.assertTrue(report["needs_port"])
            self.assertIn("independent", report["symbols"])
            self.assertIn("inner.rs", items["unsupported"]["location"])
            self.assertEqual(items["outer"]["needs"], ["std.sys.Env"])
            self.assertIn("blocked by unsupported", items["caller"]["todo"])
            self.assertIn("// TODO inner::unsupported", (port / "port.blood").read_text())

    def test_partial_port_verifies_only_supported_exports(self):
        source = self.root / "partial.rs"
        source.write_text("""
pub fn broken(x: i32) -> i32 { x.checked_add(1).unwrap() }
fn helper(mut x: i32) -> i32 { x += 1; x }
pub fn good(x: i32) -> i32 { crate::helper(x) }
""")
        report, _ = self.translate(source, self.root / "port", "--verify", "--edition", "2021")
        self.assertEqual(report["verified_symbols"], ["good"])
        self.assertTrue(report["needs_port"])

    def test_bench_preserves_analyzed_debug_configuration(self):
        source = self.root / "config.rs"
        source.write_text("""
#[cfg(debug_assertions)]
fn value() -> i32 { 1 }
#[cfg(not(debug_assertions))]
fn value() -> i32 { 2 }
pub fn add(x: i32) -> i32 { x + crate::value() }
""")
        report, _ = self.translate(source, self.root / "port", "--bench", "--count", "4")
        self.assertEqual(report["verified_symbols"], ["add"])
        self.assertEqual(report["verified_samples"], 4)

    def test_hygienic_locals(self):
        source = self.root / "locals.rs"
        source.write_text("""
macro_rules! add { ($v:expr) => {{ let x = 2; x + $v }}; }
pub fn hygiene(x: i32) -> i32 { add!(x) }
pub fn ref_alias(x: i32) -> i32 {
    let cell = std::cell::Cell::new(x);
    let ref alias = cell;
    alias.set(42);
    cell.get()
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify")
        self.assertCountEqual(report["verified_symbols"], ["hygiene", "ref_alias"])

    def test_named_ranges_evaluate_fields_in_source_order(self):
        source = self.root / "ranges.rs"
        source.write_text("""
use std::ops::Range;
pub fn named(n: i32) -> i32 { (Range { end: 4, start: 1 }).sum::<i32>() + n }
pub fn ordered(n: i32) -> i32 {
    let mut start = 0;
    let mut total = n;
    for x in (Range { end: { start += 1; 4 }, start }) {
        total += x;
    }
    total
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify")
        self.assertCountEqual(report["verified_symbols"], ["named", "ordered"])

    def test_fold_evaluates_sources_before_seed_and_adapters_after(self):
        source = self.root / "fold.rs"
        source.write_text("""
pub fn bounded(n: i32) -> i32 {
    let mut end = 3;
    (0..end).fold({ end = 0; n }, |a, b| a + b) + end
}
pub fn inclusive(n: i32) -> i32 {
    let end = std::cell::Cell::new(3);
    (1..=end.get()).filter(|x| *x > end.get()).map(|x| x + end.get())
        .fold({ end.set(1); n }, |a, b| a + b)
}
pub fn snapshot(n: i32) -> i32 {
    let mut data = [n, 2];
    data.into_iter().fold({ data[0] = 0; 0 }, |a, b| a + b) + data[0]
}
pub fn borrowed(n: i32) -> i32 {
    let mut data = [n, 2];
    data.iter_mut().fold(0, |a, b| { *b += 1; a + *b }) + data[0]
}
""")
        report, _ = self.translate(source, self.root / "port", "--verify")
        self.assertCountEqual(
            report["verified_symbols"], ["bounded", "inclusive", "snapshot", "borrowed"]
        )

    def test_move_captures_and_array_iteration(self):
        source = self.root / "captures.rs"
        source.write_text("""
pub fn captured(n: i32) -> i32 {
    let mut offset = n;
    let total = (0..3).map(move |i| { offset += 1; i + offset }).sum::<i32>();
    total + offset
}
pub fn ordered(n: i32) -> i32 {
    let mut value = n;
    (0..2).map(move |i| i + value)
        .fold({ value = 7; 0 }, move |acc, i| acc + i + value)
}
pub fn copied(n: i32) -> i32 {
    let mut data = [n, 2, 3];
    data.into_iter().map(|i| { data[1] = 99; i }).sum::<i32>() + data[1]
}
pub fn projected(n: i32) -> i32 {
    let pair = (n, 2);
    (0..2).map(move |i| i + pair.0).sum()
}
pub fn computed(n: i32) -> i32 {
    let mut x = n;
    let data = [1, 2];
    ({ x += 1; &data }).iter().map(move |i| *i + x).sum()
}
""")
        report, items = self.translate(source, self.root / "port", "--verify")
        self.assertCountEqual(report["verified_symbols"], ["captured", "ordered", "copied"])
        self.assertIn("iterator capture by value", items["projected"]["todo"])
        self.assertIn("computed borrow", items["computed"]["todo"])

    def test_reassignable_cell_alias_blocks_callers(self):
        source = self.root / "alias.rs"
        source.write_text("""
use std::cell::Cell;
fn set(x: &Cell<i32>) { x.set(42); }
fn reassigned(n: i32) -> i32 {
    let a = Cell::new(n);
    let b = Cell::new(1);
    let mut r = &a;
    if n > 0 { r = &b; }
    set(r);
    a.get()
}
pub fn caller(n: i32) -> i32 { reassigned(n) }
""")
        report, items = self.translate(source, self.root / "port")
        self.assertEqual(report["symbols"], ["set"])
        self.assertIn("reassignable reference", items["reassigned"]["todo"])
        self.assertIn("blocked by reassigned", items["caller"]["todo"])

    def test_custom_drop_blocks_implicit_calls(self):
        source = self.root / "guard.rs"
        source.write_text("""
struct Guard(i32);
impl Drop for Guard {
    fn drop(&mut self) { assert!(self.0 >= 0); }
}
fn guarded(x: i32) -> i32 { let _guard = Guard(x); x }
struct Outer { guard: Guard }
pub fn early(x: i32) -> i32 {
    let outer = Outer { guard: Guard(x) };
    if x < 0 { return x; }
    outer.guard.0
}
pub fn caller(x: i32) -> i32 { guarded(x) }
pub fn independent(x: i32) -> i32 { x }
pub fn collections(v: Vec<i32>, s: String) -> usize { v.len() + s.len() }
""")
        report, items = self.translate(source, self.root / "port")
        self.assertTrue(any("custom Drop for Guard" in d for d in report["diagnostics"]))
        self.assertIn("Guard", items["guarded"]["todo"])
        self.assertIn("Outer", items["early"]["todo"])
        self.assertIn("blocked by guarded", items["caller"]["todo"])
        self.assertCountEqual(report["symbols"], ["independent", "collections"])

    def test_result_items_do_not_fail_the_enclosing_function(self):
        source = self.root / "errors.rs"
        source.write_text("""
fn bad(x: i32) -> Result<i32, i32> { Err(x) }
pub fn count(n: i32) -> Result<usize, i32> {
    Ok([n].into_iter().map(|x| Ok::<i32, i32>(bad(x)?)).count())
}
pub fn direct(n: i32) -> usize { (0..n).map(|x| bad(x)).count() }
#[test]
fn counts_failed_item() { assert_eq!(count(-1), Ok(1)); }
""")
        binary = self.root / "count"
        subprocess.run(
            ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", "--test", source, "-o", binary],
            check=True,
        )
        subprocess.run([binary], check=True)
        report, items = self.translate(source, self.root / "port")
        for name in ("count", "direct"):
            self.assertIn("Result-valued iterator callback", items[name]["todo"])
        self.assertEqual(report["symbols"], ["bad"])

    def test_mutable_dispatch_restores_payload_on_error(self):
        source = self.root / "dispatch.rs"
        source.write_text("""
pub trait Update { fn add(&mut self, n: i32) -> Result<i32, i32>; }
pub struct Store(i32);
impl Update for Store {
    fn add(&mut self, n: i32) -> Result<i32, i32> {
        self.0 += n;
        if n < 0 { Err(n) } else { Ok(self.0) }
    }
}
pub fn change(store: &mut dyn Update, n: i32) -> Result<i32, i32> {
    store.add(n)
}
""")
        port = self.root / "port"
        report, _ = self.translate(source, port)
        self.assertEqual(report["blocked"], 0)
        (port / "behavior.blood").write_text('''namespace baport

test "failed mutation remains visible" {
    let d = DynUpdate.AsStore(Store { field0: 3 })
    assert (try change(mut d, -1)).is_err()
    assert (try change(mut d, 2)).ok().unwrap_or(0) == 4
}
''')
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_invalid_input_is_not_published(self):
        source = self.root / "bad.rs"
        source.write_text("pub fn bad() -> i32 { false }")
        port = self.root / "port"
        result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("mismatched types", result.stderr)
        self.assertFalse(port.exists())
