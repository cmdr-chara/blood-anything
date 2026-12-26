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
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]
SKILL = ROOT / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


SOURCE = r'''
#![feature(try_trait_v2)]
use std::ops::{ControlFlow, Try};

pub struct E(pub u32);
pub struct Acc(pub u32);
pub struct Stream { next: u32, stop: u32 }
impl Stream {
    pub fn new(start: u32, stop: u32) -> Stream { Stream { next: start, stop } }
}
impl Iterator for Stream {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.next > self.stop { return None }
        let out = self.next;
        self.next += 1;
        Some(out)
    }
}

pub struct OverrideStream { next: u32, stop: u32 }
impl OverrideStream {
    pub fn new(start: u32, stop: u32) -> OverrideStream { OverrideStream { next: start, stop } }
}
impl Iterator for OverrideStream {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.next > self.stop { return None }
        let out = self.next;
        self.next += 1;
        Some(out)
    }
    fn try_fold<B, F, R>(&mut self, init: B, mut f: F) -> R
    where
        F: FnMut(B, Self::Item) -> R,
        R: Try<Output = B>,
    {
        f(init, 100)
    }
}

pub fn try_sum<I: Iterator<Item = u32>>(mut it: I) -> (u32, Option<u32>, u32) {
    let mut calls = 0u32;
    let r = it.try_fold(0u32, |acc, x| {
        calls += 1;
        if x == 9 { Err(E(acc)) } else { Ok(acc.wrapping_add(x)) }
    });
    let first = match r { Ok(v) => v, Err(e) => e.0 };
    (first, it.next(), calls)
}
pub fn try_acc<I: Iterator<Item = u32>>(mut it: I) -> (u32, Option<u32>) {
    let r = it.try_fold(Acc(0), |acc, x| {
        if x == 9 { Err(E(acc.0)) } else { Ok(Acc(acc.0.wrapping_add(x))) }
    });
    let first = match r { Ok(v) => v.0, Err(e) => e.0 };
    (first, it.next())
}
pub fn try_option<I: Iterator<Item = u32>>(mut it: I) -> (u32, Option<u32>, u32) {
    let mut calls = 0u32;
    let r = it.try_fold(0u32, |acc, x| {
        calls += 1;
        if x == 3 { None } else { Some(acc.wrapping_add(x)) }
    });
    let first = r.unwrap_or(99);
    (first, it.next(), calls)
}
pub fn try_option_acc<I: Iterator<Item = u32>>(mut it: I) -> (u32, Option<u32>) {
    let r = it.try_fold(Acc(0), |acc, x| {
        if x == 3 { None } else { Some(Acc(acc.0.wrapping_add(x))) }
    });
    let first = match r { Some(v) => v.0, None => 99 };
    (first, it.next())
}
pub fn option_error() -> (u32, Option<u32>, u32) { try_option(Stream::new(1, 10)) }
pub fn option_ok() -> (u32, Option<u32>, u32) { try_option(Stream::new(4, 5)) }
pub fn option_acc_error() -> (u32, Option<u32>) { try_option_acc(Stream::new(1, 10)) }
pub fn option_acc_ok() -> (u32, Option<u32>) { try_option_acc(Stream::new(4, 5)) }
pub fn try_cf<I: Iterator<Item = u32>>(mut it: I) -> (u32, Option<u32>, u32) {
    let mut calls = 0u32;
    let r = it.try_fold(0u32, |acc, x| {
        calls += 1;
        if x == 3 { ControlFlow::Break(acc) } else { ControlFlow::Continue(acc.wrapping_add(x)) }
    });
    let first = match r {
        ControlFlow::Continue(v) => v,
        ControlFlow::Break(v) => v,
    };
    (first, it.next(), calls)
}
pub fn cf_break() -> (u32, Option<u32>, u32) { try_cf(Stream::new(1, 10)) }
pub fn cf_ok() -> (u32, Option<u32>, u32) { try_cf(Stream::new(4, 5)) }
pub fn acc_error() -> (u32, Option<u32>) { try_acc(Stream::new(1, 10)) }
pub fn acc_ok() -> (u32, Option<u32>) { try_acc(Stream::new(1, 3)) }
pub fn stream_error() -> (u32, Option<u32>, u32) { try_sum(Stream::new(1, 10)) }
pub fn stream_ok() -> (u32, Option<u32>, u32) { try_sum(Stream::new(1, 3)) }
pub fn stream_first_error() -> (u32, Option<u32>, u32) { try_sum(Stream::new(9, 10)) }
pub fn range_error() -> (u32, Option<u32>, u32) { try_sum(8..11) }
pub fn override_case() -> (u32, Option<u32>, u32) { try_sum(OverrideStream::new(1, 3)) }
'''

