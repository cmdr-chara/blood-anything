import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

# Literal copies of TheAlgorithms/Rust bodies mutating hash maps through the
# entry API. subarray_sum_equals_k (general/subarray_sum_equals_k.rs),
# char_count (string/anagram.rs), build_frequency_map
# (compression/huffman_encoding.rs) use the scalar counter shape; the
# task_assignment fragment (dynamic_programming/task_assignment.rs) uses
# or_insert_with(Vec::new).push. Effects in the key, default, operand and
# pushed value pin Rust's evaluation order; the oracle digests are produced
# by the verify harness. Sizes and lookups are compared through order-
# independent observations only, since Rust does not specify iteration order.
PROBE = '''use std::collections::HashMap;

fn genval(seed: u64, i: u64) -> i64 {
    ((seed.wrapping_mul(1103515245).wrapping_add(i.wrapping_mul(12345)).wrapping_add(7) % 101) as i64) - 50
}

pub fn subarray_probe(seed: u64) -> i64 {
    let mut nums = [0i32; 12];
    let mut i = 0usize;
    while i < 12 {
        nums[i] = (genval(seed, i as u64) % 7) as i32;
        i += 1;
    }
    let k = (seed % 5) as i32;
    let mut prefix_sum_count: HashMap<i64, i32> = HashMap::new();
    prefix_sum_count.insert(0, 1);
    let mut prefix_sum: i64 = 0;
    let mut count = 0;
    for &num in nums.iter() {
        prefix_sum += num as i64;
        let target = prefix_sum - k as i64;
        if let Some(&freq) = prefix_sum_count.get(&target) {
            count += freq;
        }
        *prefix_sum_count.entry(prefix_sum).or_insert(0) += 1;
    }
    count as i64
}

pub fn counter_order(seed: u64) -> u64 {
    let mut log = 0u64;
    let mut seen: HashMap<i64, i64> = HashMap::new();
    let mut i = 0u64;
    while i < 6 {
        let n = genval(seed, i) % 4;
        *seen.entry({ log = (log * 10 + 1) % 100000; n }).or_insert({ log = (log * 10 + 2) % 100000; 40 }) += { log = (log * 10 + 3) % 100000; 2 };
        i += 1;
    }
    let first = seen.get(&0).copied().unwrap_or(0) as u64;
    log % 1000000000 + first * 1000000000
}

pub fn push_order(seed: u64) -> u64 {
    let mut log = 0u64;
    let mut groups: HashMap<u64, Vec<u64>> = HashMap::new();
    let mut i = 0u64;
    while i < 6 {
        let k = (genval(seed, i) % 3).unsigned_abs() % 3;
        let v = (genval(seed, i + 100) % 10).unsigned_abs();
        groups.entry({ log = (log * 10 + 1) % 100000; k }).or_insert_with(Vec::new).push({ log = (log * 10 + 3) % 100000; v });
        i += 1;
    }
    let len0 = groups.get(&0).map(|v| v.len()).unwrap_or(0) as u64;
    let len1 = groups.get(&1).map(|v| v.len()).unwrap_or(0) as u64;
    let content = groups.get(&0).and_then(|v| v.first()).copied().unwrap_or(99);
    (log % 1000000) + len0 * 1000000 + len1 * 10000000 + content * 100000000
}

pub fn default_counter(seed: u64) -> u64 {
    let mut counts: HashMap<u64, usize> = HashMap::default();
    let mut i = 0u64;
    while i < 8 {
        let k = (genval(seed, i) % 5).unsigned_abs() % 5;
        *counts.entry(k).or_insert(0) += 1;
        i += 1;
    }
    let total = counts.get(&2).copied().unwrap_or(0) + counts.len();
    total as u64
}

pub fn char_counter(seed: u64) -> u64 {
    let text = if seed % 2 == 0 { "abracadabra" } else { "mississippi" };
    let mut res = HashMap::new();
    for c in text.chars() {
        *res.entry(c).or_insert(0) += 1;
    }
    let a = res.get(&'a').copied().unwrap_or(0);
    (a + res.len()) as u64
}

pub fn discard_order(seed: u64) -> u64 {
    let mut log = 0u64;
    let mut seen: HashMap<i64, i64> = HashMap::new();
    let mut i = 0u64;
    while i < 6 {
        let n = genval(seed, i) % 3;
        seen.entry({ log = (log * 10 + 1) % 100000; n })
            .or_insert({ log = (log * 10 + 2) % 100000; 40 });
        i += 1;
    }
    let first = seen.get(&0).copied().unwrap_or(99) as u64;
    (log % 1000000) + first * 1000000 + (seen.len() as u64) * 100000000
}

pub fn generic_entry<Node: std::hash::Hash + Eq + Copy>(x: Node, y: Node) -> u64 {
    let mut counts: HashMap<Node, usize> = HashMap::default();
    counts.entry(x).or_insert(0);
    *counts.entry(y).or_insert(0) += 1;
    counts.len() as u64 + if x == y { 10 } else { 20 }
}

pub fn generic_entry_u64(seed: u64) -> u64 {
    generic_entry(seed % 3, (seed / 2) % 3)
}

pub fn generic_vec_entry<Node: std::hash::Hash + Eq + Copy>(x: Node, y: Node) -> u64 {
    let mut groups: HashMap<Node, Vec<u64>> = HashMap::default();
    groups.entry(x).or_default().push(1);
    groups.entry(y).or_default().push(2);
    let xl = groups.get(&x).map(|v| v.len()).unwrap_or(0) as u64;
    let yl = groups.get(&y).map(|v| v.len()).unwrap_or(0) as u64;
    groups.len() as u64 + xl * 10 + yl * 100
}

pub fn generic_vec_entry_u64(seed: u64) -> u64 {
    generic_vec_entry(seed % 3, (seed / 2) % 3)
}

pub fn vec_deque_default(seed: u64) -> u64 {
    let mut queue = std::collections::VecDeque::default();
    queue.push_back(seed % 10);
    queue.push_front(seed % 7);
    queue.push_back(seed % 5);
    queue.pop_back().unwrap_or(90) + queue.pop_front().unwrap_or(90) * 10 + (queue.len() as u64) * 100
}
'''

