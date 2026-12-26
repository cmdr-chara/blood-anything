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


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class IntoTargetSelection(unittest.TestCase):
    def test_reflexive_alt_and_borrowed_reuse(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""pub struct Alt(pub u64);
impl From<u64> for Alt {
    fn from(value: u64) -> Self { Alt(value) }
}

pub fn identity<T>(value: Vec<T>) -> Vec<T> {
    value.into_iter().map(Into::into).collect()
}

pub fn convert_alt<T: Into<Alt>>(value: Vec<T>) -> Vec<Alt> {
    value.into_iter().map(Into::into).collect()
}

pub fn borrowed_sum(value: &Vec<u64>) -> u64 {
    let mut total = 0;
    for item in value.into_iter() {
        total += *item;
    }
    total
}

pub fn borrowed_reused(value: &Vec<u64>) -> u64 {
    borrowed_sum(value) + value.len() as u64
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["identity", "convert_alt", "borrowed_sum", "borrowed_reused"]:
                self.assertIsNone(items[name]["todo"], name)

            (port / "direct_test.blood").write_text("""namespace baport

impl BaTrait_std_convert_Into<Alt> for u64 {
    fn into_T(move arg0: u64) -> Alt { Alt_from(arg0) }
}

test "reflexive into keeps order and identity" {
    let values: Vec<str> = ["a", "b", "c"]
    let out = identity<str>(move values)
    assert out.len() == 3
    assert out[0] == "a"
    assert out[1] == "b"
    assert out[2] == "c"
}

test "alt target uses requested conversion" {
    let values: Vec<u64> = [4u64, 7u64]
    let out = convert_alt<u64>(move values)
    assert out.len() == 2
    assert out[0].field0 == 4
    assert out[1].field0 == 7
}

test "borrowed vec remains reusable" {
    let values: Vec<u64> = [2u64, 3u64, 5u64]
    assert borrowed_sum(values) == 10
    assert borrowed_reused(values) == 13
    assert values.len() == 3
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "direct_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=3", runtime.stdout + runtime.stderr)
            self.assertIn("passed=3", runtime.stdout + runtime.stderr)

            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + r"""
fn main() {
    println!("identity {:?}", identity(vec!["a", "b", "c"]));
    println!("alt {}", convert_alt(vec![4u64, 7u64]).iter().map(|x| x.0).sum::<u64>());
    let values = vec![2u64, 3u64, 5u64];
    println!("borrowed {} {}", borrowed_sum(&values), borrowed_reused(&values));
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            output = subprocess.check_output([binary], text=True)
            self.assertEqual(output, 'identity ["a", "b", "c"]\nalt 11\nborrowed 10 13\n')
