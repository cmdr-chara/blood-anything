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
class ParseIfLet(unittest.TestCase):
    def test_if_let_ok_discards_unavailable_error(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "parse_if.rs"
            source.write_text(r'''
pub fn score(s: &str) -> i64 {
    if let Ok(number) = s.parse::<i64>() {
        number.wrapping_add(1)
    } else {
        -100
    }
}
pub fn err_payload_used(s: &str) -> bool {
    if let Err(error) = s.parse::<i64>() {
        error.kind() == &std::num::IntErrorKind::Empty
    } else {
        false
    }
}
''')
            oracle = root / "oracle.rs"
            oracle.write_text(r'''
fn score(s: &str) -> i64 {
    if let Ok(number) = s.parse::<i64>() { number.wrapping_add(1) } else { -100 }
}
fn main() {
    for s in ["", "0", "-1", "+17", "9223372036854775807", "-9223372036854775808", "9223372036854775808", "12x", " 1"] {
        println!("{s}\t{}", score(s));
    }
}
''')
            binary = root / "oracle"
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", oracle, "-o", binary], check=True)
            rows = subprocess.check_output([binary], text=True).splitlines()
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True, text=True)
            report = json.loads((port / "translation.json").read_text())
            score = next(item for item in report["functions"] if item["name"] == "score")
            self.assertIsNone(score["todo"])
            err = next(item for item in report["functions"] if item["name"] == "err_payload_used")
            self.assertIsNotNone(err["todo"])
            lines = ['test "if-let numeric parse" {']
            for row in rows:
                text, expected = row.split("\t")
                escaped = text.replace('\\', '\\\\').replace('"', '\\"')
                lines.append(f'    assert baport.score("{escaped}") == {expected}')
            lines.append("}")
            test = port / "parse_if_test.blood"
            test.write_text("\n".join(lines) + "\n")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)


if __name__ == "__main__":
    unittest.main()
