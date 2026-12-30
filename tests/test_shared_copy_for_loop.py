"""Shared slice/Vec for loops copy Copy elements instead of moving the owner."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


LIB_RS = r"""
#[derive(Copy)]
pub struct CopyCustom(pub u8);

impl Clone for CopyCustom {
    fn clone(&self) -> Self { CopyCustom(self.0 + 100) }
}

pub fn sum_and_len(xs: &Vec<u8>) -> (u8, u64) {
    let mut total = 0u8;
    for x in xs {
        total += *x;
    }
    (total, xs.len() as u64)
}

pub fn rebound<'a>(mut xs: &'a [u8], other: &'a [u8]) -> u8 {
    let mut total = 0;
    for x in xs {
        total += *x;
        xs = other;
    }
    total + xs.len() as u8
}

pub fn custom_values(xs: &Vec<CopyCustom>) -> Vec<u8> {
    let mut out = vec![];
    for value in xs {
        out.push(value.0);
    }
    out
}

pub fn generic_total<T: Copy>(xs: &Vec<T>, pick: fn(&T) -> u32) -> (u32, u64) {
    let mut total = 0u32;
    for x in xs {
        total += pick(x);
    }
    (total, xs.len() as u64)
}

pub fn generic_caller(xs: &Vec<u8>) -> (u32, u64) {
    generic_total(xs, |v| (*v % 5) as u32)
}
"""

ORACLE = r"""
fn main() {
    println!("namespace baport");
    println!("test \u{22}shared copy loops\u{22} {{");
    let xs = vec![1u8, 2, 3, 4];
    println!("    let xs: Vec<u8> = [1u8, 2u8, 3u8, 4u8]");
    let (sum, len) = sharedloop::sum_and_len(&xs);
    println!("    let sums = sum_and_len(xs)");
    println!("    assert sums.0 == {sum}u8");
    println!("    assert sums.1 == {len}u64");
    let expected = sharedloop::rebound(&xs, &[13]);
    println!("    assert rebound(xs, [13u8]) == {expected}u8");
    let custom = vec![sharedloop::CopyCustom(2), sharedloop::CopyCustom(3)];
    let values = sharedloop::custom_values(&custom);
    println!("    let custom_in: Vec<CopyCustom> = [CopyCustom {{ field0: 2u8 }}, CopyCustom {{ field0: 3u8 }}]");
    println!("    let custom_out = custom_values(custom_in)");
    println!("    assert custom_out.len() == {}", values.len());
    for (index, value) in values.iter().enumerate() {
        println!("    assert custom_out[{index}] == {value}u8");
    }
    let expected = sharedloop::generic_total(&xs, |v| (*v % 5) as u32);
    println!("    let direct = generic_total<u8>(xs, {{ (v: u8) -> u32 => {{ let baCast: u8 = (v % 5); baCast.to_u32() }} }})");
    println!("    assert direct.0 == {}u32", expected.0);
    println!("    assert direct.1 == {}u64", expected.1);
    println!("    let instanced = generic_total__u8(xs, {{ (v: u8) -> u32 => {{ let baCast: u8 = (v % 5); baCast.to_u32() }} }})");
    println!("    assert instanced.0 == {}u32", expected.0);
    println!("    assert instanced.1 == {}u64", expected.1);
    println!("    let caller = generic_caller(xs)");
    println!("    assert caller.0 == {}u32", expected.0);
    println!("    assert caller.1 == {}u64", expected.1);
    println!("}}");
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class SharedCopyForLoop(unittest.TestCase):
    def test_shared_copy_loop_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text("""[package]
name = "sharedloop"
version = "0.1.0"
edition = "2021"
""")
            (crate / "src/lib.rs").write_text(LIB_RS)
            (crate / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=crate, capture_output=True, text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            subprocess.run([*CLI, crate / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["sum_and_len", "custom_values", "generic_total", "generic_caller"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIn("generic_total__u8", instances)
            self.assertIsNone(instances["generic_total__u8"]["todo"])

            (port / "shared_loop_test.blood").write_text(oracle.stdout.replace("sharedloop::CopyCustom", "CopyCustom").replace("sharedloop::", ""))
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "shared_loop_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
