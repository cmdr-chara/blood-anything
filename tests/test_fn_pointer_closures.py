import os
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
class FnPointerClosures(unittest.TestCase):
    def test_noncapturing_branch_closures_differentially(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "fnptr.rs"
            source.write_text(r"""
pub fn choose(flag: bool, x: i32, y: i32) -> i32 {
    let f: fn(i32, i32) -> i32 = if flag { |a, b| a + b } else { |a, b| a - b };
    f(x, y)
}
pub fn choose_generic<T: Ord>(flag: bool, x: &T, y: &T) -> bool {
    let cmp: fn(&T, &T) -> std::cmp::Ordering = if flag {
        |a, b| a.cmp(b)
    } else {
        |a, b| b.cmp(a)
    };
    cmp(x, y) == std::cmp::Ordering::Greater
}
pub fn probe(n: i32) -> i32 {
    choose(n % 2 == 0, n, 3) + if choose_generic(false, &2, &1) { 100 } else { 0 }
}
""")
            port = root / "port"
            subprocess.run(
                [*CLI, source, port, "--verify", "--edges"],
                check=True,
                capture_output=True,
                text=True,
            )
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["blocked"], 0)
            self.assertEqual(report["verified_symbols"], ["probe"])
            self.assertEqual(report["verified_samples"], 32)
            with (port / "port.blood").open("a") as output:
                output.write(r'''
test "direct generic function pointer comparator" {
    assert choose_generic<i32>(true, 3, 2)
    assert choose_generic<i32>(false, 2, 3)
    assert !choose_generic<i32>(true, 2, 3)
}
''')
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "direct-db"],
                cwd=port,
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1", result.stdout + result.stderr)

    def test_named_function_items_coerce_to_pointers(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "named_fnptr.rs"
            source.write_text(r"""
fn add(mut a: u32, b: u32) -> u32 { a += b; a }
fn sub(a: u32, b: u32) -> u32 { a - b }
pub fn choose_named(sel: bool, a: u32, b: u32) -> u32 {
    let f: fn(u32, u32) -> u32 = if sel { add } else { sub };
    f(a, b)
}
pub fn reassign(sel: bool, a: u32, b: u32) -> u32 {
    let mut f: fn(u32, u32) -> u32 = add;
    if sel { f = sub; }
    f(a, b)
}
pub fn pair(sel: bool, a: u32, b: u32) -> u32 {
    let (f, k): (fn(u32, u32) -> u32, u32) = if sel { (add, 3) } else { (sub, 5) };
    f(a, b) + k
}
pub fn probe(n: u32) -> u32 {
    let x = n % 4 + 2;
    choose_named(x % 2 == 0, x, 1) + reassign(x % 2 == 1, x, 1) + pair(x % 2 == 0, x, 1)
}
""")
            port = root / "port"
            subprocess.run(
                [*CLI, source, port, "--verify", "--edges"],
                check=True,
                capture_output=True,
                text=True,
            )
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["blocked"], 0)
            self.assertEqual(report["verified_symbols"], ["probe"])
            self.assertEqual(report["verified_samples"], 32)

    def test_shared_mutable_state_stays_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "cell_fnptr.rs"
            source.write_text(r"""
use std::cell::Cell;
fn bump(x: &Cell<i32>) { x.set(x.get() + 1) }
pub fn call_cell() -> i32 {
    let f: fn(&Cell<i32>) = bump;
    let x = Cell::new(1);
    f(&x);
    x.get()
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True, text=True)
            report = json.loads((port / "translation.json").read_text())
            item = next(item for item in report["functions"] if item["name"] == "call_cell")
            self.assertEqual(item["todo"], "unsupported function callback")

    def test_specialize_copy_item_and_refuse_unsupported_pointers(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "unsupported_fnptr.rs"
            source.write_text(r"""
fn write(x: &mut u32) { *x += 1 }
pub fn call_mut() -> u32 {
    let f: fn(&mut u32) = write;
    let mut x = 1;
    f(&mut x);
    x
}
fn generic<T: Copy>(x: T) -> T { x }
pub fn call_generic(x: u32) -> u32 {
    let f: fn(u32) -> u32 = generic::<u32>;
    f(x)
}
pub fn indirect(x: u32) -> u32 { call_generic(x) }
fn identity(s: String) -> String { s }
pub fn call_owned(s: String) -> String {
    let f: fn(String) -> String = identity;
    f(s)
}
pub fn call_constructor(n: u32) -> Option<u32> {
    let f: fn(u32) -> Option<u32> = Some;
    f(n)
}
""")
            port = root / "port"
            subprocess.run(
                [*CLI, source, port, "--verify", "--edges"],
                check=True, capture_output=True, text=True,
            )
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["call_mut"]["todo"], "unsupported function callback")
            self.assertCountEqual(report["verified_symbols"], ["call_generic", "indirect"])
            self.assertEqual(report["verified_samples"], 64)
            self.assertEqual(items["call_owned"]["todo"], "unsupported function callback")
            self.assertEqual(items["call_constructor"]["todo"], "unsupported function callback")
            with (port / "port.blood").open("a") as output:
                output.write("""
test "copy item generic and specialization" {
    assert generic<u32>(move 4294967295u32) == 4294967295u32
    assert generic__u32(4294967295u32) == 4294967295u32
}
""")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "item-db"],
                cwd=port, capture_output=True, text=True,
                env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            log = result.stdout + result.stderr
            self.assertEqual(result.returncode, 0, log)
            self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", log)
