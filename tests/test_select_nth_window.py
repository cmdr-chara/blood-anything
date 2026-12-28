"""Conservative negative tests for select_nth_unstable_by windows."""

import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]

# Even a pure comparator is not enough: select_nth_unstable_by only promises
# some partitioned permutation. The concrete permutation is observable through
# the owner and through the returned slices, so sorting is not a valid model.
LIB = r'''
pub fn lowest_keys(weights: &[u32], count: usize) -> Vec<usize> {
    let len = weights.len();
    let mut ids: Vec<usize> = (0..len).collect();
    if count >= len {
        return ids;
    }
    let (lowest, _, _) = ids.select_nth_unstable_by(count, |a, b| {
        weights[*a].cmp(&weights[*b])
    });
    lowest.sort_unstable();
    lowest.to_vec()
}

pub fn tie_case() -> Vec<usize> {
    let weights = [0u32, 0];
    lowest_keys(&weights, 1)
}

pub fn owner_observation_negative(values: &mut [usize], at: usize) -> usize {
    let (_lowest, _, _) = values.select_nth_unstable_by(at, |a, b| a.cmp(b));
    values[0]
}

fn compare_ids(a: &usize, b: &usize) -> std::cmp::Ordering {
    a.cmp(b)
}

pub fn opaque_comparator_negative(values: &mut [usize], at: usize) {
    let (_lowest, _, _) = values.select_nth_unstable_by(at, compare_ids);
}

pub fn effectful_capture_negative(values: &mut [usize], at: usize) {
    use std::cell::Cell;
    let hits = Cell::new(0usize);
    let (_lowest, _, _) = values.select_nth_unstable_by(at, |a, b| {
        hits.set(hits.get() + 1);
        a.cmp(b)
    });
}
'''

MANIFEST = '''[package]
name = "select-nth-window"
version = "0.1.0"
edition = "2021"
[workspace]
'''

SELECT_TODO = "method core::slice::<impl [T]>::select_nth_unstable_by"


def installed():
    return shutil.which("rustc") and shutil.which("blood")


@unittest.skipUnless(installed(), "requires rustc and Blood")
class SelectNthWindow(unittest.TestCase):
    def test_select_nth_windows_stay_conservative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(MANIFEST)
            (root / "src/lib.rs").write_text(LIB)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, root / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "lowest_keys",
                "owner_observation_negative",
                "opaque_comparator_negative",
                "effectful_capture_negative",
            ]:
                self.assertEqual(items[name]["todo"], SELECT_TODO, name)
            self.assertEqual(items["tie_case"]["todo"], "blocked by lowest_keys")


if __name__ == "__main__":
    unittest.main()
