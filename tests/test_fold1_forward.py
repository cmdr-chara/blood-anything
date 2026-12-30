import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from tests.fold_witness import folded, replayed, streamed

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = "nightly-2026-10-01"
BLOOD = shutil.which("blood")
CHECKOUT = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", Path(__file__).resolve().parents[2] / "clones/itertools"))

SOURCE = r'''
pub trait T: Iterator {
    fn fold1<F>(mut self, f: F) -> Option<Self::Item>
    where F: FnMut(Self::Item, Self::Item) -> Self::Item, Self: Sized {
        self.next().map(move |x| self.fold(x, f))
    }
}
pub struct Wheel { next: u64, end: u64 }
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else { let out = self.next; self.next += 1; Some(out) }
    }
    fn fold<B, F2>(self, init: B, mut f: F2) -> B where F2: FnMut(B, u64) -> B {
        if self.next >= self.end { init } else { f(init, self.next * 10) }
    }
}
impl T for Wheel {}
pub struct Base { next: u64, end: u64 }
impl Iterator for Base {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else { let out = self.next; self.next += 1; Some(out) }
    }
}
impl T for Base {}
pub fn caller_wheel() -> u64 {
    Wheel { next: 2, end: 5 }.fold1(|a, b| a * 10 + b).unwrap_or(0)
}
pub fn caller_base() -> u64 {
    Base { next: 2, end: 5 }.fold1(|a, b| a * 10 + b).unwrap_or(0)
}
'''

NEGATIVE = r'''
pub trait T: Iterator {
    fn moved<F>(mut self, mut f: F) -> Option<Self::Item>
    where F: FnMut(Self::Item, Self::Item) -> Self::Item, Self: Sized {
        self.next().map(move |x| self.fold(x, f))
    }
}

pub trait T2: Iterator {
    fn copy_bad<F>(mut self, f: F) -> Option<Self::Item>
    where F: FnMut(Self::Item, Self::Item) -> Self::Item + Copy, Self: Sized {
        self.next().map(move |x| self.fold(x, f))
    }
}

pub trait T3: Iterator {
    fn reused<F>(mut self, mut f: F) -> Option<(Self::Item, Self::Item)>
    where F: FnMut(Self::Item, Self::Item) -> Self::Item + Copy, Self: Sized, Self::Item: Copy {
        let first = self.next()?;
        let warm = f(first, first);
        self.next().map(move |x| (self.fold(x, f), warm))
    }
}
'''

WITNESSES = r'''
''' + folded("Wheel", "u64", "Wheel_fold", view=True) + r'''

''' + streamed("Base", "u64", "Base_next") + r'''
'''


def installed():
    return BLOOD is not None and shutil.which("rustup") is not None


def run_native_and_check(port: Path, test: Path):
    env = os.environ.copy()
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    for db in (port / "test-db", port / "check-db"):
        shutil.rmtree(db, ignore_errors=True)
    native = subprocess.run(
        ["blood", "--db", port / "test-db", "test", "--engine", "native"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    check = subprocess.run(
        ["blood", "--db", port / "check-db", "check", "--json", "--all-errors"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    return native, check


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class Fold1Forward(unittest.TestCase):
    def test_override_default_direct_generic_and_mutable_capture_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "fold1.rs"
            source.write_text(SOURCE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(
                SOURCE
                + 'fn main() { println!("{}:{}", caller_wheel(), caller_base()); }\n'
            )
            oracle_bin = root / "oracle-bin"
            compiled = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle_source, "-o", oracle_bin],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            oracle = subprocess.run([oracle_bin], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertEqual(oracle.stdout.strip(), "50:234")

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["T::fold1"]["todo"])
            self.assertIsNone(items["<Wheel as std::iter::Iterator>::fold"]["todo"])
            # The demand-driven impl emission now covers both callers: Wheel
            # dispatches to its own translated fold, Base uses the default
            # next loop, and neither caller is a TODO any more.
            self.assertIsNone(items["caller_wheel"]["todo"])
            self.assertIsNone(items["caller_base"]["todo"])

            test = port / "fold1_test.blood"
            test.write_text(
                "namespace baport\n"
                + r'''
test "fold1 direct generic override and default" {
    assert caller_wheel() == 50u64
    assert caller_base() == 234u64
    assert fold1<u64, Wheel>(move Wheel { next: 2, end: 5 }, { (move a: u64, move b: u64) -> u64 => a * 10 + b }) == Option<u64>.Some(50)
    assert fold1<u64, Base>(move Base { next: 2, end: 5 }, { (move a: u64, move b: u64) -> u64 => a * 10 + b }) == Option<u64>.Some(234)
    assert fold1<u64, Wheel>(move Wheel { next: 5, end: 5 }, { (move a: u64, move b: u64) -> u64 => a * 10 + b }) == Option<u64>.None
    assert fold1<u64, Base>(move Base { next: 2, end: 3 }, { (move a: u64, move b: u64) -> u64 => a * 10 + b }) == Option<u64>.Some(2)
}
'''
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

            negative = root / "negative.rs"
            negative.write_text(NEGATIVE)
            negative_port = root / "negative-port"
            translated = subprocess.run([*CLI, negative, negative_port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((negative_port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            # The callback moves once, so `mut f` changes nothing.
            self.assertIsNone(items["T::moved"]["todo"])
            generated = (negative_port / "port.blood").read_text()
            forward = "baIteratorFold<Self_Item, BaSelf, Self_Item>(move baCapture"
            self.assertIn(forward, generated[generated.index("pub fn moved<"):])
            self.assertEqual(items["T3::reused"]["todo"], "owned iterator callback capture")
            self.assertEqual(items["T2::copy_bad"]["todo"], "owned iterator callback capture")

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_fold1_direct_generic_override(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run([*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["Itertools::fold1"]["todo"])

            from tests.test_rev_nth_back import ITERTOOLS_WITNESS

            test = port / "fold1_test.blood"
            test.write_text(
                "namespace baport\n"
                + ITERTOOLS_WITNESS
                + r'''
''' + replayed("Wheel", "u64", "if iter.next < iter.end { items.push(iter.next * 10) }") + r'''

test "itertools fold1 direct generic override" {
    assert fold1<u64, Wheel>(move Wheel { next: 2, end: 5, marks: 0 }, { (move a: u64, move b: u64) -> u64 => a * 10 + b }) == Option<u64>.Some(50)
    assert fold1<u64, Wheel>(move Wheel { next: 5, end: 5, marks: 0 }, { (move a: u64, move b: u64) -> u64 => a * 10 + b }) == Option<u64>.None
}
'''
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
