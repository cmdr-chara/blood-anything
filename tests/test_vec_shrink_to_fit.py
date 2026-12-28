"""Vec::shrink_to_fit preserves contents while capacity stays outside the model."""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

SOURCE = r'''
pub struct Holder {
    values: Vec<u8>,
}

pub fn shrink_values(seed: u8) -> u64 {
    let mut values = vec![seed, 1, 2];
    values.reserve(20);
    values.shrink_to_fit();
    values.iter().map(|x| *x as u64).sum()
}

pub fn shrink_nested(seed: u8) -> u64 {
    let mut values = Vec::new();
    values.push(vec![seed, 1]);
    values.push(vec![2, seed.wrapping_add(3)]);
    values.shrink_to_fit();
    let mut sum = 0u64;
    for inner in values {
        for x in inner {
            sum += x as u64;
        }
    }
    sum
}

pub fn shrink_field(seed: u8) -> u64 {
    let mut holder = Holder { values: vec![seed, 4, 8] };
    holder.values.reserve(9);
    holder.values.shrink_to_fit();
    holder.values.iter().map(|x| *x as u64).sum()
}
'''

NEGATIVE = r'''
fn make<'a>(values: &'a mut Vec<u8>, log: &mut Vec<u8>) -> &'a mut Vec<u8> {
    log.push(1);
    values
}

pub fn computed_receiver(seed: u8) -> u64 {
    let mut values = vec![seed, 1];
    let mut log = Vec::new();
    make(&mut values, &mut log).shrink_to_fit();
    values.len() as u64
}
'''


class VecShrinkToFit(unittest.TestCase):
    def translate(self, root, text, verify=True):
        source = Path(root, "probe.rs")
        out = Path(root, "out")
        source.write_text(text)
        run = subprocess.run(
            [sys.executable, "skills/blood-anything/scripts/ba.py", "translate",
             "--rustc", str(source), str(out), *(["--verify", "--edges", "--count", "40"] if verify else [])],
            cwd=ROOT, capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        return out, json.loads((out / "translation.json").read_text())

    def test_contents_match_rust(self):
        with tempfile.TemporaryDirectory() as root:
            _, report = self.translate(root, SOURCE)
            self.assertEqual([f["name"] for f in report["functions"] if f["todo"]], [])
            self.assertEqual(len(report["verified_symbols"]), SOURCE.count("pub fn "))

    def test_computed_receiver_stays_conservative(self):
        with tempfile.TemporaryDirectory() as root:
            _, report = self.translate(root, NEGATIVE, verify=False)
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["computed_receiver"]["todo"], "vector edit receiver")


if __name__ == "__main__":
    unittest.main()
