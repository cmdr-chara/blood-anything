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
pub struct Counter {
    value: u32,
}

pub fn bump(counter: &mut Counter) -> char {
    counter.value += 1;
    if counter.value == 97 { 'a' } else { 'é' }
}

pub fn direct(c: char) -> String {
    String::from(c)
}

pub fn caller(c: char) -> String {
    direct(c)
}

pub fn effect(counter: &mut Counter) -> String {
    String::from(bump(counter))
}

pub fn from_string_ref(s: &String) -> String {
    String::from(s)
}
'''

ORACLE = SOURCE + r'''
fn main() {
    assert_eq!(direct('a'), "a");
    assert_eq!(direct('é'), "é");
    assert_eq!(direct('🙂'), "🙂");
    assert_eq!(caller('ß'), "ß");
    let mut counter = Counter { value: 96 };
    assert_eq!(effect(&mut counter), "a");
    assert_eq!(counter.value, 97);
    assert_eq!(effect(&mut counter), "é");
    assert_eq!(counter.value, 98);
    assert_eq!(from_string_ref(&"owned".to_string()), "owned");
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class StringFromChar(unittest.TestCase):
    def test_string_from_exact_char(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", root / "oracle-bin"],
                check=True,
            )
            subprocess.run([root / "oracle-bin"], check=True)

            input_rs = root / "input.rs"
            input_rs.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, input_rs, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["direct", "caller", "effect"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIsNotNone(items["from_string_ref"]["todo"])

            (port / "string_from_char_test.blood").write_text('''namespace baport
test "String from exact char" {
    assert direct(97u32) == "a"
    assert direct(233u32) == "é"
    assert direct(128578u32) == "🙂"
    assert caller(223u32) == "ß"
    let counter = Counter { value: 96u32 }
    let first = effect(mut counter)
    assert first == "a"
    assert counter.value == 97u32
    let second = effect(mut counter)
    assert second == "é"
    assert counter.value == 98u32
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "string_from_char_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)

            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
