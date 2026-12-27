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


SOURCE = r"""
pub fn entity_kind(ent: &str) -> u32 {
    match ent {
        "lt" => 1,
        _ if ent.starts_with('#') => 2,
        _ if ent.starts_with('x') => 3,
        _ if ent.starts_with('\n') => 4,
        _ if ent.starts_with('🙂') => 5,
        _ => 6,
    }
}

"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TextGuardCharLiterals(unittest.TestCase):
    def test_literal_char_patterns_in_guards(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "input.rs"
            source.write_text(SOURCE)
            port = Path(tmp) / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["rust"]: f["todo"] for f in report["functions"] if f["todo"]}
            self.assertNotIn("entity_kind", todos)
            (port / "guard_test.blood").write_text(r'''namespace baport
test "char literal guard patterns" {
    assert entity_kind("lt") == 1u32
    assert entity_kind("#65") == 2u32
    assert entity_kind("x41") == 3u32
    assert entity_kind("\u{a}") == 4u32
    assert entity_kind("🙂") == 5u32
    assert entity_kind("amp") == 6u32
    assert entity_kind("") == 6u32
}
''')
            db = Path(tmp) / "blood.db"
            subprocess.run(["blood", "check", "--json", "--all-errors", "--db", str(db)], cwd=port, check=True, stdout=subprocess.DEVNULL)
            test_db = Path(tmp) / "test.db"
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(test_db), "guard_test.blood"],
                cwd=port,
                check=True,
                text=True,
                capture_output=True,
                env={"PATH": subprocess.os.environ["PATH"], "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertIn("executed=1 passed=1", result.stdout)
            negative_source = Path(tmp) / "negative.rs"
            negative_source.write_text("""
pub fn dynamic(ent: &str, c: char) -> u32 {
    match ent {
        _ if ent.starts_with(c) => 1,
        _ => 2,
    }
}
""")
            negative_port = Path(tmp) / "negative-port"
            subprocess.run([*CLI, negative_source, negative_port], check=True, stdout=subprocess.DEVNULL)
            negative_db = Path(tmp) / "negative.db"
            negative = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", str(negative_db)],
                cwd=negative_port,
                text=True,
                capture_output=True,
            )
            self.assertNotEqual(negative.returncode, 0)
            self.assertIn("invalid_pattern_guard", negative.stdout + negative.stderr)
