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
class TypedCustomIterators(unittest.TestCase):
    def test_local_iterator_loops_and_direct_impl_calls_differentially(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "custom.rs"
            source.write_text(r"""
#[derive(Clone, Copy)]
pub struct Counter { pub left: usize, pub value: u64, pub tick: u64 }
impl Counter {
    pub fn new(left: usize) -> Self { Self { left, value: 10, tick: 0 } }
}
impl Iterator for Counter {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        self.tick += 1;
        if self.left == 0 {
            None
        } else {
            self.left -= 1;
            self.value += 2;
            Some(self.value)
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
    fn count(mut self) -> usize {
        let mut count = 0;
        while self.next().is_some() { count += 1; }
        count
    }
}
pub fn consume_sum(it: Counter) -> u64 {
    let mut sum = 0;
    for x in it { sum += x; }
    sum
}
pub fn control_flow(it: Counter) -> u64 {
    let mut sum = 0;
    for x in it {
        if x == 14 { continue; }
        if x == 18 { break; }
        sum += x;
    }
    sum
}
pub fn early_return(it: Counter) -> u64 {
    for x in it {
        if x == 14 { return 99; }
    }
    7
}
pub fn copy_reuse(it: Counter) -> u64 {
    let mut sum = 0;
    for x in it { sum += x; }
    sum + it.left as u64 + it.tick
}
pub fn fail_inside(it: Counter) -> Result<u64, &'static str> {
    for x in it {
        if x == 14 { return Err("hit"); }
    }
    Ok(5)
}
pub fn manual_next(it: Counter) -> u64 {
    let mut it = it;
    match it.next() {
        Some(x) => x + it.tick as u64,
        None => 0,
    }
}
pub fn direct_count(it: Counter) -> u64 { it.count() as u64 }
pub fn direct_size_hint(it: Counter) -> u64 {
    let (low, high) = it.size_hint();
    low as u64 + high.unwrap_or(1000) as u64
}
pub fn consume_sum_n(left: u64) -> u64 { consume_sum(Counter::new((left % 5) as usize)) }
pub fn control_flow_n(left: u64) -> u64 { control_flow(Counter::new((left % 5) as usize)) }
pub fn early_return_n(left: u64) -> u64 { early_return(Counter::new((left % 5) as usize)) }
pub fn copy_reuse_n(left: u64) -> u64 { copy_reuse(Counter::new((left % 5) as usize)) }
pub fn fail_inside_n(left: u64) -> u64 {
    match fail_inside(Counter::new((left % 5) as usize)) {
        Ok(value) => value,
        Err(_) => 77,
    }
}
pub fn manual_next_n(left: u64) -> u64 { manual_next(Counter::new((left % 5) as usize)) }
pub fn direct_count_n(left: u64) -> u64 { direct_count(Counter::new((left % 5) as usize)) }
pub fn direct_size_hint_n(left: u64) -> u64 { direct_size_hint(Counter::new((left % 5) as usize)) }

pub struct PairCounter { pub left: usize }
impl Iterator for PairCounter {
    type Item = (u64, u64);
    fn next(&mut self) -> Option<(u64, u64)> {
        if self.left == 0 {
            None
        } else {
            self.left -= 1;
            Some((self.left as u64 + 10, self.left as u64 + 20))
        }
    }
}
pub fn pair_loop_n(left: u64) -> u64 {
    let mut sum = 0;
    for (a, b) in (PairCounter { left: (left % 5) as usize }) { sum += a + b; }
    sum
}

pub struct Payload(pub u64);
pub struct PayloadCounter { pub left: usize }
impl Iterator for PayloadCounter {
    type Item = Payload;
    fn next(&mut self) -> Option<Payload> {
        if self.left == 0 {
            None
        } else {
            self.left -= 1;
            Some(Payload(self.left as u64 + 30))
        }
    }
}
pub fn payload_loop_n(left: u64) -> u64 {
    let mut sum = 0;
    for payload in (PayloadCounter { left: (left % 5) as usize }) { sum += payload.0; }
    sum
}

pub struct DefaultCounter { pub left: usize }
impl Iterator for DefaultCounter {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.left == 0 { None } else { self.left -= 1; Some(self.left as u64) }
    }
}
pub fn default_count_n(left: u64) -> u64 {
    DefaultCounter { left: (left % 5) as usize }.count() as u64
}
pub fn borrowed_loop_n(left: u64) -> u64 {
    let mut it = Counter::new((left % 5) as usize);
    let mut sum = 0;
    for x in &mut it { sum += x; }
    sum
}
""")
            port = root / "port"
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "40"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            positive = [
                "consume_sum_n",
                "control_flow_n",
                "early_return_n",
                "copy_reuse_n",
                "fail_inside_n",
                "manual_next_n",
                "direct_count_n",
                "direct_size_hint_n",
                "pair_loop_n",
                "payload_loop_n",
            ]
            for name in positive:
                self.assertIsNone(functions[name]["todo"], name)
            self.assertCountEqual(report["verified_symbols"], positive)
            self.assertEqual(report["verified_samples"], 40 * len(positive))
            self.assertEqual(functions["default_count_n"]["todo"], "iterator source DefaultCounter")
            self.assertTrue(functions["borrowed_loop_n"]["todo"])
            check = subprocess.run(
                ["blood", "check"], cwd=port, capture_output=True, text=True
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)


if __name__ == "__main__":
    unittest.main()
