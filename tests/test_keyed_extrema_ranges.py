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


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class KeyedExtremaAndInclusiveRanges(unittest.TestCase):
    def test_keyed_extrema_and_ranges_differentially(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "keyed.rs"
            source.write_text(r"""
fn max_key(xs: &[u64]) -> u64 {
    xs.iter().enumerate().max_by_key(|&(_, &value)| value).map(|(idx, _)| idx as u64).unwrap_or(99)
}
pub fn min_generic<T: Ord + Copy>(xs: &[T]) -> Option<T> {
    xs.iter().enumerate().min_by_key(|&(_, x)| *x).map(|(_, &x)| x)
}
fn count_effects(xs: &[u64]) -> u64 {
    let mut events = 0u64;
    let out = xs.iter().enumerate().max_by_key(|&(_, x)| {
        events = events.wrapping_mul(10).wrapping_add(*x);
        *x
    }).map(|(_, &x)| x).unwrap_or(0);
    events.wrapping_mul(100).wrapping_add(out)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ReverseKey(u64);
impl PartialOrd for ReverseKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for ReverseKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other.0.cmp(&self.0)
    }
}
fn reverse_key(xs: &[u64]) -> u64 {
    xs.iter().enumerate().max_by_key(|&(_, &value)| ReverseKey(value)).map(|(idx, _)| idx as u64).unwrap_or(99)
}
fn reverse_key_effects(xs: &[u64]) -> u64 {
    let mut events = 0u64;
    let out = xs.iter().enumerate().max_by_key(|&(_, value)| {
        events = events.wrapping_mul(10).wrapping_add(*value);
        ReverseKey(*value)
    }).map(|(_, &x)| x).unwrap_or(0);
    events.wrapping_mul(100).wrapping_add(out)
}
fn compare_reverse(xs: &[u64]) -> u64 {
    let mut events = 0u64;
    xs.iter().max_by(|a, b| {
        events = events.wrapping_mul(10).wrapping_add(**a);
        events = events.wrapping_mul(10).wrapping_add(**b);
        ReverseKey(**a).cmp(&ReverseKey(**b))
    }).copied().unwrap_or(0).wrapping_mul(1000).wrapping_add(events)
}
fn compare_effects(xs: &[u64]) -> u64 {
    let mut events = 0u64;
    let max = xs.iter().max_by(|a, b| {
        events = events * 10 + **a;
        events = events * 10 + **b;
        (**a).cmp(*b)
    }).copied().unwrap_or(0);
    events = events * 10 + max;
    let min = xs.iter().min_by(|a, b| {
        events = events * 10 + **a;
        events = events * 10 + **b;
        (**a).cmp(*b)
    }).copied().unwrap_or(0);
    events * 10 + min
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct TieKey { group: u64, position: u64 }
impl PartialOrd for TieKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
    fn lt(&self, other: &Self) -> bool {
        // Deliberately use the positions rather than the equality group.
        // The selected item therefore records the exact ordered pair passed
        // to this override even when all keys compare as a tie by group.
        self.position < other.position
    }
}
impl Ord for TieKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.group.cmp(&other.group)
    }
    fn min(self, _other: Self) -> Self { panic!("Ord::min is not the iterator comparison") }
    fn max(self, _other: Self) -> Self { panic!("Ord::max is not the iterator comparison") }
}
fn tie_trace(xs: &[u64], maximum: bool) -> u64 {
    let mut projections = 0u64;
    let selected = if maximum {
        xs.iter().enumerate().max_by_key(|&(position, _)| {
            projections += 1;
            TieKey { group: 7, position: position as u64 }
        }).map(|(position, _)| position as u64).unwrap_or(0)
    } else {
        xs.iter().enumerate().min_by_key(|&(position, _)| {
            projections += 1;
            TieKey { group: 7, position: position as u64 }
        }).map(|(position, _)| position as u64).unwrap_or(0)
    };
    selected.wrapping_mul(100).wrapping_add(projections)
}
fn empty_projection_trace(xs: &[u64]) -> u64 {
    let mut projections = 0u64;
    let selected = xs.iter().enumerate().max_by_key(|&(_, value)| {
        projections += 1;
        *value
    }).map(|(_, &value)| value).unwrap_or(7);
    selected.wrapping_mul(10).wrapping_add(projections)
}
fn inclusive(xs: &[u64], start: usize, end: usize) -> u64 {
    xs[start..=end].iter().sum::<u64>() + 100
}
fn inclusive_empty(xs: &[u64], start: usize) -> u64 {
    xs[start..=(start - 1)].len() as u64 + 100
}
fn range_effects(xs: &[u64]) -> u64 {
    let mut events = 0u64;
    let len = xs[{
        events = events * 10 + 2;
        1usize
    }..={
        events = events * 10 + 3;
        2usize
    }].len() as u64;
    events * 10 + len
}
pub fn max_probe(n: i32) -> i32 {
    let xs = [n as u64, (n as u64).wrapping_add(2), (n as u64).wrapping_add(2), 1];
    max_key(&xs) as i32
}
pub fn generic_probe(n: i32) -> i32 {
    let xs = [(n as u64).wrapping_add(5), 2, 9, 2];
    min_generic(&xs).unwrap_or(0) as i32
}
pub fn effect_probe(n: i32) -> i32 {
    let xs = [n as u64 % 7, 2, 5, 5, 1];
    count_effects(&xs) as i32
}
pub fn empty_probe(n: i32) -> i32 {
    let xs: [u64; 0] = [];
    (max_key(&xs).wrapping_add(n as u64)) as i32
}

pub fn reverse_probe(n: i32) -> i32 {
    let xs = [4u64, (n as u64 % 2) + 1, 2, 2, 5];
    reverse_key(&xs) as i32
}
pub fn reverse_effect_probe(n: i32) -> i32 {
    let xs = [n as u64 % 7, 2, 5, 5, 1];
    reverse_key_effects(&xs) as i32
}
pub fn compare_reverse_probe(n: i32) -> i32 {
    let xs = [3u64, 1, (n as u64 % 2) + 2, 2];
    compare_reverse(&xs) as i32
}
pub fn compare_probe(n: i32) -> i32 {
    let xs = [3u64, 1, (n as u64 % 2) + 2, 2];
    compare_effects(&xs) as i32
}
pub fn tie_max_probe(n: i32) -> i32 {
    let xs = [1u64 + (n as u64 % 2), 2, 3];
    tie_trace(&xs, true) as i32
}
pub fn tie_min_probe(n: i32) -> i32 {
    let xs = [1u64 + (n as u64 % 2), 2, 3];
    tie_trace(&xs, false) as i32
}
pub fn empty_effect_probe(n: i32) -> i32 {
    let xs: [u64; 0] = [];
    (empty_projection_trace(&xs) + (n as u64 % 2)) as i32
}
pub fn inclusive_probe(n: i32) -> i32 {
    let xs = [1u64, 2, 3, 4];
    let start = (n as usize) % 3;
    inclusive(&xs, start, start + 1) as i32
}
pub fn inclusive_empty_probe(n: i32) -> i32 {
    let xs = [1u64, 2, 3, 4];
    inclusive_empty(&xs, ((n as usize) % 3) + 1) as i32
}
pub fn range_effect_probe(n: i32) -> i32 {
    let xs = [1u64, 2, 3, 4];
    (range_effects(&xs) + (n as u64 % 2)) as i32
}
""")
            port = root / "port"
            subprocess.run(
                [*CLI, source, port, "--verify", "--edges"],
                check=True,
            )
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["blocked"], 0)
            self.assertCountEqual(
                report["verified_symbols"],
                [
                    "max_probe", "generic_probe", "effect_probe", "empty_probe",
                    "compare_probe", "reverse_probe", "reverse_effect_probe", "compare_reverse_probe",
                    "inclusive_probe", "inclusive_empty_probe", "range_effect_probe",
                    "tie_max_probe", "tie_min_probe", "empty_effect_probe",
                ],
            )
            self.assertGreaterEqual(report["verified_samples"], 200)
            with (port / "port.blood").open("a") as output:
                output.write(r'''
test "direct generic keyed minimum" {
    assert min_generic<u64>([5u64, 2u64, 9u64, 2u64]) == Option<u64>.Some(2u64)
    assert min_generic<u64>([]) == Option<u64>.None
}
''')
            result = subprocess.run(
                [
                    "blood", "test", "--engine", "native", "--db", root / "direct-db",
                ],
                cwd=port,
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19", "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1", result.stdout + result.stderr)


    def test_noncopy_custom_key_remains_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "noncopy.rs"
            source.write_text(r"""
struct HeavyKey(u64);
impl PartialEq for HeavyKey {
    fn eq(&self, other: &Self) -> bool { self.0 == other.0 }
}
impl Eq for HeavyKey {}
impl PartialOrd for HeavyKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> { Some(self.cmp(other)) }
}
impl Ord for HeavyKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering { self.0.cmp(&other.0) }
}
fn heavy(xs: &[u64]) -> u64 {
    xs.iter().max_by_key(|&&value| HeavyKey(value)).copied().unwrap_or(0)
}
pub fn probe(n: i32) -> i32 {
    heavy(&[n as u64, 2]) as i32
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(functions["heavy"]["todo"], "iterator key")
            self.assertEqual(functions["probe"]["todo"], "blocked by heavy")

    def test_override_and_inclusive_range_traps(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "override.rs"
            source.write_text(r"""
pub struct OverrideKey { seen: u64 }
impl OverrideKey { pub fn new() -> Self { Self { seen: 0 } } }
impl Iterator for OverrideKey {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.seen >= 2 { None } else { self.seen += 1; Some(self.seen) }
    }
    fn max_by_key<B: Ord, F>(self, _f: F) -> Option<Self::Item>
    where F: FnMut(&Self::Item) -> B {
        Some(42)
    }
}
pub fn override_case() -> i32 {
    OverrideKey::new().max_by_key(|x| *x).unwrap_or(0) as i32
}
pub fn end_out_of_bounds(xs: &[u64]) -> u64 {
    xs[0..=3].len() as u64
}
pub fn inverted_range(xs: &[u64]) -> u64 {
    xs[3..=1].len() as u64
}
pub fn boundary_empty(xs: &[u64]) -> u64 {
    xs[3..=2].len() as u64
}
""")
            port = root / "port"
            subprocess.run(
                [*CLI, source, port, "--verify", "--edges"],
                check=True,
            )
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["blocked"], 0)
            self.assertEqual(report["verified_symbols"], ["override_case"])
            self.assertEqual(report["verified_samples"], 32)

            rust_negative = root / "negative.rs"
            rust_negative.write_text(r"""
include!(concat!(env!("OVERRIDE_SOURCE")));
fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("end") => { let xs=[1u64,2,3]; let _ = end_out_of_bounds(&xs); }
        Some("inverted") => { let xs=[1u64,2,3]; let _ = inverted_range(&xs); }
        _ => { let xs=[1u64,2,3]; let _ = boundary_empty(&xs); }
    }
}
""")
            # The include macro cannot use an arbitrary environment variable in a
            # standalone rustc invocation; substitute the path textually instead.
            rust_negative.write_text(
                rust_negative.read_text().replace(
                    'include!(concat!(env!("OVERRIDE_SOURCE")));',
                    f'include!("{source}");',
                )
            )
            negative_binary = root / "negative-rust"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", rust_negative, "-o", negative_binary],
                check=True,
                capture_output=True,
            )
            for mode, function in [("end", "end_out_of_bounds"), ("inverted", "inverted_range")]:
                rust = subprocess.run([negative_binary, mode], capture_output=True)
                self.assertNotEqual(rust.returncode, 0, f"Rust accepted {mode}")
                negative = port / f"negative_{mode}.blood"
                negative.write_text(
                    f'test "negative {mode}" {{ let ignored = baport.{function}([1u64, 2u64, 3u64]) }}\n'
                )
                result = subprocess.run(
                    [
                        "blood", "test", "--engine", "native", "--db", root / f"negative-{mode}-db", negative,
                    ],
                    cwd=port,
                    capture_output=True,
                    text=True,
                    env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19", "BLOOD_NO_VERDICT_CACHE": "1"},
                )
                self.assertNotEqual(result.returncode, 0, f"Blood accepted {mode}: {result.stdout}{result.stderr}")
                self.assertIn("blood trap", result.stdout + result.stderr)

            positive = port / "positive_boundary.blood"
            positive.write_text(
                'test "inclusive boundary empty" { assert baport.boundary_empty([1u64, 2u64, 3u64]) == 0 }\n'
            )
            result = subprocess.run(
                [
                    "blood", "test", "--engine", "native", "--db", root / "positive-db", positive,
                ],
                cwd=port,
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19", "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1", result.stdout + result.stderr)

    def test_lt_cmp_order_and_ord_min_max_overrides(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "ordering_dispatch.rs"
            source.write_text(r"""
