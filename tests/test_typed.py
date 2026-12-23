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
