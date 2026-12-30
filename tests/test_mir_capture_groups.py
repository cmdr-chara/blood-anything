"""Exercise a borrowed cursor in generic and specialized array maps."""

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

CURSORS = """
use std::iter::{Flatten, FusedIterator};
use std::sync::atomic::{AtomicUsize, Ordering};
static EVENTS: AtomicUsize = AtomicUsize::new(0);

struct Custom(u8);
impl Iterator for Custom {
    type Item = Option<u8>;
    fn next(&mut self) -> Option<Self::Item> { Some(Some(self.0)) }
    fn flatten(self) -> Flatten<Self> {
        EVENTS.fetch_add(1, Ordering::SeqCst);
        panic!()
    }
}
impl FusedIterator for Custom {}

struct Guard(u8);
impl Iterator for Guard {
    type Item = Option<u8>;
    fn next(&mut self) -> Option<Self::Item> { Some(Some(self.0)) }
}
impl FusedIterator for Guard {}
impl Drop for Guard {
    fn drop(&mut self) { EVENTS.fetch_add(1, Ordering::SeqCst); }
}

pub fn overridden(x: u8) -> u8 { Custom(x).flatten().next().unwrap() }
pub fn guarded(x: u8) -> u8 { Guard(x).flatten().next().unwrap() }
"""

SOURCE = """
use regex_automata::util::captures::Captures;

pub fn text<'h, const N: usize>(c: &Captures, h: &'h str) -> (&'h str, [&'h str; N]) {
    c.extract(h)
}

pub fn raw<'h, const N: usize>(c: &Captures, h: &'h [u8]) -> (&'h [u8], [&'h [u8]; N]) {
    c.extract_bytes(h)
}

pub fn texts<'h>(c: &Captures, h: &'h str) -> (&'h str, [&'h str; 2]) {
    text::<2>(c, h)
}

pub fn slices<'h>(c: &Captures, h: &'h [u8]) -> (&'h [u8], [&'h [u8]; 2]) {
    raw::<2>(c, h)
}

pub fn overridden(x: u8) -> u8 { cursors::overridden(x) }
pub fn guarded(x: u8) -> u8 { cursors::guarded(x) }
"""

ORACLE = """
fn main() {
    use regex_automata::{PatternID, util::{captures::GroupInfo, primitives::NonMaxUsize}};
    let mut c = Captures::all(GroupInfo::new([[None::<&str>; 4]]).unwrap());
    c.set_pattern(Some(PatternID::ZERO));
    for (slot, offset) in c.slots_mut().iter_mut().zip([1, 4, 0, 0, 1, 3, 3, 4]) {
        if offset != 0 { *slot = NonMaxUsize::new(offset); }
    }
    let s = "xézy";
    let bytes = &[0, 255, 129, 0, 8];
    assert_eq!(text::<2>(&c, s), ("éz", ["é", "z"]));
    assert_eq!(texts(&c, s), text::<2>(&c, s));
    assert_eq!(raw::<2>(&c, bytes), slices(&c, bytes));
    assert_eq!(slices(&c, bytes), (&bytes[1..4], [&bytes[1..3], &bytes[3..4]]));
    assert_eq!(text::<0>(&c, s), ("éz", []));
    assert!(std::panic::catch_unwind(|| text::<3>(&c, s)).is_err());
    assert!(std::panic::catch_unwind(|| raw::<2>(&c, &bytes[..3])).is_err());
    c.slots_mut()[5] = NonMaxUsize::new(2);
    assert!(std::panic::catch_unwind(|| texts(&c, s)).is_err());
}
"""

