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
CHECKOUT = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", ROOT.parent / "clones" / "itertools"))

STANDALONE = r'''
pub trait It: Iterator {
    fn rev_nth(mut self, n: usize) -> (Self, Option<Self::Item>)
    where Self: Sized + DoubleEndedIterator {
        let out = (&mut self).rev().nth(n);
        (self, out)
    }
    fn dropping_back(mut self, n: usize) -> Self
    where Self: Sized + DoubleEndedIterator {
        if n > 0 {
            (&mut self).rev().nth(n - 1);
        }
        self
    }
    fn dropping_back_indirect(mut self, n: usize) -> Self
    where Self: Sized + DoubleEndedIterator {
        if n > 0 {
            let borrow = &mut self;
            borrow.rev().nth(n - 1);
        }
        self
    }
}
'''

ORACLE_TAIL = r'''
pub struct Wheel { next: u64, end: u64, marks: u64 }
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else {
            let out = self.next;
            self.next += 1;
            Some(out)
        }
    }
}
impl DoubleEndedIterator for Wheel {
    fn next_back(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else {
            self.end -= 1;
            Some(self.end)
        }
    }
    fn nth_back(&mut self, n: usize) -> Option<u64> {
        self.marks += 100;
        let mut i = 0;
        while i < n {
            if self.next >= self.end { return None }
            self.end -= 1;
            i += 1;
        }
        self.next_back()
    }
}
impl It for Wheel {}
fn main() {
    let (it, out) = Wheel { next: 0, end: 4, marks: 0 }.rev_nth(1);
    println!("use:{}:{}:{}:{}", out.unwrap_or(99), it.next, it.end, it.marks);
    let zero = Wheel { next: 1, end: 4, marks: 0 }.dropping_back(0);
    println!("zero:{}:{}:{}", zero.next, zero.end, zero.marks);
    let spent = Wheel { next: 0, end: 2, marks: 0 }.dropping_back(4);
    println!("spent:{}:{}:{}", spent.next, spent.end, spent.marks);
}
'''

SIMPLE_WITNESS = r'''
pub struct Wheel { next: u64, end: u64, marks: u64 }
impl BaTrait_std_iter_Iterator<u64> for Wheel {

}
impl BaTrait_It<u64> for Wheel {
}
impl BaTrait_std_iter_DoubleEndedIterator<u64> for Wheel {
    fn nth_back(mut arg0: Self, move arg1: u64) -> Option<u64> {
        arg0.marks += 100
        let i: u64 = 0
        while i < arg1 {
            if arg0.next >= arg0.end { return Option<u64>.None }
            arg0.end -= 1
            i += 1
        }
        if arg0.next >= arg0.end {
            Option<u64>.None
        } else {
            arg0.end -= 1
            Option<u64>.Some(arg0.end)
        }
    }
}
'''

ITERTOOLS_WITNESS = r'''
pub struct Wheel { next: u64, end: u64, marks: u64 }

impl BaTrait_std_iter_Iterator<u64> for Wheel {
    fn all_G(mut arg0: Self, arg1: (move u64) -> bool) -> bool { loop { match BaTrait_std_iter_Iterator.next(mut arg0) { .Some(v) => { if !arg1(move v) { return false } }, .None => return true } } }

    fn count(move arg0: Self) -> u64 {
        if arg0.next >= arg0.end { 0 } else { arg0.end - arg0.next }
    }
    fn item_clone(arg0: u64) -> u64 { arg0 }
    fn item_cmp(arg0: u64, arg1: u64) -> Ext_std__cmp__Ordering {
        if arg0 < arg1 { .Less } else if arg0 > arg1 { .Greater } else { .Equal }
    }
    fn item_eq(arg0: u64, arg1: u64) -> bool { arg0 == arg1 }
    fn item_ne(arg0: u64, arg1: u64) -> bool { arg0 != arg1 }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<u64> {
        let out: Vec<u64> = []
        let state = arg0
        while state.next < state.end {
            out.push(state.next)
            state.next += 1
        }
        out
    }
    fn item_lt(arg0: u64, arg1: u64) -> bool { arg0 < arg1 }
    fn last(move arg0: Self) -> Option<u64> {
        if arg0.next >= arg0.end { Option<u64>.None } else { Option<u64>.Some(arg0.end - 1) }
    }
    fn next(mut arg0: Self) -> Option<u64> {
        if arg0.next >= arg0.end {
            Option<u64>.None
        } else {
            let out = arg0.next
            arg0.next += 1
            Option<u64>.Some(out)
        }
    }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<u64> {
        let at = arg0.next + arg1
        if at >= arg0.end {
            arg0.next = arg0.end
            Option<u64>.None
        } else {
            arg0.next = at + 1
            Option<u64>.Some(at)
        }
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let len = if arg0.next >= arg0.end { 0 } else { arg0.end - arg0.next }
        (len, Option<u64>.Some(len))
    }
}

impl BaTrait_Itertools<u64> for Wheel {
}

impl BaTrait_std_iter_DoubleEndedIterator<u64> for Wheel {
    fn next_back(mut arg0: Self) -> Option<u64> {
        if arg0.next >= arg0.end {
            Option<u64>.None
        } else {
            arg0.end -= 1
            Option<u64>.Some(arg0.end)
        }
    }
    fn nth_back(mut arg0: Self, move arg1: u64) -> Option<u64> {
        arg0.marks += 100
        let i: u64 = 0
        while i < arg1 {
            if arg0.next >= arg0.end { return Option<u64>.None }
            arg0.end -= 1
            i += 1
        }
        if arg0.next >= arg0.end {
            Option<u64>.None
        } else {
            arg0.end -= 1
            Option<u64>.Some(arg0.end)
        }
    }
}
'''


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


