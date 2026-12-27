import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = "nightly-2026-10-01"
BLOOD = shutil.which("blood")
CHECKOUT = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", Path(__file__).resolve().parents[2] / "clones/itertools"))


def installed():
    return BLOOD is not None and shutil.which("rustup") is not None


SOURCE = r'''
pub trait P: Iterator {
    fn peeking_next<F>(&mut self, accept: F) -> Option<Self::Item>
    where Self: Sized, F: FnOnce(&Self::Item) -> bool;
}
pub struct Wheel { next: u64, end: u64, marks: u64 }
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else { let out = self.next; self.next += 1; Some(out) }
    }
}
impl P for Wheel {
    fn peeking_next<F>(&mut self, accept: F) -> Option<u64>
    where F: FnOnce(&u64) -> bool {
        self.marks += 100;
        match self.next() {
            Some(x) if accept(&x) => Some(x),
            _ => None,
        }
    }
}
impl<I> P for &mut I where I: P {
    fn peeking_next<F>(&mut self, accept: F) -> Option<Self::Item>
    where F: FnOnce(&Self::Item) -> bool {
        (*self).peeking_next(accept)
    }
}
pub fn concrete() -> (Option<u64>, u64, u64) {
    let mut w = Wheel { next: 0, end: 4, marks: 0 };
    let out = P::peeking_next(&mut &mut w, |x| *x == 2);
    (out, w.next, w.marks)
}
'''

ORACLE_MAIN = r'''
fn main() {
    println!("{:?}", concrete());
}
'''

NEGATIVE = r'''
use std::ops::DerefMut;
pub trait P: Iterator {
    fn peeking_next<F>(&mut self, accept: F) -> Option<Self::Item>
    where Self: Sized, F: FnOnce(&Self::Item) -> bool;
}
pub struct Wheel;
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> { None }
}
impl P for Wheel {
    fn peeking_next<F>(&mut self, _accept: F) -> Option<u64>
    where F: FnOnce(&u64) -> bool { None }
}
pub fn proxied<D: DerefMut<Target = Wheel>>(mut ptr: D) -> Option<u64> {
    (*ptr).peeking_next(|_| true)
}
'''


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
class MutDerefTraitReceiver(unittest.TestCase):
    def test_forwarding_receiver_and_overloaded_deref_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "forward.rs"
            source.write_text(SOURCE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE_MAIN)
            oracle_bin = root / "oracle-bin"
            compiled = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle_source, "-o", oracle_bin],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            oracle = subprocess.run([oracle_bin], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertEqual(oracle.stdout.strip(), "(None, 1, 100)")

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["<&mut I as P>::peeking_next"]["todo"])
            self.assertIsNone(items["<Wheel as P>::peeking_next"]["todo"])
            self.assertIsNone(items["concrete"]["todo"])

            test = port / "forward_test.blood"
            test.write_text(
                r'''
namespace baport

test "mutable reference dereference forwards trait receiver" {
    let direct = Wheel { next: 0, end: 4, marks: 0 }
    let hit = _mut_I_peeking_next<u64, Wheel>(mut direct, { (x: u64) -> bool => x == 0 })
    assert hit == Option<u64>.Some(0)
    assert direct.next == 1
    assert direct.marks == 100
    let miss = Wheel { next: 1, end: 4, marks: 0 }
    let no = _mut_I_peeking_next<u64, Wheel>(mut miss, { (x: u64) -> bool => x == 2 })
    assert no == Option<u64>.None
    assert miss.next == 2
    assert miss.marks == 100
    let called = concrete()
    assert called.0 == Option<u64>.None
    assert called.1 == 1
    assert called.2 == 100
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
            self.assertEqual(items["proxied"]["todo"], "overloaded dereference")


    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_peeking_next_reference_impl(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="peek-oracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            (root / "oracle/src/main.rs").write_text(
                'use itertools::PeekingNext;\n'
                'pub struct Wheel { next: u64, end: u64, marks: u64 }\n'
                'impl Iterator for Wheel {\n'
                '    type Item = u64;\n'
                '    fn next(&mut self) -> Option<u64> {\n'
                '        if self.next >= self.end { None } else { let out = self.next; self.next += 1; Some(out) }\n'
                '    }\n'
                '}\n'
                'impl PeekingNext for Wheel {\n'
                '    fn peeking_next<F>(&mut self, accept: F) -> Option<u64>\n'
                '    where F: FnOnce(&u64) -> bool {\n'
                '        self.marks += 100;\n'
                '        match self.next() { Some(x) if accept(&x) => Some(x), _ => None }\n'
                '    }\n'
                '}\n'
                'fn main() {\n'
                '    let mut w = Wheel { next: 0, end: 4, marks: 0 };\n'
                '    let out = PeekingNext::peeking_next(&mut &mut w, |x| *x == 2);\n'
                '    println!("{:?}:{}:{}", out, w.next, w.marks);\n'
                '}\n'
            )
            oracle_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root / "oracle",
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            self.assertEqual(oracle_run.stdout.strip(), "None:1:100")

            port = root / "port"
            translated = subprocess.run([*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["<&mut I as peeking_take_while::PeekingNext>::peeking_next"]["todo"])

            from tests.test_rev_nth_back import ITERTOOLS_WITNESS

            test = port / "peeking_ref_test.blood"
            test.write_text(
                "namespace baport\n"
                + ITERTOOLS_WITNESS
                + r'''
impl BaTrait_peeking_take_while_PeekingNext<u64> for Wheel {
    fn peeking_next_F(mut arg0: Self, accept: (u64) -> bool) -> Option<u64> {
        arg0.marks += 100
        match BaTrait_std_iter_Iterator.next(mut arg0) {
            .Some(x) => if accept(x) { Option<u64>.Some(x) } else { Option<u64>.None },
            .None => Option<u64>.None,
        }
    }
}

test "itertools reference PeekingNext forwards" {
    let direct = Wheel { next: 0, end: 4, marks: 0 }
    let hit = _mut_I_peeking_next<u64, Wheel>(mut direct, { (x: u64) -> bool => x == 0 })
    assert hit == Option<u64>.Some(0)
    assert direct.next == 1
    assert direct.marks == 100
    let miss = Wheel { next: 1, end: 4, marks: 0 }
    let no = _mut_I_peeking_next<u64, Wheel>(mut miss, { (x: u64) -> bool => x == 2 })
    assert no == Option<u64>.None
    assert miss.next == 2
    assert miss.marks == 100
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
