"""Direct differential tests for zips over pure inert iterators.

When neither side forces the default Zip implementation rustc may pick the
trusted-random-access specialization. For pure cursor iterators the two
implementations yield exactly the same output sequence, so the machine Zip
state is exact for them either way.
"""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

SOURCE = r'''
pub fn zip_range_vec(a: usize, v: Vec<u8>) -> Vec<(usize, u8)> {
    (0..a).zip(v).collect()
}

pub fn zip_chars_vec(s: &str, v: Vec<u8>) -> Vec<(u32, u8)> {
    s.chars().zip(v).map(|(c, b)| (c as u32, b)).collect()
}

pub fn zip_manual_count(a: usize, v: Vec<u8>) -> usize {
    let mut z = (0..a).zip(v);
    let mut count = 0usize;
    while z.next().is_some() {
        count += 1;
    }
    if z.next().is_some() {
        count += 1000;
    }
    count
}

pub fn zip_pair_partial(a: usize, v: Vec<u8>) -> Option<(usize, u8)> {
    let mut z = (0..a).zip(v);
    z.next();
    z.next()
}

pub fn zip_generic<T: Copy>(n: usize, v: Vec<T>) -> Vec<(usize, T)> {
    (0..n).zip(v).collect()
}

pub fn zip_caller(n: usize, v: Vec<u8>) -> Vec<(usize, u8)> {
    zip_generic(n, v)
}

pub struct Countdown(pub u8);

impl Iterator for Countdown {
    type Item = u8;
    fn next(&mut self) -> Option<u8> {
        if self.0 == 0 {
            None
        } else {
            self.0 -= 1;
            Some(self.0)
        }
    }
}

pub fn zip_user(v: Vec<u8>) -> Vec<(u8, u8)> {
    Countdown(3).zip(v).collect()
}

pub fn zip_rangefrom_vec(v: Vec<u8>) -> Vec<(usize, u8)> {
    (0..).zip(v).collect()
}

pub fn zip_vec_rangefrom(v: Vec<u8>) -> Vec<(u8, usize)> {
    v.into_iter().zip(0..).collect()
}
'''

ORACLE = r'''
fn u8s(values: &[u8]) -> String {
    values.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}
fn emit_pairs(name: &str, values: &[(usize, u8)]) {
    println!("    assert {name}.len() == {}u64", values.len());
    for (index, (left, right)) in values.iter().enumerate() {
        println!("    assert {name}[{index}u64].0 == {left}u64");
        println!("    assert {name}[{index}u64].1 == {right}u8");
    }
}
fn emit_char_pairs(name: &str, values: &[(u32, u8)]) {
    println!("    assert {name}.len() == {}u64", values.len());
    for (index, (left, right)) in values.iter().enumerate() {
        println!("    assert {name}[{index}u64].0 == {left}u32");
        println!("    assert {name}[{index}u64].1 == {right}u8");
    }
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}pure inert zips match rust\u{22} {{");
    for (case, a, values) in [
        (0usize, 3usize, vec![10u8, 20, 30, 40]),
        (1, 5, vec![7u8, 8]),
        (2, 2, vec![1u8, 2]),
        (3, 0, vec![9u8]),
        (4, 4, vec![]),
    ] {
        let out = zip_range_vec(a, values.clone());
        println!("    let rv{case}: Vec<(u64, u8)> = zip_range_vec({a}u64, [{}])", u8s(&values));
        emit_pairs(&format!("rv{case}"), &out);
    }
    for (case, text, values) in [
        (0usize, "é\u{1f642}a\n", vec![1u8, 2, 3]),
        (1, "ab", vec![5u8, 6, 7]),
        (2, "", vec![1u8]),
        (3, "xy", vec![]),
    ] {
        let out = zip_chars_vec(text, values.clone());
        println!("    let cv{case}: Vec<(u32, u8)> = zip_chars_vec(\u{22}{text}\u{22}, [{}])", u8s(&values));
        emit_char_pairs(&format!("cv{case}"), &out);
    }
    for (case, a, values) in [
        (0usize, 3usize, vec![1u8, 2]),
        (1, 1, vec![1u8, 2, 3]),
        (2, 0, vec![1u8]),
        (3, 2, vec![]),
    ] {
        let out = zip_manual_count(a, values.clone());
        println!("    assert zip_manual_count({a}u64, [{}]) == {out}u64", u8s(&values));
    }
    for (case, a, values) in [
        (0usize, 3usize, vec![10u8, 20, 30]),
        (1, 1, vec![10u8]),
        (2, 0, vec![10u8]),
    ] {
        let out = zip_pair_partial(a, values.clone());
        match out {
            Some((left, right)) => {
                println!("    assert zip_pair_partial({a}u64, [{}]) == Option<(u64, u8)>.Some(({left}u64, {right}u8))", u8s(&values));
            }
            None => {
                println!("    assert zip_pair_partial({a}u64, [{}]) == Option<(u64, u8)>.None", u8s(&values));
            }
        }
    }
    for (case, n, values) in [
        (0usize, 2usize, vec![40u8, 50, 60]),
        (1, 4, vec![40u8]),
    ] {
        let direct = zip_generic(n, values.clone());
        let instanced = zip_generic(n, values.clone());
        let called = zip_caller(n, values.clone());
        println!("    let gd{case}: Vec<(u64, u8)> = zip_generic__u8({n}u64, [{}])", u8s(&values));
        emit_pairs(&format!("gd{case}"), &instanced);
        println!("    let gc{case}: Vec<(u64, u8)> = zip_caller({n}u64, [{}])", u8s(&values));
        emit_pairs(&format!("gc{case}"), &called);
        assert_eq!(direct, instanced);
    }
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ZipPureInert(unittest.TestCase):
    def test_pure_inert_zip_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            source = root / "input.rs"
            source.write_text(SOURCE)
            result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for name in [
                "zip_range_vec",
                "zip_chars_vec",
                "zip_manual_count",
                "zip_pair_partial",
                "zip_caller",
            ]:
                self.assertIsNone(functions[name]["todo"], (name, functions[name]["todo"]))
            instances = {item["rust"]: item for item in report["instances"]}
            instance = next((item for item in report["instances"] if item["name"] == "zip_generic__u8"), None)
            self.assertIsNotNone(instance, list(instances))
            self.assertIsNone(instance["todo"])
            self.assertIsNotNone(functions["zip_user"]["todo"])
            self.assertEqual(functions["zip_generic"]["todo"], "collect element")
            self.assertEqual(
                functions["zip_rangefrom_vec"]["todo"],
                "iterator source std::ops::RangeFrom<usize>",
            )
            self.assertEqual(
                functions["zip_vec_rangefrom"]["todo"],
                "iterator source std::ops::RangeFrom<usize>",
            )

            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE)
            binary = root / "oracle-bin"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024",
                 "-C", "overflow-checks=on", oracle_source, "-O", "-o", binary],
                capture_output=True, text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            oracle = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            (port / "zip_pure_test.blood").write_text(oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check.db"), "check", "--json", "--all-errors"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "native.db"), "test", "zip_pure_test.blood", "--engine", "native"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)


if __name__ == "__main__":
    unittest.main()
