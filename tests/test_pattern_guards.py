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
class PatternGuards(unittest.TestCase):
    def test_guards_see_bindings_and_unsafe_patterns_stay_todos(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "guards.rs"
            port = Path(temporary) / "port"
            source.write_text("""
#[derive(Clone, Copy)]
pub enum Fault { Low(i32), High(i32) }

fn fault(n: i32) -> Result<i32, Fault> {
    if n < 0 { Err(Fault::Low(n)) } else if n > 50 { Err(Fault::High(n)) } else { Ok(n) }
}

pub fn slice_guard(n: i32) -> i32 {
    let a = [n % 7, n % 5, 3];
    let s: &[i32] = &a;
    match s {
        [x, y, ..] if *x > *y => *x * 10,
        [x, ..] if *x == 2 => 77,
        [_, y, _] => *y,
        _ => -1,
    }
}

pub fn guard_shadow(n: i32) -> i32 {
    let x = n % 11;
    let a = [x, n % 5];
    let s: &[i32] = &a;
    match s {
        [x, ..] if *x > 2 => x * 2,
        [_, x] if *x == 0 => 9,
        _ => x,
    }
}

pub fn or_range(n: u8, g: u8) -> u32 {
    let g = g & 1 == 0;
    match n { 1..=30 | 70..=90 if g => 1, 1..=80 if !g => 2, 5 | 200..=255 => 3, _ => 4 }
}

pub fn tagged_error(n: i32) -> i32 {
    match fault(n % 100) { Ok(v) => v, Err(Fault::Low(x)) => x + 1000, Err(Fault::High(x)) => x - 1000 }
}

pub fn slice_write(n: i32) -> i32 {
    let mut a = [n % 7, 3];
    if let [x, ..] = a.as_mut_slice() { *x += 5; }
    a[0]
}

pub struct Counter { value: i32 }

pub fn effect_guard(n: i32) -> i32 {
    let n = n % 3;
    let mut counter = Counter { value: 0 };
    let result = match n {
        x if {
            counter.value += 1;
            x > 0
        } => 100 + x,
        x if {
            counter.value += 10;
            x == 0
        } => 200,
        _ => 300,
    };
    result * 1000 + counter.value
}

pub fn cell_guard(c: &std::cell::Cell<i32>) -> i32 {
    match c {
        x if {
            c.set(2);
            x.get() == 2
        } => 1,
        _ => 0,
    }
}
""")
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "200"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            self.assertEqual(
                report["verified_symbols"], ["slice_guard", "guard_shadow", "or_range", "effect_guard"]
            )
            self.assertEqual(todos["tagged_error"], "destructured error")
            self.assertIsNotNone(todos["slice_write"])
            self.assertIsNotNone(todos["cell_guard"])
