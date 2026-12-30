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


SOURCE = r'''
use std::cell::Cell;

pub fn read_ref_tuple(&(a, b, n): &(&str, &str, u32)) -> (String, u32) {
    (a.to_string() + b, n)
}
pub fn mutate_before_call() -> (String, u32) {
    let mut tuple = ("a", "b", 1u32);
    tuple.0 = "x";
    tuple.2 = 7;
    read_ref_tuple(&tuple)
}
pub fn mutate_owned_param(mut tuple: (&str, u32)) -> (String, u32) {
    tuple.0 = "changed";
    tuple.1 = 9;
    (tuple.0.to_string(), tuple.1)
}
pub fn mutate_after_call() -> ((String, u32), u32) {
    let mut tuple = ("a", "b", 1u32);
    let seen = read_ref_tuple(&tuple);
    tuple.2 = 3;
    (seen, tuple.2)
}
pub fn cell_tuple_set(&(ref x,): &(Cell<u32>,)) {
    x.set(3);
}
pub struct Heavy { pub text: String, pub n: u32 }
pub fn local_pair(a: &Heavy, b: &Heavy) -> usize {
    let (x, y) = (a, b);
    x.text.len() + y.text.len()
}
'''

ORACLE = SOURCE + r'''
fn main() {
    println!("before={:?}", mutate_before_call());
    println!("owned={:?}", mutate_owned_param(("orig", 2)));
    println!("after={:?}", mutate_after_call());
    let tuple = (Cell::new(1u32),);
    cell_tuple_set(&tuple);
    println!("cell={}", tuple.0.get());
    let a = Heavy { text: "é".into(), n: 1 };
    let b = Heavy { text: "rust".into(), n: 2 };
    println!("pair={}:{}", local_pair(&a, &b), local_pair(&a, &a));
}
'''


@unittest.skipUnless(installed(), "pinned rust toolchain or blood is unavailable")
class TypedTupleParameters(unittest.TestCase):
    def test_tuple_parameter_mutations_match_rust(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            oracle_src = root / "oracle.rs"
            oracle_src.write_text(ORACLE)
            oracle_bin = root / "oracle-bin"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle_src, "-o", oracle_bin],
                check=True,
            )
            oracle = subprocess.run([oracle_bin], check=True, capture_output=True, text=True).stdout
            self.assertEqual(
                oracle,
                'before=("xb", 7)\nowned=("changed", 9)\nafter=(("ab", 1), 3)\ncell=3\npair=6:4\n',
            )

            src = root / "tuple_params.rs"
            src.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, src, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "read_ref_tuple",
                "mutate_before_call",
                "mutate_owned_param",
                "mutate_after_call",
                "local_pair",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertIsNotNone(items["cell_tuple_set"]["todo"])

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])

            (port / "behavior.blood").write_text('''namespace baport

test "tuple parameter mutations match Rust" {
    assert mutate_before_call() == ("xb", 7u32)
    assert mutate_owned_param(("orig", 2u32)) == ("changed", 9u32)
    assert mutate_after_call() == (("ab", 1u32), 3u32)
    let a = Heavy { text: "é".clone(), n: 1u32 }
    let b = Heavy { text: "rust".clone(), n: 2u32 }
    assert local_pair(a, b) == 6u64
    assert local_pair(a, a) == 4u64
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            self.assertIn("executed=1 passed=1", result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
