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


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


ZIP_SOURCE = r"""
pub fn zip_assign<T: Copy>(target: &mut Vec<T>, values: &[T]) {
    for (target, value) in target.iter_mut().zip(values.iter()) {
        *target = *value;
    }
}

pub fn scale(weights: &mut Vec<f64>, features: &[f64], rate: f64, label: f64) {
    for (weight, feature) in weights.iter_mut().zip(features.iter()) {
        *weight += rate * label * feature;
    }
}

pub fn probe(n: i32) -> i32 {
    let mut weights = vec![1.0, 2.0, 3.0];
    let features = vec![10.0, 20.0];
    scale(&mut weights, &features, 0.5, if n < 0 { -1.0 } else { 1.0 });
    (weights[0] * 100.0 + weights[1] * 10.0 + weights[2]) as i32
}

pub fn left_short_probe(n: i32) -> i32 {
    let mut target = vec![0u32, 0];
    let values = vec![1u32, 2, 3, if n == i32::MIN { 4 } else { 4 }];
    zip_assign(&mut target, &values);
    (target[0] * 10 + target[1]) as i32
}

pub fn break_probe(n: i32) -> i32 {
    let mut target = vec![0u32, 0, 0, 0];
    let values = [1u32, 2, 3, 4];
    for (target, value) in target.iter_mut().zip(values.iter()) {
        *target = *value;
        if *value as i32 == n % 4 { break }
    }
    (target[0] * 1000 + target[1] * 100 + target[2] * 10 + target[3]) as i32
}

pub fn effect_right(weights: &mut Vec<u32>, values: &[u32], calls: &mut u32) {
    for (weight, value) in weights.iter_mut().zip(values.iter().map(|x| { *calls += 1; *x })) {
        *weight = value;
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class VecZipMut(unittest.TestCase):
    def translate(self, source_text, target, *extra):
        source = target.parent / "input.rs"
        source.write_text(source_text)
        result = subprocess.run(
            [*CLI, source, target, *extra],
            capture_output=True,
            text=True,
            env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19"},
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return source

    def native(self, port, name, text):
        test = port / name
        test.write_text(text)
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port / (name + ".db"), test],
            cwd=port,
            capture_output=True,
            text=True,
            env={
                **os.environ,
                "BLOOD_CC": "/usr/bin/clang-19",
                "BLOOD_NO_VERDICT_CACHE": "1",
            },
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("executed=1 passed=1", result.stdout)

    def test_vec_zip_write_through_differential_generic_and_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            source = self.translate(ZIP_SOURCE, port, "--verify", "--edges")
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for name in ("zip_assign", "scale", "probe", "left_short_probe", "break_probe"):
                self.assertIsNone(functions[name]["todo"], functions[name])
            self.assertEqual(functions["effect_right"]["todo"], "zip iterable")
            self.assertCountEqual(
                report["verified_symbols"], ["probe", "left_short_probe", "break_probe"]
            )
            self.assertEqual(report["verified_samples"], 96)

            full = root / "full"
            self.translate(ZIP_SOURCE, full)
            self.native(
                full,
                "direct_test.blood",
                """test "vec zip mutable direct" {
    let target: Vec<u32> = [0u32, 0u32, 0u32]
    baport.zip_assign<u32>(mut target, [7u32, 8u32])
    assert target[0u64] == 7u32
    assert target[1u64] == 8u32
    assert target[2u64] == 0u32

    let long_target: Vec<u32> = [0u32, 0u32]
    baport.zip_assign<u32>(mut long_target, [7u32, 8u32, 9u32, 10u32])
    assert long_target[0u64] == 7u32
    assert long_target[1u64] == 8u32

    let weights: Vec<f64> = [1.0f64, 2.0f64, 3.0f64]
    baport.scale(mut weights, [10.0f64, 20.0f64], 0.5f64, 1.0f64)
    assert weights[0u64] == 6.0f64
    assert weights[1u64] == 12.0f64
    assert weights[2u64] == 3.0f64
}
""",
            )

            oracle = root / "oracle.rs"
            oracle.write_text(
                f'include!("{source}");\nfn main() {{ for n in [-1,0,1,2,3,i32::MIN] {{ println!("{{}}|{{}}|{{}}", probe(n), left_short_probe(n), break_probe(n)); }} }}\n'
            )
            binary = root / "oracle-bin"
            build = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(build.returncode, 0, build.stderr)
            rust = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(rust.returncode, 0, rust.stderr)
            self.assertEqual(len(rust.stdout.splitlines()), 6)

    def test_real_perceptron_oracle_and_native(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate_port = root / "crate-port"
            result = subprocess.run(
                [*CLI, "/home/ubuntu/repos/clones/Rust/Cargo.toml", crate_port],
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19"},
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((crate_port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["machine_learning::perceptron::perceptron"]["todo"])
            self.native(
                crate_port,
                "perceptron_test.blood",
                """test "real perceptron vec zip" {
    let data: Vec<(Vec<f64>, f64)> = [([1.0f64, 1.0f64], 1.0f64), ([-1.0f64, -1.0f64], -1.0f64)]
    let learned = baport.perceptron(move data, 10u64, 0.1f64)
    assert learned == .Some(([0.1f64, 0.1f64], -0.1f64))
    let empty: Vec<(Vec<f64>, f64)> = []
    assert baport.perceptron(move empty, 10u64, 0.1f64) == .None
    let zero_width: Vec<(Vec<f64>, f64)> = [([], 1.0f64)]
    assert baport.perceptron(move zero_width, 10u64, 0.1f64) == .None
}
""",
            )

            oracle = root / "perceptron-oracle.rs"
            oracle.write_text(r'''
#[path="/home/ubuntu/repos/clones/Rust/src/machine_learning/perceptron.rs"]
mod perceptron;
use perceptron::{perceptron,classify};
fn main() {
    let data = vec![(vec![1.0,1.0],1.0),(vec![-1.0,-1.0],-1.0)];
    println!("{:?}", perceptron(data.clone(), 10, 0.1));
    println!("{:?}", perceptron(Vec::new(), 10, 0.1));
    println!("{:?}", perceptron(vec![(vec![],1.0)], 10, 0.1));
    if let Some((w,b))=perceptron(data,10,0.1) { println!("{:?}|{:?}", classify(&w,b,&[1.0,1.0]), classify(&w,b,&[-1.0,-1.0])); }
}
''')
            binary = root / "perceptron-oracle-bin"
            build = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(build.returncode, 0, build.stderr)
            rust = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(rust.returncode, 0, rust.stderr)
            self.assertEqual(
                rust.stdout.splitlines(),
                [
                    "Some(([0.1, 0.1], -0.1))",
                    "None",
                    "None",
                    "Some(1.0)|Some(-1.0)",
                ],
            )


if __name__ == "__main__":
    unittest.main()