NEGATIVE = '''use std::collections::HashMap;

pub fn entry_string_key(s: &str) -> usize {
    let mut counts: HashMap<String, usize> = HashMap::new();
    *counts.entry(s.to_string()).or_insert(0) += 1;
    counts.len()
}

pub fn entry_lazy_effect(log: &mut u64) -> usize {
    let mut counts: HashMap<u64, Vec<u64>> = HashMap::new();
    counts.entry(1).or_insert_with(|| { *log += 1; Vec::new() }).push(7);
    counts.len()
}
'''


class EntryMutationTest(unittest.TestCase):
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

    def test_entry_bodies_verify_against_rust(self):
        result, out = self.translate(PROBE)
        self.assertEqual(result.returncode, 0, result.stderr[-500:])
        report = json.loads((out / "translation.json").read_text())
        items = {f["name"]: f for f in report["functions"]}
        verified = set(report.get("verified_symbols", []))
        for name in [
            "subarray_probe",
            "counter_order",
            "push_order",
            "default_counter",
            "char_counter",
            "discard_order",
            "generic_entry_u64",
            "generic_vec_entry_u64",
            "vec_deque_default",
        ]:
            self.assertIsNone(items[name].get("todo"), f"{name}: {items[name].get('todo')}")
            self.assertIn(name, verified, f"{name} not verified against rust")
        self.assertGreaterEqual(report.get("verified_samples", 0), 40)

        test = out / "entry_generic_test.blood"
        test.write_text('namespace baport\n\ntest "direct generic entry statements" {\n    assert generic_entry<u64>(1u64, 1u64) == 11u64\n    assert generic_entry<u64>(1u64, 2u64) == 22u64\n    assert generic_entry<i32>(1i32, 1i32) == 11u64\n    assert generic_entry<i32>(1i32, 2i32) == 22u64\n    assert generic_vec_entry<u64>(1u64, 1u64) == 221u64\n    assert generic_vec_entry<u64>(1u64, 2u64) == 112u64\n    assert generic_vec_entry<i32>(1i32, 1i32) == 221u64\n    assert generic_vec_entry<i32>(1i32, 2i32) == 112u64\n}\n')
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            ["blood", "--db", out / "entry-check-db", "check", "--json", "--all-errors"],
            cwd=out,
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
        native = subprocess.run(
            ["blood", "test", "entry_generic_test.blood", "--engine", "native", "--db", out / "entry-native.db"],
            cwd=out,
            env=env,
            capture_output=True,
            text=True,
        )
        output = native.stdout + native.stderr
        self.assertEqual(native.returncode, 0, output)
        self.assertIn(
            "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
            output,
        )

    def test_negative_shapes_stay_todo(self):
        result, out = self.translate(NEGATIVE, verify=False)
        self.assertEqual(result.returncode, 0, result.stderr[-500:])
        report = json.loads((out / "translation.json").read_text())
        fs = report["functions"] if isinstance(report, dict) else report
        items = {f["name"]: f for f in fs}
        # Keys that are not Copy would need a clone the map never performs.
        self.assertIsNotNone(items["entry_string_key"].get("todo"))
        # A user closure inside or_insert_with would run at a different time.
        self.assertIsNotNone(items["entry_lazy_effect"].get("todo"))