#[derive(Clone, Copy, PartialEq, Eq)]
struct CmpKey(u64);
impl PartialOrd for CmpKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for CmpKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        if self.0 == 7 && other.0 == 3 {
            panic!("cmp new-before-best")
        }
        self.0.cmp(&other.0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct LtKey(u64);
impl PartialOrd for LtKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
    fn lt(&self, other: &Self) -> bool {
        if self.0 == 7 && other.0 == 3 {
            panic!("lt new-before-best")
        }
        self.0 < other.0
    }
}
impl Ord for LtKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.cmp(&other.0)
    }
    fn min(self, _other: Self) -> Self {
        panic!("Ord::min is not the iterator comparison")
    }
    fn max(self, _other: Self) -> Self {
        panic!("Ord::max is not the iterator comparison")
    }
}

fn cmp_key(xs: &[u64]) -> u64 {
    xs.iter().max_by_key(|&&value| CmpKey(value)).copied().unwrap_or(0)
}
fn lt_key_max(xs: &[u64]) -> u64 {
    xs.iter().max_by_key(|&&value| LtKey(value)).copied().unwrap_or(0)
}
fn lt_key_min(xs: &[u64]) -> u64 {
    xs.iter().min_by_key(|&&value| LtKey(value)).copied().unwrap_or(0)
}
fn cmp_panic_case() -> u64 {
    cmp_key(&[3, 7])
}
fn lt_panic_case() -> u64 {
    lt_key_max(&[3, 7])
}
pub fn cmp_positive(n: i32) -> i32 {
    cmp_key(&[7, 3]) as i32 + n % 2
}
pub fn lt_positive(n: i32) -> i32 {
    (lt_key_max(&[7, 3]) * 10 + lt_key_min(&[7, 3])) as i32 + n % 2
}
pub fn tie_probe(n: i32) -> i32 {
    let high = 2 + (n as u64 % 2);
    let xs = [1, high, high, 1];
    let max_index = xs.iter().enumerate().max_by_key(|&(_, &value)| LtKey(value)).map(|(index, _)| index as u64).unwrap_or(9);
    let min_index = xs.iter().enumerate().min_by_key(|&(_, &value)| LtKey(value)).map(|(index, _)| index as u64).unwrap_or(9);
    (max_index * 10 + min_index) as i32
}
""")
            port = root / "port"
            subprocess.run(
                [*CLI, source, port, "--verify", "--edges"],
                check=True,
                env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19"},
            )
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["blocked"], 0)
            self.assertCountEqual(report["verified_symbols"], ["cmp_positive", "lt_positive", "tie_probe"])
            self.assertEqual(report["verified_samples"], 96)

            rust_negative = root / "negative.rs"
            rust_negative.write_text(
                f'''include!("{source}");
fn main() {{
    match std::env::args().nth(1).as_deref() {{
        Some("cmp") => {{ let _ = cmp_panic_case(); }}
        _ => {{ let _ = lt_panic_case(); }}
    }}
}}
'''
            )
            negative_binary = root / "negative-rust"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", rust_negative, "-o", negative_binary],
                check=True,
                capture_output=True,
            )
            with (port / "port.blood").open("a") as output:
                output.write(r'''
test "cmp ordering panic" { let ignored = cmp_panic_case() }
test "lt ordering panic" { let ignored = lt_panic_case() }
''')
            for mode in ["cmp", "lt"]:
                rust = subprocess.run([negative_binary, mode], capture_output=True)
                self.assertNotEqual(rust.returncode, 0, f"Rust accepted {mode}")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "ordering-db"],
                cwd=port,
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19", "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
            output = result.stdout + result.stderr
            self.assertIn("blood trap", output)
            self.assertIn("cmp_panic_case", output)
            self.assertIn("lt_panic_case", output)