# NonMaxUsize stores each initialized offset plus one. The first subgroup
# is absent and must be skipped between the whole match and the two groups.
CASES = """
struct PairSize {}
impl BaConst_usize for PairSize { fn value() -> u64 { 2 } }
fn slot(n: u64) -> Option<Ext_regex_automata__util__primitives__NonMaxUsize> {
    .Some(Ext_regex_automata__util__primitives__NonMaxUsize {field0: n + 1})
}
fn makeGroups() -> Ext_regex_automata__util__captures__Captures {
    let zero = Ext_regex_automata__util__primitives__SmallIndex {field0: 0}
    let start = Ext_regex_automata__util__primitives__SmallIndex {field0: 2}
    let end = Ext_regex_automata__util__primitives__SmallIndex {field0: 8}
    let indexing = Ext_regex_automata__util__captures__GroupInfoInner {
        slot_ranges: [(start, end)], name_to_index: [Map.new()],
        index_to_name: [[.None, .None, .None, .None]], memory_extra: 0
    }
    Ext_regex_automata__util__captures__Captures {
        group_info: Ext_regex_automata__util__captures__GroupInfo {field0: move indexing},
        pid: .Some(Ext_regex_automata__PatternID {field0: zero}),
        slots: [slot(1), slot(4), .None, .None, slot(1), slot(3), slot(3), slot(4)]
    }
}
struct Zero {}
impl BaConst_usize for Zero { fn value() -> u64 { 0 } }
struct Three {}
impl BaConst_usize for Three { fn value() -> u64 { 3 } }

test "extract empty" {
    let p = text<Zero>(makeGroups(), "xézy")
    assert p.0 == "éz"
    assert p.1.len() == 0
}

test "extract missing" {
    let p = text<Three>(makeGroups(), "xézy")
}

test "extract bounds" {
    let data: [u8] = [0, 255, 129]
    let p = raw<PairSize>(makeGroups(), data)
}

test "extract boundary" {
    let c = makeGroups()
    c.slots[5] = slot(2)
    let p = texts(c, "xézy")
}
"""


def blood_cases():
    cases = CASES
    for function in ('text<PairSize>', 'text__2', 'texts'):
        cases += f'''
    test "extract {function}" {{
        let p = {function}(makeGroups(), "xézy")
        assert p.0 == "éz"
        assert p.1.len() == 2
        assert p.1[0] == "é"
        assert p.1[1] == "z"
    }}'''
    for function in ('raw<PairSize>', 'raw__2', 'slices'):
        cases += f'''
    test "extract {function}" {{
        let data: [u8] = [0, 255, 129, 0, 8]
        let p = {function}(makeGroups(), data)
        assert p.0.len() == 3
        assert p.0[0] == 255 && p.0[1] == 129 && p.0[2] == 0
        assert p.1.len() == 2
        assert p.1[0].len() == 2 && p.1[1].len() == 1
        assert p.1[0][0] == 255 && p.1[0][1] == 129 && p.1[1][0] == 0
    }}'''
    return cases


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup"), "Blood and Rust required")
class CaptureGroupTest(unittest.TestCase):
    def test_cursor_across_map(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dep = root / "cursors"
            for path, name in [(dep, "cursors"), (root, "consumer")]:
                (path / "src").mkdir(parents=True)
                manifest = f'[package]\nname="{name}"\nversion="0.1.0"\nedition="2021"\n'
                if path == root:
                    manifest += '[dependencies]\ncursors={path="cursors"}\nregex-automata="=0.4.19"\n'
                (path / "Cargo.toml").write_text(manifest)
            (dep / "src/lib.rs").write_text(CURSORS)
            (root / "src/lib.rs").write_text(SOURCE)
            (root / "src/main.rs").write_text(SOURCE + ORACLE)
            oracle = subprocess.run(["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=root,
                                    text=True, capture_output=True)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            out = root / "port"
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc", root / "Cargo.toml", out],
                check=True, stdout=subprocess.PIPE, env=env,
            )
            report = json.loads((out / "translation.json").read_text())
            todo = {f["name"]: f["todo"] for f in report["functions"] + report["instances"]}
            for name in ("text", "raw", "text__2", "raw__2", "texts", "slices"):
                self.assertIsNone(todo[name], todo)
            for name in ("overridden", "guarded"):
                self.assertTrue(todo[name], todo)
            port = out / "port.blood"
            port.write_text(port.read_text() + blood_cases())
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=out, env=env, text=True, capture_output=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native-db", "port.blood"],
                cwd=out, env=env, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            )
            self.assertEqual(run.returncode, 1, run.stdout)
            self.assertIn("picked=10 executed=10 passed=7 failed=3 skipped=0 refused=0", run.stdout)
            for name in ("text__2 at", "raw at", "text at"):
                self.assertIn(f"blood trap: assertion_failed in baport:baport.{name}", run.stdout)
