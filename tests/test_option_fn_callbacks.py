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


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


SOURCE = r'''
pub fn digit(chars: Vec<char>, i: usize) -> bool {
    chars.get(i + 2).is_some_and(char::is_ascii_digit)
}

pub fn chardef(chars: Vec<Option<u32>>, id: usize) -> Option<u32> {
    chars.get(id).and_then(Option::as_ref).copied()
}

pub fn flatten_slot<T: Copy>(slots: &[Option<T>], at: usize) -> Option<&T> {
    slots.get(at).and_then(Option::as_ref)
}

pub fn flatten_u64_caller(slots: &[Option<u64>], at: usize) -> Option<&u64> {
    flatten_slot(slots, at)
}

pub struct Glyph {
    pub widths: Vec<u16>,
    pub image: Option<u32>,
}

pub fn glyph_at(glyphs: &[Option<Glyph>], at: usize) -> Option<&Glyph> {
    glyphs.get(at).and_then(Option::as_ref)
}

pub fn trim_trailing_empty(mut rows: Vec<Vec<u16>>) -> Vec<Vec<u16>> {
    while rows.last().is_some_and(Vec::is_empty) {
        rows.pop();
    }
    rows
}
'''

ORACLE = SOURCE + r'''
fn main() {
    assert!(digit(vec!['x', '0', '5'], 0));
    assert!(!digit(vec!['x', '0', 'x'], 0));
    assert!(!digit(vec![], 0));
    assert_eq!(chardef(vec![None, Some(7)], 1), Some(7));
    assert_eq!(chardef(vec![None], 0), None);

    let slots = vec![Some(9_u64), None];
    assert_eq!(flatten_slot::<u64>(&slots, 0), Some(&9));
    assert_eq!(flatten_slot::<u64>(&slots, 1), None);
    assert_eq!(flatten_u64_caller(&slots, 0), Some(&9));

    let glyphs = vec![Some(Glyph { widths: vec![65, 66], image: Some(4) }), None];
    let glyph = glyph_at(&glyphs, 0).unwrap();
    assert_eq!(glyph.widths, vec![65, 66]);
    assert_eq!(glyph.image, Some(4));
    assert!(glyph_at(&glyphs, 1).is_none());

    assert_eq!(trim_trailing_empty(vec![vec![1], vec![], vec![]]), vec![vec![1]]);
    assert!(trim_trailing_empty(vec![vec![], vec![]]).is_empty());
    assert_eq!(
        trim_trailing_empty(vec![vec![1], vec![], vec![2], vec![]]),
        vec![vec![1], vec![], vec![2]]
    );
}
'''

NEGATIVE = r'''
use std::cell::Cell;

pub struct ManualClone {
    pub value: u32,
}
impl Clone for ManualClone {
    fn clone(&self) -> Self {
        ManualClone { value: self.value + 1 }
    }
}
pub fn manual_slot(slots: &[Option<ManualClone>], at: usize) -> Option<&ManualClone> {
    slots.get(at).and_then(Option::as_ref)
}

pub struct DropGlyph {
    pub value: u32,
}
impl Drop for DropGlyph {
    fn drop(&mut self) {}
}
pub fn drop_slot(slots: &[Option<DropGlyph>], at: usize) -> Option<&DropGlyph> {
    slots.get(at).and_then(Option::as_ref)
}

pub struct CellGlyph {
    pub cell: Cell<u32>,
}
pub fn cell_slot(slots: &[Option<CellGlyph>], at: usize) -> Option<&CellGlyph> {
    slots.get(at).and_then(Option::as_ref)
}
'''

TEST = '''namespace baport
test "option function callbacks" {
    assert digit([120u32, 48u32, 53u32], 0u64)
    assert !digit([120u32, 48u32, 120u32], 0u64)
    assert !digit([], 0u64)
    assert match chardef([Option<u32>.None, Option<u32>.Some(7u32)], 1u64) { .Some(v) => v == 7u32, .None => false }
    assert match chardef([Option<u32>.None], 0u64) { .Some(_) => false, .None => true }
    let slots: [Option<u64>] = [Option<u64>.Some(9u64), Option<u64>.None]
    assert match flatten_slot<u64>(slots, 0u64) { .Some(v) => v == 9u64, .None => false }
    assert match flatten_slot<u64>(slots, 1u64) { .Some(_) => false, .None => true }
    assert match flatten_slot__u64(slots, 0u64) { .Some(v) => v == 9u64, .None => false }
    assert match flatten_u64_caller(slots, 0u64) { .Some(v) => v == 9u64, .None => false }
    let glyphs: [Option<Glyph>] = [Option<Glyph>.Some(Glyph { widths: [65u16, 66u16], image: Option<u32>.Some(4u32) }), Option<Glyph>.None]
    let glyph = match glyph_at(glyphs, 0u64) { .Some(g) => g, .None => { assert false } }
    assert glyph.widths == [65u16, 66u16]
    assert match glyph.image { .Some(v) => v == 4u32, .None => false }
    assert match glyph_at(glyphs, 1u64) { .Some(_) => false, .None => true }
    assert trim_trailing_empty([[1u16], [], []]) == [[1u16]]
    assert trim_trailing_empty([[], []]) == []
    assert trim_trailing_empty([[1u16], [], [2u16], []]) == [[1u16], [], [2u16]]
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class OptionFnCallbacks(unittest.TestCase):
    def test_standard_function_items_and_option_as_ref(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", root / "oracle-bin"],
                check=True,
            )
            subprocess.run([root / "oracle-bin"], check=True)

            input_rs = root / "input.rs"
            input_rs.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, input_rs, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "digit",
                "chardef",
                "flatten_slot",
                "flatten_u64_caller",
                "glyph_at",
                "trim_trailing_empty",
            ]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIn(
                "flatten_slot__u64",
                (port / "port.blood").read_text(),
                "caller monomorphization",
            )

            (port / "option_fn_callbacks_test.blood").write_text(TEST)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "option_fn_callbacks_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)

            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    def test_observable_option_payloads_stay_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            input_rs = root / "negative.rs"
            input_rs.write_text(NEGATIVE)
            port = root / "negative-port"
            subprocess.run([*CLI, input_rs, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["manual_slot"]["todo"], "Option::as_ref callback representation")
            self.assertIsNotNone(items["drop_slot"]["todo"])
            self.assertIsNotNone(items["cell_slot"]["todo"])


if __name__ == "__main__":
    unittest.main()
