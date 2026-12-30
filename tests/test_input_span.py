"""Check the dependency MIR for byte-oriented ranges and formatted panics."""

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
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

DEPENDENCY = """
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};

pub static EVENTS: AtomicUsize = AtomicUsize::new(0);
pub struct Effect(pub usize);
impl fmt::Debug for Effect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        EVENTS.fetch_add(1, Ordering::SeqCst);
        write!(f, "{}", self.0)
    }
}
pub fn checked(value: &mut usize) {
    assert!(*value < 3, "bad value {:?}", Effect(*value));
    *value += 1;
}
struct Guard;
impl Drop for Guard {
    fn drop(&mut self) { EVENTS.fetch_add(1, Ordering::SeqCst); }
}
pub fn guarded(value: &mut usize) {
    let _guard = Guard;
    assert!(*value < 3, "bad value {}", *value);
    *value += 1;
}
"""

SOURCE = """
use regex_automata::Input;
use regex_automata::util::pool::{Pool, PoolGuard};
pub fn pooled(pool: &Pool<usize>, fail: bool) -> usize {
    let mut guard = pool.get();
    *guard += 1;
    assert!(!fail);
    let value = *guard;
    PoolGuard::put(guard);
    value
}
pub fn allocate(n: usize) -> regex_automata::PatternSet {
    regex_automata::PatternSet::new(n)
}
pub fn width(h: &str, start: usize) -> usize {
    Input::new(h).span(start..h.len()).get_span().len()
}
pub fn shifted(h: &[u8], start: usize) -> Input<'_> {
    let mut x = Input::new(h);
    x.set_start(start);
    x
}
pub fn input(text: &str) -> Input<'_> { Input::new(text) }
pub fn set(h: &mut Input<'_>, start: usize, end: usize) {
    h.set_span(start..end)
}
pub fn offset(h: &[u8], start: usize) -> (usize, usize) {
    let input = Input::new(h).span(start..h.len());
    (input.start(), input.end())
}
pub fn bounds(h: &str, start: usize, end: usize) -> (usize, usize) {
    let input = Input::new(h).earliest(true).span(start..end);
    (input.start(), input.end())
}
pub fn select<T: Copy>(text: &str, start: usize, table: &[T]) -> Option<T> {
    let range = bounds(text, start, text.len());
    table.get(range.0).copied()
}
pub fn byte(text: &str, start: usize) -> Option<u8> {
    select(text, start, text.as_bytes())
}
pub fn effect(value: &mut usize) { effects::checked(value) }
pub fn guarded(value: &mut usize) { effects::guarded(value) }
"""

ORACLE = """
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::Ordering;
fn main() {
    let h = "é🌷";
    let pool: Pool<usize> = Pool::new(|| 0);
    assert_eq!(pooled(&pool, false), 1);
    assert!(catch_unwind(AssertUnwindSafe(|| pooled(&pool, true))).is_err());
    assert_eq!(pooled(&pool, false), 3);
    let patterns = allocate(5);
    assert_eq!(patterns.capacity(), 5);
    assert!(patterns.is_empty());
    assert_eq!(allocate(0).capacity(), 0);
    let too_many = regex_automata::PatternID::LIMIT + 1;
    assert!(catch_unwind(|| allocate(too_many)).is_err());
    println!("{too_many}");
    assert_eq!(width(h, 2), 4);
    assert_eq!(width(h, 7), 0);
    let shifted_input = shifted(&[255, 0], 1);
    assert_eq!((shifted_input.start(), shifted_input.end()), (1, 2));
    let mut t = input(h);
    assert_eq!(t.haystack(), &[195, 169, 240, 159, 140, 183]);
    assert_eq!(t.end(), 6);
    assert_eq!(bounds(h, 7, 6), (7, 6));
    assert_eq!(bounds(h, 1, 3), (1, 3));
    assert_eq!(bounds("", 0, 0), (0, 0));
    assert_eq!(offset(&[255, 0], 2), (2, 2));
    assert_eq!(select::<u64>(h, 1, &[10, 20]), Some(20));
    assert_eq!(select::<u8>(h, 1, h.as_bytes()), Some(169));
    assert_eq!(byte(h, 1), Some(169));
    assert_eq!(byte(h, 6), None);
    set(&mut t, 2, 5);
    assert_eq!((t.start(), t.end(), t.haystack()), (2, 5, h.as_bytes()));
    assert!(catch_unwind(|| bounds(h, 8, 6)).is_err());
    assert!(catch_unwind(AssertUnwindSafe(|| set(&mut t, 0, 7))).is_err());
    assert_eq!((t.start(), t.end()), (2, 5));
    assert!(catch_unwind(|| effect(&mut 3)).is_err());
    assert!(catch_unwind(|| guarded(&mut 3)).is_err());
    assert_eq!(effects::EVENTS.load(Ordering::SeqCst), 2);
}
"""

