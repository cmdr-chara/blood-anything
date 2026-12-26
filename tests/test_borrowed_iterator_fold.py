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
class BorrowedIteratorFold(unittest.TestCase):
    def test_by_ref_fold_preserves_state_and_mutable_captures(self):
        source = r"""
pub struct Counter { seen: i32, end: i32 }
impl Counter { pub fn new(end: i32) -> Self { Self { seen: 0, end } } }
impl Iterator for Counter {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.seen >= self.end { None } else { self.seen += 1; Some(self.seen) }
    }
}
pub fn twice<F: FnMut(i32, i32) -> i32>(mut it: Counter, init: i32, mut f: F) -> i32 {
    let first = it.by_ref().fold(init, &mut f);
    (&mut it).fold(first, &mut f)
}
pub fn useit() -> i32 {
    let mut calls = 0;
    let out = twice(Counter::new(2), 0, |a,x| { calls += 1; a + x });
    calls * 100 + out
}
"""
        override_source = r"""
#![feature(try_trait_v2)]
use std::ops::Try;
pub struct Counter { seen: i32 }
impl Iterator for Counter {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.seen >= 3 { None } else { self.seen += 1; Some(self.seen) }
    }
    fn try_fold<B, F, R>(&mut self, init: B, mut f: F) -> R
    where F: FnMut(B, i32) -> R, R: Try<Output=B> {
        f(init, 100)
    }
}
pub struct OddByRef { seen: i32 }
impl Iterator for OddByRef {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.seen >= 3 { None } else { self.seen += 1; Some(self.seen) }
    }
    fn by_ref(&mut self) -> &mut Self where Self: Sized {
        self.seen += 100;
        self
    }
}
pub struct Holder { it: OddByRef }
pub fn custom_try_fold_case() -> i32 {
    let mut it = Counter { seen: 0 };
    it.by_ref().fold(0, |a,x| a+x)
}
pub fn vec_case() -> i32 {
    let mut it = vec![1,2,3].into_iter();
    it.by_ref().fold(0, |a,x| a+x)
}
pub fn overridden_by_ref_case() -> i32 {
    let mut it = OddByRef { seen: 0 };
    it.by_ref().fold(0, |a,x| a+x)
}
pub fn field_receiver_case() -> i32 {
    let mut holder = Holder { it: OddByRef { seen: 0 } };
    holder.it.by_ref().fold(0, |a,x| a+x)
}
"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            input_rs = root / "input.rs"
            input_rs.write_text(source)
            oracle = root / "oracle.rs"
            oracle.write_text('include!("input.rs");\nfn main() { println!("{}", useit()); }\n')
            binary = root / "oracle"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", oracle, "-o", binary], check=True, capture_output=True)
            self.assertEqual(subprocess.check_output([binary], text=True).strip(), "203")

            port = root / "port"
            translated = subprocess.run([*CLI, input_rs, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            self.assertIsNone(todos["twice"])
            self.assertIsNone(todos["useit"])
            with (port / "port.blood").open("a") as output:
                output.write(r"""
test "borrowed iterator fold" {
    assert useit() == 203
    assert twice(Counter_new(2), 0, { (a: i32, x: i32) -> i32 => (a + x) }) == 3
}
""")
            env = {
                **os.environ,
                "BLOOD_CC": "/usr/bin/clang-19",
                "BLOOD_NO_VERDICT_CACHE": "1",
            }
            tested = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "store"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(tested.returncode, 0, tested.stdout + tested.stderr)
            self.assertIn("executed=1 passed=1", tested.stdout)

            negative_rs = root / "negative.rs"
            negative_rs.write_text(override_source)
            negative_port = root / "negative-port"
            translated = subprocess.run([*CLI, negative_rs, negative_port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((negative_port / "translation.json").read_text())
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            self.assertEqual(todos["custom_try_fold_case"], "borrowed iterator try_fold override")
            self.assertEqual(todos["vec_case"], "borrowed iterator try_fold override")
            self.assertEqual(todos["overridden_by_ref_case"], "borrowed iterator by_ref override")
            self.assertIsNotNone(todos["field_receiver_case"])


if __name__ == "__main__":
    unittest.main()