# Hostile probes from review: eager empty-vector insertion when the pushed
# value exits through `?` (the vector must already be in the map), and the
# right side of a compound entry assignment evaluating before the receiver
# index chain.
HOSTILE = '''use std::collections::HashMap;

fn half(x: u64) -> Result<u64, u64> {
    if x % 2 == 0 { Ok(x / 2) } else { Err(x) }
}

fn attempt(m: &mut HashMap<u64, Vec<u64>>, x: u64) -> Result<(), u64> {
    m.entry(x).or_default().push(half(x)?);
    Ok(())
}

// case 5: the empty vector is already inserted when the pushed value fails
pub fn eager_probe(seed: u64) -> i64 {
    let mut m: HashMap<u64, Vec<u64>> = HashMap::new();
    let x = seed % 20;
    let r = attempt(&mut m, x);
    let len = m.len() as i64;
    let inside = m.get(&x).map(|v| v.len() as i64).unwrap_or(-1);
    let err = if r.is_err() { 100 } else { 0 };
    err + len * 10 + inside
}

fn next(l: &mut u64, n: u64) -> usize {
    *l = l.wrapping_add(n);
    (*l % 3) as usize
}

// case 6: rhs evaluates before the receiver index chain
pub fn order_probe(seed: u64) -> i64 {
    let mut ms: Vec<HashMap<u64, u32>> = Vec::new();
    ms.push(HashMap::new());
    ms.push(HashMap::new());
    ms.push(HashMap::new());
    let mut l = seed % 5;
    let x = seed % 7;
    *ms[next(&mut l, 1)].entry(x).or_insert(3) += next(&mut l, 2) as u32 + 1;
    let mut total = 0i64;
    let mut i = 0usize;
    while i < 3 {
        if let Some(v) = ms[i].get(&x) {
            total += (i as i64) * 100 + *v as i64;
        }
        i += 1;
    }
    total * 10 + (l % 10) as i64
}
'''

class HostileEntryTest(unittest.TestCase):
    def test_hostile_entry_probes_verify_against_rust(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        src = Path(tmp.name) / "input.rs"
        out = Path(tmp.name) / "out"
        src.write_text(HOSTILE)
        result = subprocess.run(
            [*CLI, str(src), str(out), "--verify", "--edges", "--count", "40"],
            capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr[-400:])
        report = json.loads((out / "translation.json").read_text())
        verified = set(report.get("verified_symbols", []))
        for name in ["eager_probe", "order_probe"]:
            self.assertIn(name, verified, f"{name} not verified against rust")
        self.assertGreaterEqual(report.get("verified_samples", 0), 80)


if __name__ == "__main__":
    unittest.main()
