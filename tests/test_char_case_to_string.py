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

SOURCE = r"""
pub fn upper(c: char) -> String {
    c.to_uppercase().to_string()
}

pub fn lower(c: char) -> String {
    c.to_lowercase().to_string()
}

pub fn effect_upper(n: u32) -> (u32, String) {
    fn next(n: u32) -> char {
        char::from_u32(n + 97).unwrap_or('x')
    }
    (n, next(n).to_uppercase().to_string())
}

pub fn caller() -> String {
    upper('ß')
}

pub fn indirect(c: char) -> String {
    let iter = c.to_uppercase();
    iter.to_string()
}
"""


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class CharCaseToString(unittest.TestCase):
    def test_display_of_case_mapping_iterators(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ("upper", "lower", "effect_upper", "next", "caller"):
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(
                items["indirect"]["todo"],
                "method std::char::methods::<impl char>::to_uppercase",
            )

            oracle = root / "oracle.rs"
            oracle.write_text(
                '#[path = "' + str(source).replace('\\', '\\\\') + '"]\n'
                "mod fixture;\n"
                "fn main() {\n"
                " for c in ['a','ß','ﬁ','Σ','İ','I','Ǆ','\\0','\\u{10ffff}','σ'] {\n"
                '  println!("{} {:?} {:?}",c as u32,fixture::upper(c),fixture::lower(c));\n'
                " }\n"
                ' println!("effect {:?}",fixture::effect_upper(2));\n'
                ' println!("caller {:?}",fixture::caller());\n'
                "}\n"
            )
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            self.assertEqual(
                subprocess.check_output(binary, text=True),
                "97 \"A\" \"a\"\n"
                "223 \"SS\" \"ß\"\n"
                "64257 \"FI\" \"ﬁ\"\n"
                "931 \"Σ\" \"σ\"\n"
                "304 \"İ\" \"i\\u{307}\"\n"
                "73 \"I\" \"i\"\n"
                "452 \"Ǆ\" \"ǆ\"\n"
                "0 \"\\0\" \"\\0\"\n"
                "1114111 \"\\u{10ffff}\" \"\\u{10ffff}\"\n"
                "963 \"Σ\" \"σ\"\n"
                "effect (2, \"C\")\n"
                "caller \"SS\"\n",
            )

            (port / "case_test.blood").write_text(r"""namespace baport

test "char case display strings" {
    assert upper(97u32) == "A"
    assert upper(223u32) == "SS"
    assert upper(64257u32) == "FI"
    assert upper(931u32) == "Σ"
    assert upper(304u32) == "İ"
    assert upper(73u32) == "I"
    assert upper(452u32) == "Ǆ"
    assert upper(0u32) == "\u{0}"
    assert upper(1114111u32) == "\u{10ffff}"
    assert upper(963u32) == "Σ"
    assert lower(97u32) == "a"
    assert lower(223u32) == "ß"
    assert lower(64257u32) == "ﬁ"
    assert lower(931u32) == "σ"
    assert lower(304u32) == "i\u{307}"
    assert lower(73u32) == "i"
    assert lower(452u32) == "ǆ"
    assert lower(0u32) == "\u{0}"
    assert lower(1114111u32) == "\u{10ffff}"
    assert lower(963u32) == "σ"
    assert effect_upper(2u32) == (2u32, "C")
    assert caller() == "SS"
}
""")
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check_db = root / "check-db"
            check = subprocess.run(
                ["blood", "--db", str(check_db), "check", "--json", "--all-errors"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout).get("diagnostics", []), [])
            test_db = root / "test-db"
            runtime = subprocess.run(
                ["blood", "--db", str(test_db), "test", "--engine", "native", "case_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)


if __name__ == "__main__":
    unittest.main()