def run_native_and_check(port, test):
    env = blood_env()
    native = subprocess.run(
        ["blood", "test", "--engine", "native", "--db", port / "native-db", test],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    return native, subprocess.run(
        ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class RevNthBack(unittest.TestCase):
    def test_rev_nth_forwards_nth_back_and_indirect_stays_conservative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "rev.rs"
            source.write_text(STANDALONE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(STANDALONE + ORACLE_TAIL)
            oracle_bin = root / "oracle-bin"
            compiled = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle_source, "-o", oracle_bin],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            oracle = subprocess.run([oracle_bin], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertEqual(
                oracle.stdout.splitlines(),
                ["use:2:0:2:100", "zero:1:4:0", "spent:0:0:100"],
            )

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["It::rev_nth"]["todo"])
            self.assertIsNone(items["It::dropping_back"]["todo"])
            self.assertEqual(items["It::dropping_back_indirect"]["todo"], "iterator source Self")

            test = port / "rev_nth_test.blood"
            test.write_text(
                "namespace baport\n"
                + SIMPLE_WITNESS
                + r'''
test "rev nth uses nth_back override" {
    let pair = rev_nth<u64, Wheel>(move Wheel { next: 0, end: 4, marks: 0 }, 1)
    assert pair.1 == Option<u64>.Some(2)
    assert pair.0.next == 0
    assert pair.0.end == 2
    assert pair.0.marks == 100
    let zero = dropping_back<u64, Wheel>(move Wheel { next: 1, end: 4, marks: 0 }, 0)
    assert zero.next == 1
    assert zero.end == 4
    assert zero.marks == 0
    let spent = dropping_back<u64, Wheel>(move Wheel { next: 0, end: 2, marks: 0 }, 4)
    assert spent.next == spent.end
    assert spent.marks == 100
}
'''
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_dropping_back_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="dropping-back-oracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            (root / "oracle/src/main.rs").write_text(
                'use itertools::Itertools;\n'
                'pub struct Wheel { next: u64, end: u64, marks: u64 }\n'
                'impl Iterator for Wheel {\n'
                '    type Item = u64;\n'
                '    fn next(&mut self) -> Option<u64> {\n'
                '        if self.next >= self.end { None } else { let out = self.next; self.next += 1; Some(out) }\n'
                '    }\n'
                '}\n'
                'impl DoubleEndedIterator for Wheel {\n'
                '    fn next_back(&mut self) -> Option<u64> {\n'
                '        if self.next >= self.end { None } else { self.end -= 1; Some(self.end) }\n'
                '    }\n'
                '    fn nth_back(&mut self, n: usize) -> Option<u64> {\n'
                '        self.marks += 100;\n'
                '        let mut i = 0;\n'
                '        while i < n {\n'
                '            if self.next >= self.end { return None }\n'
                '            self.end -= 1;\n'
                '            i += 1;\n'
                '        }\n'
                '        self.next_back()\n'
                '    }\n'
                '}\n'
                'fn show(label: &str, mut w: Wheel) {\n'
                '    let mut values = Vec::new();\n'
                '    while let Some(x) = w.next() { values.push(x.to_string()); }\n'
                '    println!("{}:{}:{}:{}", label, w.end, w.marks, values.join(","));\n'
                '}\n'
                'fn main() {\n'
                '    show("case", Wheel { next: 0, end: 4, marks: 0 }.dropping_back(2));\n'
                '    show("zero", Wheel { next: 1, end: 4, marks: 0 }.dropping_back(0));\n'
                '    show("spent", Wheel { next: 0, end: 2, marks: 0 }.dropping_back(4));\n'
                '}\n'
            )
            oracle_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root / "oracle",
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            self.assertEqual(
                oracle_run.stdout.splitlines(),
                ["case:2:100:0,1", "zero:4:0:1,2,3", "spent:0:100:"],
            )

            port = root / "port"
            translated = subprocess.run([*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["Itertools::dropping_back"]["todo"])

            test = port / "dropping_back_test.blood"
            test.write_text(
                "namespace baport\n"
                + ITERTOOLS_WITNESS
                + r'''
test "itertools dropping back" {
    let out = dropping_back<u64, Wheel>(move Wheel { next: 0, end: 4, marks: 0 }, 2)
    assert out.end == 2
    assert out.marks == 100
    assert BaTrait_std_iter_Iterator.next(mut out) == Option<u64>.Some(0)
    assert BaTrait_std_iter_Iterator.next(mut out) == Option<u64>.Some(1)
    assert BaTrait_std_iter_Iterator.next(mut out) == Option<u64>.None
    let zero = dropping_back<u64, Wheel>(move Wheel { next: 1, end: 4, marks: 0 }, 0)
    assert zero.end == 4
    assert zero.marks == 0
    let spent = dropping_back<u64, Wheel>(move Wheel { next: 0, end: 2, marks: 0 }, 4)
    assert spent.next == spent.end
    assert spent.marks == 100
}
'''
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
