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
class TypedTuplePatterns(unittest.TestCase):
    def test_noncopy_tuple_patterns_and_mutable_aliases_differentially(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "tuple.rs"
            source.write_text(r"""
pub struct Item(pub u64);

pub fn tuple_match_n(n: u64) -> u64 {
    let pair = (Some(Item(n % 5)), Some(Item(n % 3 + 10)));
    match pair {
        (Some(a), Some(b)) => a.0 + b.0,
        _ => 0,
    }
}

pub fn mutable_aliases_n(n: u64) -> u64 {
    let mut pair = (Item(n % 5), Item(n % 3 + 10));
    let (ref mut a, ref mut b) = pair;
    a.0 += 1;
    b.0 += 2;
    pair.0.0 * 100 + pair.1.0
}
""")
            port = root / "port"
            result = subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "10"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(functions["tuple_match_n"]["todo"])
            self.assertIsNone(functions["mutable_aliases_n"]["todo"])
            self.assertCountEqual(
                report["verified_symbols"], ["tuple_match_n", "mutable_aliases_n"]
            )
            self.assertEqual(report["verified_samples"], 20)
            check = subprocess.run(
                ["blood", "check"], cwd=port, capture_output=True, text=True
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)


if __name__ == "__main__":
    unittest.main()