CASES = """
test "checked set allocation and span length" {
    let patterns = allocate(5)
    assert patterns.len == 0
    assert patterns.which.len() == 5
    assert !patterns.which[0]
    assert !patterns.which[4]
    assert allocate(0).which.len() == 0
    assert width("é🌷", 2) == 4
    assert width("é🌷", 7) == 0
    let moved = shifted([255u8, 0u8], 1)
    assert moved.span.start == 1
    assert moved.span.end == 2
}
test "capacity exceeds pattern identifier limit" {
    let invalid = allocate(TOO_MANY)
}
test "valid ranges" {
    let t = input("é🌷")
    assert t.haystack.len() == 6
    assert t.haystack[1] == 169u8
    assert t.span.end == 6
    assert bounds("é🌷", 7, 6) == (7u64, 6u64)
    assert bounds("é🌷", 1, 3) == (1u64, 3u64)
    assert bounds("", 0, 0) == (0u64, 0u64)
    assert offset([255u8, 0u8], 2) == (2u64, 2u64)
    assert match select<u64>("é🌷", 1, [10u64, 20u64]) { .Some(x) => x == 20, _ => false }
    assert match SPECIAL("é🌷", 1, [195u8, 169u8]) { .Some(x) => x == 169, _ => false }
    assert match byte("é🌷", 1) { .Some(x) => x == 169, _ => false }
    assert byte("é🌷", 6).is_none()
    set(mut t, 2, 5)
    assert t.span.start == 2
    assert t.span.end == 5
    assert t.haystack.len() == 6
}
test "start past sentinel" {
    let invalid = bounds("é🌷", 8, 6)
}
test "end past length" {
    let t = input("é🌷")
    set(mut t, 0, 7)
}
"""


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup"), "Blood and Rust required")
class InputSpanTest(unittest.TestCase):
    def test_ranges(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dep = root / "effects"
            for path, name in [(dep, "effects"), (root, "consumer")]:
                (path / "src").mkdir(parents=True)
                manifest = f'[package]\nname="{name}"\nversion="0.1.0"\nedition="2021"\n'
                if path == root:
                    manifest += '[dependencies]\neffects={path="effects"}\nregex-automata="=0.4.19"\n'
                (path / "Cargo.toml").write_text(manifest)
            (dep / "src/lib.rs").write_text(DEPENDENCY)
            (root / "src/lib.rs").write_text(SOURCE)
            (root / "src/main.rs").write_text(SOURCE + ORACLE)
            oracle = subprocess.run(["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=root,
                                    text=True, capture_output=True)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            out = root / "port"
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc", root / "Cargo.toml", out],
                check=True, stdout=subprocess.PIPE,
            )
            report = json.loads((out / "translation.json").read_text())
            todo = {f["name"]: f["todo"] for f in report["functions"]}
            for method in ("effect", "guarded", "pooled"):
                self.assertTrue(todo[method])
            for method in ("input", "set", "bounds", "offset", "select", "byte",
                           "width", "shifted", "allocate"):
                self.assertIsNone(todo[method], todo)
            port = out / "port.blood"
            text = port.read_text()
            special = re.search(r"fn (select_\w+)\(", text)[1]
            cases = CASES.replace("SPECIAL", special).replace("TOO_MANY", oracle.stdout.strip())
            port.write_text(text + cases)
            subprocess.run(["blood", "check", "--json", "--all-errors"], cwd=out,
                           check=True, stdout=subprocess.PIPE)
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "port.blood"], cwd=out,
                env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), text=True,
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            )
            # The invalid ranges and capacity must trap at their validation,
            # not at a test assertion or a generated slice bounds check.
            self.assertEqual(run.returncode, 1, run.stdout)
            self.assertIn("executed=5 passed=2 failed=3 skipped=0 refused=0", run.stdout)
            for method in ("bounds", "set", "allocate"):
                self.assertIn(f"blood trap: assertion_failed in baport:baport.{method} at", run.stdout)
