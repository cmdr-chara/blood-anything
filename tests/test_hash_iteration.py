import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

# Order-independent terminals over hash containers. is_isogram is the literal
# copy of string/isogram.rs (values().all with a pure comparison predicate).
# The other probes build maps of ten or more elements with two different
# insertion orders derived from the seed and reduce them through count, sum
# of unsigned values, min/max of scalar keys and any/all with pure
# comparison-only predicates.
PROBE = '''use std::collections::HashMap;

pub fn is_isogram(s: &str) -> Result<bool, u64> {
    let mut counts = HashMap::new();
    for c in s.chars() {
        if !c.is_alphabetic() {
            if c == ' ' {
                continue;
            }
            return Err(1);
        }
        let lower = c.to_ascii_lowercase();
        *counts.entry(lower).or_insert(0usize) += 1;
    }
    Ok(counts.values().all(|&count| count == 1))
}

fn build(seed: u64, swapped: bool) -> HashMap<u64, u64> {
    let mut m = HashMap::new();
    let mut i = 0u64;
    while i < 10 {
        let key = (seed.wrapping_mul(13).wrapping_add(i * 7)) % 23;
        let value = (seed.wrapping_add(i * 3)) % 11;
        if swapped {
            m.insert(22u64.wrapping_sub(key), value);
        } else {
            m.insert(key, value);
        }
        i += 1;
    }
    m
}

pub fn count_probe(seed: u64) -> i64 {
    let a = build(seed, false);
    let b = build(seed, true);
    (a.keys().count() + b.values().count()) as i64
}

pub fn sum_probe(seed: u64) -> i64 {
    let m = build(seed, false);
    let total: u64 = m.values().sum();
    total as i64
}

pub fn minmax_probe(seed: u64) -> i64 {
    let m = build(seed, false);
    let lo = m.keys().min().copied().unwrap_or(0);
    let hi = m.keys().max().copied().unwrap_or(0);
    (lo + hi) as i64
}

pub fn anyall_probe(seed: u64) -> i64 {
    let m = build(seed, true);
    let small = m.values().all(|v| *v < 12);
    let some = m.keys().any(|k| *k == 0);
    (small as i64) * 2 + (some as i64)
}

pub fn isogram_probe(seed: u64) -> i64 {
    let mut text = String::new();
    let mut i = 0u64;
    while i < 8 {
        let c = (b'a' + ((seed.wrapping_mul(17).wrapping_add(i * 5)) % 20) as u8) as char;
        text.push(c);
        i += 1;
    }
    match is_isogram(&text) {
        Ok(true) => 1,
        Ok(false) => 0,
        Err(_) => -1,
    }
}
'''

# Every excluded shape must stay TODO: `for` loops, fold, find, signed or
# floating sums, pair min/max, impure predicates, position/next.
NEGATIVE = '''use std::collections::HashMap;

fn build(seed: u64) -> HashMap<u64, u64> {
    let mut m = HashMap::new();
    let mut i = 0u64;
    while i < 10 {
        m.insert((seed.wrapping_add(i * 7)) % 23, i);
        i += 1;
    }
    m
}

pub fn for_loop(seed: u64) -> u64 {
    let m = build(seed);
    let mut total = 0;
    for (k, v) in &m {
        total += k + v;
    }
    total
}

pub fn for_keys(seed: u64) -> u64 {
    let m = build(seed);
    let mut total = 0;
    for k in m.keys() {
        total += k;
    }
    total
}

pub fn fold_sum(seed: u64) -> u64 {
    let m = build(seed);
    m.values().fold(0u64, |a, b| a + b)
}

pub fn find_key(seed: u64) -> u64 {
    let m = build(seed);
    if m.keys().find(|k| **k > 3).is_some() { 1 } else { 0 }
}

pub fn signed_sum(seed: u64) -> i64 {
    let mut m = HashMap::new();
    m.insert(1u64, seed as i64);
    m.insert(2u64, 2i64);
    m.values().sum()
}

pub fn float_sum(seed: u64) -> u64 {
    let mut m = HashMap::new();
    m.insert(1u64, seed as f64);
    m.insert(2u64, 2.0f64);
    m.values().sum::<f64>() as u64
}

pub fn pair_min(seed: u64) -> u64 {
    let m = build(seed);
    if m.iter().min().is_some() { 1 } else { 0 }
}

pub fn impure_predicate(seed: u64) -> u64 {
    let m = build(seed);
    if m.values().all(|v| *v + 1 > 0) { 1 } else { 0 }
}

pub fn mutation_predicate(seed: u64) -> u64 {
    let m = build(seed);
    let mut hits = 0u64;
    if m.keys().all(|k| { hits += 1; *k > 0 }) { 1 } else { 0 }
}
'''

class HashIterationTest(unittest.TestCase):
    def translate(self, text, verify=True):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        src = Path(tmp.name) / "input.rs"
        out = Path(tmp.name) / "out"
        src.write_text(text)
        result = subprocess.run(
            [*CLI, str(src), str(out), *(["--verify", "--edges", "--count", "40"] if verify else [])],
            capture_output=True,
            text=True,
        )
        return result, out

    def test_order_independent_terminals_verify_against_rust(self):
        result, out = self.translate(PROBE)
        self.assertEqual(result.returncode, 0, result.stderr[-500:])
        report = json.loads((out / "translation.json").read_text())
        fs = report["functions"] if isinstance(report, dict) else report
        items = {f["name"]: f for f in fs}
        verified = set(report.get("verified_symbols", []))
        for name in ["count_probe", "sum_probe", "minmax_probe", "anyall_probe", "isogram_probe"]:
            self.assertIsNone(items[name].get("todo"), f"{name}: {items[name].get('todo')}")
            self.assertIn(name, verified, f"{name} not verified against rust")
        self.assertGreaterEqual(report.get("verified_samples", 0), 40)

    def test_order_dependent_forms_stay_todo(self):
        result, out = self.translate(NEGATIVE, verify=False)
        self.assertEqual(result.returncode, 0, result.stderr[-500:])
        report = json.loads((out / "translation.json").read_text())
        fs = report["functions"] if isinstance(report, dict) else report
        items = {f["name"]: f for f in fs}
        for name in [
            "for_loop",
            "for_keys",
            "fold_sum",
            "find_key",
            "signed_sum",
            "float_sum",
            "pair_min",
            "impure_predicate",
            "mutation_predicate",
        ]:
            self.assertIsNotNone(items[name].get("todo"), f"{name} must stay todo")

if __name__ == "__main__":
    unittest.main()
