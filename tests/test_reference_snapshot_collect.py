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

SOURCE = r'''
pub fn count_matching(data: &[(Vec<f64>, f64)], label: f64) -> usize {
    let class_samples: Vec<&(Vec<f64>, f64)> = data
        .iter()
        .filter(|(_, item_label)| (*item_label - label).abs() < 1e-10)
        .collect();
    class_samples.len()
}

pub fn first_feature(data: &[(Vec<f64>, f64)], label: f64) -> f64 {
    let class_samples: Vec<&(Vec<f64>, f64)> = data
        .iter()
        .filter(|(_, item_label)| (*item_label - label).abs() < 1e-10)
        .collect();
    if class_samples.is_empty() {
        -1.0
    } else {
        class_samples[0].0[0]
    }
}

pub fn sum_scalar_refs(data: &[u64], threshold: u64) -> u64 {
    let selected: Vec<&u64> = data.iter().filter(|value| **value > threshold).collect();
    let mut total = 0u64;
    for value in selected {
        total += *value;
    }
    total
}

pub fn caller(data: &[(Vec<f64>, f64)]) -> (usize, f64) {
    (count_matching(data, 2.0), first_feature(data, 2.0))
}
'''

NEGATIVE = r'''
use std::cell::Cell;

pub fn generic_refs<'a, T: Copy>(data: &'a [T]) -> usize {
    let selected: Vec<&'a T> = data.iter().collect();
    selected.len()
}

pub fn cell_refs(data: &[Cell<u8>]) -> usize {
    let selected: Vec<&Cell<u8>> = data.iter().collect();
    selected.len()
}

pub fn nested_cell_refs(data: &[(u8, Cell<u8>)]) -> usize {
    let selected: Vec<&(u8, Cell<u8>)> = data.iter().collect();
    selected.len()
}
'''

ORACLE_MAIN = r'''
fn main() {
    let data = vec![
        (vec![1.5f64, 2.0], 2.0f64),
        (vec![3.5f64, 4.0], 3.0f64),
        (vec![5.5f64, 6.0], 2.0f64),
    ];
    println!("count {}", count_matching(&data, 2.0));
    println!("first {}", first_feature(&data, 2.0));
    println!("missing {}", first_feature(&data, 9.0));
    println!("sum {}", sum_scalar_refs(&[1, 4, 7, 2, 9], 3));
    let answer = caller(&data);
    println!("caller {} {}", answer.0, answer.1);
}
'''


def installed():
    return shutil.which("rustup") and shutil.which("blood") and shutil.which("cargo") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class ReferenceSnapshotCollect(unittest.TestCase):
    def translate(self, source_text, root, name="input.rs"):
        source = root / name
        source.write_text(source_text)
        port = root / (name + "-port")
        result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return source, port

    def test_shared_reference_elements_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            _, port = self.translate(SOURCE, root)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in ("count_matching", "first_feature", "sum_scalar_refs", "caller"):
                self.assertIsNone(items[name]["todo"], name)

            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle-bin"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = dict(line.split(" ", 1) for line in subprocess.check_output([binary], text=True).splitlines())

            data = "[([1.5f64,2.0f64],2.0f64),([3.5f64,4.0f64],3.0f64),([5.5f64,6.0f64],2.0f64)]"
            test_file = port / "reference_collect_test.blood"
            test_file.write_text(f'''namespace baport

test "reference snapshot collect" {{
    assert count_matching({data}, 2.0f64) == {rows['count']}u64
    assert first_feature({data}, 2.0f64) == {rows['first']}f64
    assert first_feature({data}, 9.0f64) == {rows['missing']}f64
    assert sum_scalar_refs([1u64,4u64,7u64,2u64,9u64], 3u64) == {rows['sum']}u64
    let answer = caller({data})
    assert answer.0 == {rows['caller'].split()[0]}u64
    assert answer.1 == {rows['caller'].split()[1]}f64
}}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", test_file.name],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)

    def test_generic_and_interior_mutable_references_stay_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            _, port = self.translate(NEGATIVE, root, "negative.rs")
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(items["generic_refs"]["todo"], "collect element")
            self.assertEqual(items["cell_refs"]["todo"], "collect element")
            self.assertEqual(items["nested_cell_refs"]["todo"], "collect element")


if __name__ == "__main__":
    unittest.main()
