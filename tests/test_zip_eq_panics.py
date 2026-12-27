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
class ZipEqPanics(unittest.TestCase):
    def test_real_zip_eq_literal_begin_panic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "zip_eq.rs"
            source.write_text(r"""
use std::cmp;

pub type SizeHint = (usize, Option<usize>);
pub fn min_hint(a: SizeHint, b: SizeHint) -> SizeHint {
    let (a_lower, a_upper) = a;
    let (b_lower, b_upper) = b;
    let lower = cmp::min(a_lower, b_lower);
    let upper = match (a_upper, b_upper) {
        (Some(u1), Some(u2)) => Some(cmp::min(u1, u2)),
        _ => a_upper.or(b_upper),
    };
    (lower, upper)
}


#[derive(Copy, Clone)]
pub struct Counter {
    next: u64,
    end: u64,
}
impl Counter {
    pub fn new(start: u64, end: u64) -> Self {
        Counter { next: start, end }
    }
}
impl Iterator for Counter {
    type Item = u64;
    fn next(&mut self) -> Option<Self::Item> {
        if self.next < self.end {
            let value = self.next;
            self.next += 1;
            Some(value)
        } else {
            None
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = (self.end - self.next) as usize;
        (len, Some(len))
    }
}
impl DoubleEndedIterator for Counter {
    fn next_back(&mut self) -> Option<Self::Item> {
        if self.next < self.end {
            self.end -= 1;
            Some(self.end)
        } else {
            None
        }
    }
}

// ZipEq and its Iterator/DoubleEndedIterator bodies copied from itertools
// zip_eq_impl.rs. Only the size_hint import is adjusted to the local copy.
pub struct ZipEq<I, J> {
    a: I,
    b: J,
}

pub fn zip_eq<I, J>(i: I, j: J) -> ZipEq<I::IntoIter, J::IntoIter>
where
    I: IntoIterator,
    J: IntoIterator,
{
    ZipEq {
        a: i.into_iter(),
        b: j.into_iter(),
    }
}

impl<I, J> Iterator for ZipEq<I, J>
where
    I: Iterator,
    J: Iterator,
{
    type Item = (I::Item, J::Item);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match (self.a.next(), self.b.next()) {
            (None, None) => None,
            (Some(a), Some(b)) => Some((a, b)),
            (None, Some(_)) | (Some(_), None) => {
                panic!("itertools: .zip_eq() reached end of one iterator before the other")
            }
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        min_hint(self.a.size_hint(), self.b.size_hint())
    }
}

impl<I, J> DoubleEndedIterator for ZipEq<I, J>
where
    I: DoubleEndedIterator,
    J: DoubleEndedIterator,
{
    fn next_back(&mut self) -> Option<Self::Item> {
        match (self.a.next_back(), self.b.next_back()) {
            (None, None) => None,
            (Some(a), Some(b)) => Some((a, b)),
            (None, Some(_)) | (Some(_), None) => {
                panic!("itertools: .zip_eq() reached end of one iterator before the other")
            }
        }
    }
}

pub fn forward_probe(n: u64) -> u64 {
    let n = n % 1000;
    let mut zipped = zip_eq(Counter::new(n, n + 2), Counter::new(n + 10, n + 12));
    let first = zipped.next().unwrap();
    let second = zipped.next().unwrap();
    let end = zipped.next();
    first.0 * 10000 + first.1 * 100 + second.0 * 10 + second.1 + if end.is_none() { 1 } else { 0 }
}

pub fn back_probe(n: u64) -> u64 {
    let n = n % 1000;
    let mut zipped = zip_eq(Counter::new(n, n + 2), Counter::new(n + 10, n + 12));
    let last = zipped.next_back().unwrap();
    let first = zipped.next_back().unwrap();
    let end = zipped.next_back();
    first.0 * 10000 + first.1 * 100 + last.0 * 10 + last.1 + if end.is_none() { 1 } else { 0 }
}

pub fn mixed_probe(n: u64) -> u64 {
    let n = n % 1000;
    let mut zipped = zip_eq(Counter::new(n, n + 3), Counter::new(n + 10, n + 13));
    let first = zipped.next().unwrap();
    let last = zipped.next_back().unwrap();
    let middle = zipped.next().unwrap();
    first.1 * 10000 + middle.0 * 1000 + middle.1 * 100 + last.0 * 10 + last.1
}

pub fn hint_probe(n: u64) -> u64 {
    let n = n % 1000;
    let mut zipped = zip_eq(Counter::new(n, n + 3), Counter::new(n + 10, n + 13));
    let before = zipped.size_hint();
    zipped.next();
    let after = zipped.size_hint();
    before.0 as u64 * 1000 + before.1.unwrap() as u64 * 100 + after.0 as u64 * 10 + after.1.unwrap() as u64
}

fn mismatch_forward(n: u64) -> u64 {
    let mut zipped = zip_eq(Counter::new(n, n + 1), Counter::new(n, n + 2));
    zipped.next();
    if zipped.next().is_some() { 1 } else { 0 }
}

fn mismatch_back(n: u64) -> u64 {
    let mut zipped = zip_eq(Counter::new(n, n + 2), Counter::new(n, n + 1));
    zipped.next_back();
    if zipped.next_back().is_some() { 1 } else { 0 }
}

pub fn dynamic_payload(message: &'static str) -> u64 {
    panic!(message)
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port, "--verify", "--edition", "2018"], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "zip_eq", "ZipEq_I__J__next", "ZipEq_I__J__next_back", "ZipEq_I__J__size_hint",
                "forward_probe", "back_probe", "mixed_probe", "hint_probe",
            ]:
                self.assertIsNone(items[name]["todo"], name)
            for name in ["forward_probe", "back_probe", "mixed_probe", "hint_probe"]:
                self.assertIn(name, report["verified_symbols"])
            self.assertGreater(report["verified_samples"], 0)
            self.assertEqual(items["dynamic_payload"]["todo"], "call to std::rt::begin_panic")

            blood = (port / "port.blood").read_text()
            self.assertIn("assert false", blood)

            # The isolated Rust oracle uses the copied implementation directly
            # rather than std::zip; compile it together with the fixture.
            oracle = root / "oracle.rs"
            copied = source.read_text().replace('fn mismatch_forward', 'fn mismatch_forward')
            oracle.write_text(copied + """
fn main() {
    std::panic::set_hook(Box::new(|_| ()));
    let forward = std::panic::catch_unwind(|| mismatch_forward(1)).is_err();
    let backward = std::panic::catch_unwind(|| mismatch_back(1)).is_err();
    assert!(forward);
    assert!(backward);
}
""")
            subprocess.run(["rustc", "+{}".format(TOOLCHAIN), "--edition=2018", oracle, "-o", root / "oracle"], check=True)
            subprocess.run([root / "oracle"], check=True)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            (port / "forward_mismatch_test.blood").write_text("""namespace baport
test "zip eq forward mismatch panics" {
    assert mismatch_forward(0) == 1
}
""")
            forward = subprocess.run(
                ["blood", "--db", str(root / "forward-db"), "test", "--engine", "native"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertNotEqual(forward.returncode, 0)
            self.assertIn("blood trap", forward.stdout + forward.stderr)
            self.assertIn("failed=1", forward.stdout + forward.stderr)
            (port / "forward_mismatch_test.blood").unlink()

            (port / "back_mismatch_test.blood").write_text("""namespace baport
test "zip eq backward mismatch panics" {
    assert mismatch_back(0) == 1
}
""")
            backward = subprocess.run(
                ["blood", "--db", str(root / "backward-db"), "test", "--engine", "native"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertNotEqual(backward.returncode, 0)
            self.assertIn("blood trap", backward.stdout + backward.stderr)
            self.assertIn("failed=1", backward.stdout + backward.stderr)
            (port / "back_mismatch_test.blood").unlink()

            (port / "zip_eq_test.blood").write_text("""namespace baport
test "zip eq direct generic and state" {
    let z: ZipEq<Counter, Counter> = ZipEq<Counter, Counter> { a: Counter { next: 0, end: 2 }, b: Counter { next: 10, end: 12 } }
    let first: Option<(u64, u64)> = ZipEq_I__J__next<u64, Counter, u64, Counter>(mut z)
    assert first == Option<(u64, u64)>.Some((0, 10))
    let second: Option<(u64, u64)> = ZipEq_I__J__next<u64, Counter, u64, Counter>(mut z)
    assert second == Option<(u64, u64)>.Some((1, 11))
    let end: Option<(u64, u64)> = ZipEq_I__J__next<u64, Counter, u64, Counter>(mut z)
    assert end == Option<(u64, u64)>.None

    let back: ZipEq<Counter, Counter> = ZipEq<Counter, Counter> { a: Counter { next: 0, end: 2 }, b: Counter { next: 10, end: 12 } }
    let last: Option<(u64, u64)> = ZipEq_I__J__next_back<u64, Counter, u64, Counter>(mut back)
    assert last == Option<(u64, u64)>.Some((1, 11))
    let front: Option<(u64, u64)> = ZipEq_I__J__next_back<u64, Counter, u64, Counter>(mut back)
    assert front == Option<(u64, u64)>.Some((0, 10))

    let specialized: ZipEq<Counter, Counter> = ZipEq<Counter, Counter> { a: Counter { next: 0, end: 1 }, b: Counter { next: 10, end: 11 } }
    assert ZipEq_I__J__next__Counter_Counter(mut specialized) == Option<(u64, u64)>.Some((0, 10))
    assert zip_eq__Counter_Counter(Counter { next: 0, end: 1 }, Counter { next: 10, end: 11 }).a.next == 0
    assert forward_probe(0) == 1022
    assert back_probe(0) == 1022
    assert hint_probe(0) == 3322
}
""")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "blood-db"), "test", "--engine", "native"],
                cwd=port, capture_output=True, text=True, env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            output = runtime.stdout + runtime.stderr
            self.assertIn("executed=1", output)
            self.assertIn("passed=1", output)

if __name__ == "__main__":
    unittest.main()