ORACLE_MAIN = r'''
fn main() {
    println!("{:?}", stream_error());
    println!("{:?}", stream_ok());
    println!("{:?}", stream_first_error());
    println!("{:?}", try_sum(Stream::new(1, 10)));
    println!("{:?}", try_sum(Stream::new(1, 3)));
    println!("{:?}", try_sum(Stream::new(9, 10)));
    println!("{:?}", override_case());
    println!("{:?}", range_error());
    println!("{:?}", acc_error());
    println!("{:?}", acc_ok());
    println!("{:?}", try_acc(Stream::new(1, 10)));
    println!("{:?}", option_error());
    println!("{:?}", option_ok());
    println!("{:?}", try_option(Stream::new(1, 10)));
    println!("{:?}", try_option(Stream::new(4, 5)));
    println!("{:?}", option_acc_error());
    println!("{:?}", option_acc_ok());
    println!("{:?}", try_option_acc(Stream::new(1, 10)));
    println!("{:?}", try_option_acc(Stream::new(4, 5)));
    println!("{:?}", cf_break());
    println!("{:?}", cf_ok());
    println!("{:?}", try_cf(Stream::new(1, 10)));
    println!("{:?}", try_cf(Stream::new(4, 5)));
}
'''

EXPECTED_ORACLE = [
    "(36, Some(10), 9)",
    "(6, None, 3)",
    "(0, Some(10), 1)",
    "(36, Some(10), 9)",
    "(6, None, 3)",
    "(0, Some(10), 1)",
    "(100, Some(1), 1)",
    "(8, Some(10), 2)",
    "(36, Some(10))",
    "(6, None)",
    "(36, Some(10))",
    "(99, Some(4), 3)",
    "(9, None, 2)",
    "(99, Some(4), 3)",
    "(9, None, 2)",
    "(99, Some(4))",
    "(9, None)",
    "(99, Some(4))",
    "(9, None)",
    "(3, Some(4), 3)",
    "(9, None, 2)",
    "(3, Some(4), 3)",
    "(9, None, 2)",
]


@unittest.skipUnless(installed(), "rustup toolchain or blood missing")
class TypedIteratorTryFold(unittest.TestCase):
    def test_default_try_fold_reuses_receiver_after_error(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "try_fold.rs"
            source.write_text(SOURCE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE_MAIN)
            oracle = root / "oracle"
            subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition", "2024", oracle_source, "-o", oracle],
                check=True,
                capture_output=True,
                text=True,
            )
            oracle_run = subprocess.run(
                [oracle], check=True, capture_output=True, text=True
            )
            self.assertEqual(oracle_run.stdout.splitlines(), EXPECTED_ORACLE)

            port = root / "port"
            translated = subprocess.run(
                [*CLI, source, port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for name in [
                "Stream::new",
                "<Stream as std::iter::Iterator>::next",
                "try_sum",
                "stream_error",
                "stream_ok",
                "stream_first_error",
                "try_acc",
                "acc_error",
                "acc_ok",
                "try_option",
                "try_option_acc",
                "option_error",
                "option_ok",
                "option_acc_error",
                "option_acc_ok",
                "try_cf",
                "cf_break",
                "cf_ok",
            ]:
                self.assertIsNone(functions[name]["todo"], name)
            self.assertEqual(
                functions["range_error"]["todo"], "range Iterator operation witness"
            )
            self.assertEqual(
                functions["override_case"]["todo"], "iterator try_fold witness"
            )

            blood = (port / "port.blood").read_text()
            self.assertIn("impl BaTrait_std_iter_Iterator<u32> for Stream", blood)
            self.assertNotIn("impl BaTrait_std_iter_Iterator<u32> for OverrideStream", blood)
            with (port / "port.blood").open("a") as output:
                output.write(r'''
test "try_fold receiver reuse after error" {
    assert stream_error() == (36, .Some(10), 9)
    assert stream_ok() == (6, .None, 3)
    assert stream_first_error() == (0, .Some(10), 1)
    assert try_sum<Stream>(move Stream_new(1, 10)) == (36, .Some(10), 9)
    assert try_sum<Stream>(move Stream_new(1, 3)) == (6, .None, 3)
    assert try_sum<Stream>(move Stream_new(9, 10)) == (0, .Some(10), 1)
    assert acc_error() == (36, .Some(10))
    assert acc_ok() == (6, .None)
    assert try_acc<Stream>(move Stream_new(1, 10)) == (36, .Some(10))
    assert try_acc<Stream>(move Stream_new(1, 3)) == (6, .None)
    assert option_error() == (99, .Some(4), 3)
    assert option_ok() == (9, .None, 2)
    assert try_option<Stream>(move Stream_new(1, 10)) == (99, .Some(4), 3)
    assert try_option<Stream>(move Stream_new(4, 5)) == (9, .None, 2)
    assert option_acc_error() == (99, .Some(4))
    assert option_acc_ok() == (9, .None)
    assert try_option_acc<Stream>(move Stream_new(1, 10)) == (99, .Some(4))
    assert try_option_acc<Stream>(move Stream_new(4, 5)) == (9, .None)
    assert cf_break() == (3, .Some(4), 3)
    assert cf_ok() == (9, .None, 2)
    assert try_cf<Stream>(move Stream_new(1, 10)) == (3, .Some(4), 3)
    assert try_cf<Stream>(move Stream_new(4, 5)) == (9, .None, 2)
}
''')

            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-store"],
                cwd=port,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            checked = json.loads(check.stdout)
            self.assertTrue(checked["ok"])
            self.assertEqual(checked["diagnostics"], [])

            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-store"],
                cwd=port,
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("executed=1 passed=1", run.stdout + run.stderr)


if __name__ == "__main__":
    unittest.main()
