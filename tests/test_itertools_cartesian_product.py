"""Direct semantics and negatives for cartesian products of small integer ranges."""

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
ITERTOOLS = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", Path.home() / "repos/clones/itertools"))

LIB_RS = r'''
use itertools::Itertools;

pub fn pairs(width: u8, height: u8) -> Vec<(u8, u8)> {
    (1..width).cartesian_product(1..height).collect()
}

pub fn mixed(start: u32, end: u32, inner: u16) -> Vec<(u32, u16)> {
    (start..end).cartesian_product(inner..u16::MAX).take(7).collect()
}

fn mark(log: &mut Vec<u8>, token: u8, bound: u8) -> u8 {
    log.push(token);
    bound
}

pub fn bound_order() -> Vec<u8> {
    let mut log = vec![];
    let count = (mark(&mut log, 1, 1)..mark(&mut log, 2, 3))
        .cartesian_product(mark(&mut log, 3, 1)..mark(&mut log, 4, 3))
        .count();
    log.push(count as u8);
    log
}

pub fn inclusive() -> Vec<(u8, u8)> {
    (1u8..=2).cartesian_product(1u8..3).collect()
}

pub fn wide() -> Vec<(u64, u64)> {
    (1u64..3).cartesian_product(1u64..3).collect()
}
'''


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
        and (ITERTOOLS / "Cargo.toml").is_file()
    )


@unittest.skipUnless(installed(), "requires Blood, pinned rustc-dev and the itertools checkout")
class ItertoolsCartesianProduct(unittest.TestCase):
    def test_unsigned_range_product_order_and_negatives(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text(
                '[package]\nname="productprobe"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(ITERTOOLS.resolve()))} }}\n'
            )
            (crate / "src/lib.rs").write_text(LIB_RS)
            (crate / "src/main.rs").write_text(r'''
fn main() {
    println!("namespace baport");
    println!("test \u{22}cartesian product ranges\u{22} {{");
    for (width, height) in [(0u8, 0u8), (1, 3), (2, 0), (4, 3), (5, 2)] {
        let values = productprobe::pairs(width, height);
        println!("    let pairs_{width}_{height} = pairs({width}u8, {height}u8)");
        println!("    assert pairs_{width}_{height}.len() == {}", values.len());
        for (index, (left, right)) in values.iter().enumerate() {
            println!("    assert pairs_{width}_{height}[{}].0 == {}u8", index, left);
            println!("    assert pairs_{width}_{height}[{}].1 == {}u8", index, right);
        }
    }
    for (case, (start, end, inner)) in [
        (u32::MAX - 3, u32::MAX, u16::MAX - 2),
        (0, u32::MAX, 0),
        (0, 4, u16::MAX),
        (7, 2, 0),
    ].into_iter().enumerate() {
        let values = productprobe::mixed(start, end, inner);
        println!("    let m{case} = mixed({start}u32, {end}u32, {inner}u16)");
        println!("    assert m{case}.len() == {}", values.len());
        for (index, (left, right)) in values.iter().enumerate() {
            println!("    assert m{case}[{index}].0 == {left}u32");
            println!("    assert m{case}[{index}].1 == {right}u16");
        }
    }
    let order = productprobe::bound_order();
    println!("    let order = bound_order()");
    println!("    assert order.len() == {}", order.len());
    for (index, value) in order.iter().enumerate() {
        println!("    assert order[{}] == {}u8", index, value);
    }
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=crate,
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            translated = subprocess.run(
                [*CLI, crate / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["pairs"]["todo"])
            self.assertIsNone(items["mixed"]["todo"])
            self.assertIsNone(items["bound_order"]["todo"])
            self.assertEqual(items["inclusive"]["todo"], "cartesian product range")
            self.assertEqual(items["wide"]["todo"], "cartesian product range")

            (port / "product_test.blood").write_text(oracle.stdout)
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "product_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
