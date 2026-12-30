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

pub fn inclusive_edges(start: u8) -> Vec<(u8, u8)> {
    (start..=255).cartesian_product(7u8..=7).collect()
}

pub fn signed_inclusive(radius: i16) -> Vec<(i16, i16)> {
    (-radius..=radius).cartesian_product((-1i16)..=1).collect()
}

pub fn stored_inclusive(radius: i16) -> Vec<(i16, i16)> {
    let range = -radius..=radius;
    range.clone().cartesian_product(range).collect()
}

pub fn stored_edges(start: i16, end: i16) -> Vec<(i16, i16)> {
    let range = start..=end;
    range.clone().cartesian_product(3i16..=4).collect()
}

pub fn partially_advanced() -> Vec<(u8, u8)> {
    let mut left = 1u8..=3;
    let mut right = 5u8..=7;
    let _ = left.next();
    let _ = right.next();
    let _ = right.next();
    left.cartesian_product(right).collect()
}

pub fn exhausted_right() -> Vec<(u8, u8)> {
    let left = 1u8..=2;
    let mut right = 7u8..=7;
    let _ = right.next();
    left.cartesian_product(right).collect()
}

pub fn inclusive_wide() -> Vec<(u32, u32)> {
    (1u32..=2).cartesian_product(1u32..=2).collect()
}

pub fn wide() -> Vec<(u64, u64)> {
    (1u64..3).cartesian_product(1u64..3).collect()
}

pub struct Single;

impl Iterator for Single {
    type Item = u8;
    fn next(&mut self) -> Option<u8> { None }
}

pub fn custom() -> Vec<(u8, u8)> {
    Single.cartesian_product(1u8..3).collect()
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
    let inclusive = productprobe::inclusive();
    println!("    let inclusive = inclusive()");
    println!("    assert inclusive.len() == {}", inclusive.len());
    for (index, (left, right)) in inclusive.iter().enumerate() {
        println!("    assert inclusive[{}].0 == {}u8", index, left);
        println!("    assert inclusive[{}].1 == {}u8", index, right);
    }
    for start in [250u8, 255, 0] {
        let values = productprobe::inclusive_edges(start);
        println!("    let edges_{start} = inclusive_edges({start}u8)");
        println!("    assert edges_{start}.len() == {}", values.len());
        for (index, (left, right)) in values.iter().enumerate() {
            println!("    assert edges_{start}[{}].0 == {}u8", index, left);
            println!("    assert edges_{start}[{}].1 == {}u8", index, right);
        }
    }
    for radius in [0i16, 1, 3] {
        let values = productprobe::signed_inclusive(radius);
        println!("    let signed_{radius} = signed_inclusive({}i16)", radius);
        println!("    assert signed_{radius}.len() == {}", values.len());
        for (index, (left, right)) in values.iter().enumerate() {
            println!("    assert signed_{radius}[{}].0 == {}i16", index, left);
            println!("    assert signed_{radius}[{}].1 == {}i16", index, right);
        }
        let stored = productprobe::stored_inclusive(radius);
        println!("    let stored_{radius} = stored_inclusive({}i16)", radius);
        println!("    assert stored_{radius}.len() == {}", stored.len());
        for (index, (left, right)) in stored.iter().enumerate() {
            println!("    assert stored_{radius}[{}].0 == {}i16", index, left);
            println!("    assert stored_{radius}[{}].1 == {}i16", index, right);
        }
    }
    for (case, start, end) in [(0i16, 2i16, 1i16), (1, 1, 1), (2, -1, 1)] {
        let values = productprobe::stored_edges(start, end);
        println!("    let storededge_{case} = stored_edges({}i16, {}i16)", start, end);
        println!("    assert storededge_{case}.len() == {}", values.len());
        for (index, (left, right)) in values.iter().enumerate() {
            println!("    assert storededge_{case}[{}].0 == {}i16", index, left);
            println!("    assert storededge_{case}[{}].1 == {}i16", index, right);
        }
    }
    let partial = productprobe::partially_advanced();
    println!("    let partial = partially_advanced()");
    println!("    assert partial.len() == {}", partial.len());
    for (index, (left, right)) in partial.iter().enumerate() {
        println!("    assert partial[{}].0 == {}u8", index, left);
        println!("    assert partial[{}].1 == {}u8", index, right);
    }
    let exhausted = productprobe::exhausted_right();
    println!("    let exhausted = exhausted_right()");
    println!("    assert exhausted.len() == {}", exhausted.len());
    for (index, (left, right)) in exhausted.iter().enumerate() {
        println!("    assert exhausted[{}].0 == {}u8", index, left);
        println!("    assert exhausted[{}].1 == {}u8", index, right);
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
            for name in ["inclusive", "inclusive_edges", "signed_inclusive", "stored_inclusive", "stored_edges", "partially_advanced", "exhausted_right"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertEqual(items["inclusive_wide"]["todo"], "cartesian product inclusive range")
            self.assertEqual(items["wide"]["todo"], "cartesian product range")
            self.assertEqual(items["custom"]["todo"], "cartesian product range")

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
