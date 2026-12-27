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

HEAP = r'''
fn heapify<T, S>(data: &mut [T], mut less_than: S)
where
    S: FnMut(&T, &T) -> bool,
{
    for i in (0..data.len() / 2).rev() {
        sift_down(data, i, &mut less_than);
    }
}

fn sift_down<T, S>(heap: &mut [T], index: usize, mut less_than: S)
where
    S: FnMut(&T, &T) -> bool,
{
    debug_assert!(index <= heap.len());
    let mut pos = index;
    let mut child = 2 * pos + 1;
    while child + 1 < heap.len() {
        child += usize::from(less_than(&heap[child + 1], &heap[child]));
        if !less_than(&heap[child], &heap[pos]) {
            return;
        }
        heap.swap(pos, child);
        pos = child;
        child = 2 * pos + 1;
    }
    if child + 1 == heap.len() && less_than(&heap[child], &heap[pos]) {
        heap.swap(pos, child);
    }
}
'''

SOURCE = HEAP + r'''
fn encode(data: &[u64], calls: u64) -> u64 {
    let mut out = calls;
    for &x in data { out = out * 16 + x; }
    out
}
fn input(n: i32) -> Vec<u64> {
    match n.rem_euclid(4) {
        0 => vec![5, 1, 4, 3, 2],
        1 => vec![1, 2, 4, 3, 5],
        2 => vec![9, 8, 7, 6, 5],
        _ => vec![4],
    }
}
pub fn standard_forward(n: i32) -> u64 {
    let mut data = input(n);
    let mut calls = 0u64;
    heapify(&mut data, |a, b| { calls += 1; a < b });
    encode(&data, calls)
}
pub fn alternating_forward(n: i32) -> u64 {
    let mut data = input(n);
    let mut calls = 0u64;
    heapify(&mut data, |_, _| { calls += 1; calls % 2 == 0 });
    encode(&data, calls)
}
pub fn ordered_forward(n: i32) -> u64 {
    let mut data = if n % 2 == 0 { vec![1, 2, 4, 3, 5] } else { vec![1] };
    let mut calls = 0u64;
    heapify(&mut data, |a, b| { calls += 1; a < b });
    encode(&data, calls)
}
fn effectful_param<T, S>(data: &mut [T], less_than: S, mark: &mut u64)
where S: FnMut(&T, &T) -> bool {
    let mut less_than = less_than;
    sift_down(data, 0, { *mark += 1; &mut less_than });
}
pub fn effectful_forward(n: i32) -> u64 {
    let mut data = input(n);
    let mut calls = 0u64;
    let mut mark = 0u64;
    effectful_param(&mut data, |a: &u64, b: &u64| { calls += 1; a < b }, &mut mark);
    encode(&data, calls + mark)
}
pub fn local_forward(n: i32) -> u64 {
    let mut data = input(n);
    let mut calls = 0u64;
    let mut local = |a: &u64, b: &u64| { calls += 1; a < b };
    heapify(&mut data, &mut local);
    encode(&data, calls)
}
'''


def installed():
    return shutil.which("rustup") and shutil.which("blood") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class FnMutReborrowForward(unittest.TestCase):
    def test_forwarded_state_order_early_return_and_negatives(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(SOURCE)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, source, port, "--verify", "--edges"],
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19"},
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            self.assertCountEqual(
                report["verified_symbols"],
                ["standard_forward", "alternating_forward", "ordered_forward"],
            )
            self.assertEqual(report["verified_samples"], 96)
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["heapify"]["todo"])
            self.assertIsNone(functions["sift_down"]["todo"])
            self.assertEqual(functions["effectful_param"]["todo"], "unsupported function callback")
            self.assertEqual(functions["effectful_forward"]["todo"], "blocked by effectful_param")
            self.assertEqual(functions["local_forward"]["todo"], "escaping closure")

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19"},
            )
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])

            (port / "direct_test.blood").write_text('''namespace baport

test "direct generic heapify preserves comparator state and order" {
    let data: Vec<u64> = [5, 1, 4]
    let log: Vec<u64> = []
    heapify<u64>(mut data, { (a: u64, b: u64) -> bool => { log.push(a * 100 + b)
        a < b } })
    assert data == [1, 5, 4]
    assert log == [401, 105]

    let alternating: Vec<u64> = [5, 1, 4, 3, 2]
    let calls: u64 = 0
    heapify<u64>(mut alternating, { (a: u64, b: u64) -> bool => { calls = calls + 1
        calls % 2 == 0 } })
    assert alternating == [3, 1, 4, 5, 2]
    assert calls == 6

    let ordered: Vec<u64> = [1, 2, 4, 3, 5]
    let ordered_calls: u64 = 0
    heapify<u64>(mut ordered, { (a: u64, b: u64) -> bool => { ordered_calls = ordered_calls + 1
        a < b } })
    assert ordered == [1, 2, 4, 3, 5]
    assert ordered_calls == 4

    let one: Vec<u64> = [4]
    let one_calls: u64 = 0
    heapify<u64>(mut one, { (a: u64, b: u64) -> bool => { one_calls = one_calls + 1
        a < b } })
    assert one == [4]
    assert one_calls == 0
}

test "direct generic sift_down early return" {
    let heap: Vec<u64> = [1, 2, 4, 3, 5]
    let calls: u64 = 0
    sift_down<u64>(mut heap, 0u64, { (a: u64, b: u64) -> bool => { calls = calls + 1
        a < b } })
    assert heap == [1, 2, 4, 3, 5]
    assert calls == 2
}
''')
            db = root / "native.db"
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", db, "direct_test.blood"],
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
            self.assertIn("executed=2 passed=2", native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()
