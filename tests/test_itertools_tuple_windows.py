"""Direct semantics and conservative negatives for itertools tuple_windows."""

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
use std::collections::VecDeque;

#[derive(Copy, Clone)]
pub struct Point {
    pub x: i16,
    pub y: i16,
}

pub fn windows(values: &[u32]) -> Vec<(u32, u32)> {
    values.iter().tuple_windows().map(|(a, b)| (*a, *b)).collect()
}

pub fn reassigned_slice<'a>(mut values: &'a [u32], other: &'a [u32]) -> Vec<(u32, u32)> {
    values.iter().tuple_windows().map(|(a, b)| {
        values = other;
        (*a, *b)
    }).collect()
}

pub fn sorted_points(values: &[Point]) -> bool {
    values
        .iter()
        .tuple_windows()
        .all(|(a, b)| if a.y == b.y { a.x < b.x } else { a.y < b.y })
}

pub fn triples_negative(values: &[u32]) -> Vec<(u32, u32, u32)> {
    values.iter().tuple_windows().map(|(a, b, c)| (*a, *b, *c)).collect()
}

pub fn generic_negative<T: Copy + PartialOrd>(values: &[T]) -> bool {
    values.iter().tuple_windows().all(|(a, b)| a <= b)
}

pub fn strings_negative(values: &[String]) -> usize {
    values.iter().tuple_windows::<(&String, &String)>().count()
}

pub fn vecdeque_negative(values: &VecDeque<u32>) -> Vec<(u32, u32)> {
    values.iter().tuple_windows().map(|(a, b)| (*a, *b)).collect()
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
class ItertoolsTupleWindows(unittest.TestCase):
    def test_tuple_windows_order_and_negatives(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text(
                '[package]\nname="windowprobe"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(ITERTOOLS.resolve()))} }}\n'
            )
            (crate / "src/lib.rs").write_text(LIB_RS)
            (crate / "src/main.rs").write_text(r'''
fn point(x: i16, y: i16) -> windowprobe::Point {
    windowprobe::Point { x, y }
}

fn main() {
    println!("namespace baport");
    println!("test \u{22}tuple windows\u{22} {{");
    for (case, values) in [
        vec![],
        vec![7u32],
        vec![1u32, 2, 4],
        vec![9u32, 3, 5, 8],
    ].iter().enumerate() {
        let output = windowprobe::windows(values);
        println!("    let input{case}: Vec<u32> = [{}]", values.iter().map(|v| format!("{v}u32")).collect::<Vec<_>>().join(", "));
        println!("    let out{case} = windows(input{case}[..])");
        println!("    assert out{case}.len() == {}", output.len());
        for (index, (left, right)) in output.iter().enumerate() {
            println!("    assert out{case}[{index}].0 == {left}u32");
            println!("    assert out{case}[{index}].1 == {right}u32");
        }
    }
    let original = vec![1u32, 2, 3, 4];
    let replacement = vec![9u32];
    let reassigned = windowprobe::reassigned_slice(&original, &replacement);
    println!("    let original: Vec<u32> = [1u32, 2u32, 3u32, 4u32]");
    println!("    let replacement: Vec<u32> = [9u32]");
    println!("    let reassigned = reassigned_slice(original[..], replacement[..])");
    println!("    assert reassigned.len() == {}", reassigned.len());
    for (index, (left, right)) in reassigned.iter().enumerate() {
        println!("    assert reassigned[{}].0 == {}u32", index, left);
        println!("    assert reassigned[{}].1 == {}u32", index, right);
    }
    for (case, values) in [
        vec![point(-1, -1), point(0, -1), point(1, -1), point(-1, 0)],
        vec![point(0, -1), point(-1, -1)],
        vec![point(1, 0), point(-1, 1)],
        vec![point(4, 2)],
    ].iter().enumerate() {
        let expected = windowprobe::sorted_points(values);
        println!("    let points{case}: Vec<Point> = [{}]", values.iter().map(|p| format!("Point {{ x: {}i16, y: {}i16 }}", p.x, p.y)).collect::<Vec<_>>().join(", "));
        println!("    assert sorted_points(points{case}[..]) == {expected}");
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
            self.assertIsNone(items["windows"]["todo"], items["windows"]["todo"])
            self.assertIsNone(items["sorted_points"]["todo"], items["sorted_points"]["todo"])
            self.assertIsNone(items["reassigned_slice"]["todo"], items["reassigned_slice"]["todo"])
            self.assertEqual(items["triples_negative"]["todo"], "tuple windows item")
            self.assertEqual(items["generic_negative"]["todo"], "tuple windows item")
            self.assertEqual(items["strings_negative"]["todo"], "tuple windows item")
            self.assertEqual(items["vecdeque_negative"]["todo"], "tuple windows receiver")

            (port / "window_test.blood").write_text(oracle.stdout)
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
                ["blood", "test", "window_test.blood", "--engine", "native", "--db", root / "native.db"],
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
