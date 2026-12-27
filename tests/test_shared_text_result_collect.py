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
pub fn borrowed_text<'a>(error: &'a str) -> Result<String, &'a str> {
    ['a', '1']
        .iter()
        .map(|c| if c.is_ascii_alphabetic() { Ok(*c) } else { Err(error) })
        .collect()
}

pub fn borrowed_vec<'a>(parts: &[u64], error: &'a str) -> Result<Vec<u64>, &'a str> {
    parts.iter()
        .map(|part| if *part == 0 { Err(error) } else { Ok(*part) })
        .collect()
}

pub fn borrowed_vec_count<'a>(parts: &[u64], error: &'a str, count: &mut u64) -> Result<Vec<u64>, &'a str> {
    parts.iter()
        .map(|part| {
            *count += 1;
            if *part == 0 { Err(error) } else { Ok(*part) }
        })
        .collect()
}
'''

ORACLE_MAIN = r'''
fn main() {
    let owned = String::from("borrowed failure");
    assert_eq!(borrowed_text(owned.as_str()), Err("borrowed failure"));
    assert_eq!(borrowed_vec(&[1, 0, 2], owned.as_str()), Err("borrowed failure"));
    assert_eq!(borrowed_vec(&[1, 2], owned.as_str()), Ok(vec![1, 2]));
    let mut count = 0;
    assert_eq!(borrowed_vec_count(&[1, 0, 2], owned.as_str(), &mut count), Err("borrowed failure"));
    assert_eq!(count, 2);
    count = 0;
    assert_eq!(borrowed_vec_count(&[1, 2], owned.as_str(), &mut count), Ok(vec![1, 2]));
    assert_eq!(count, 2);
}
'''


def installed():
    return shutil.which("rustup") and shutil.which("blood") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class SharedTextResultCollect(unittest.TestCase):
    def test_nonstatic_text_error_is_copied_and_short_circuits(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle-bin"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            ran = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)

            source = root / "input.rs"
            source.write_text(SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["borrowed_text"]["todo"])
            self.assertIsNone(items["borrowed_vec"]["todo"])
            self.assertIsNone(items["borrowed_vec_count"]["todo"])

            (port / "shared_text_error_test.blood").write_text('''namespace baport
test "shared text result errors" {
    assert match (try borrowed_text("borrowed failure")) {
        .Ok(_) => false,
        .Err(e) => e.value == "borrowed failure",
    }
    assert match (try borrowed_vec([1u64, 0u64, 2u64], "borrowed failure")) {
        .Ok(_) => false,
        .Err(e) => e.value == "borrowed failure",
    }
    assert match (try borrowed_vec([1u64, 2u64], "borrowed failure")) {
        .Ok(values) => values == [1u64, 2u64],
        .Err(_) => false,
    }
    let count: u64 = 0
    assert match (try borrowed_vec_count([1u64, 0u64, 2u64], "borrowed failure", mut count)) {
        .Ok(_) => false,
        .Err(e) => e.value == "borrowed failure",
    }
    assert count == 2
    count = 0
    assert match (try borrowed_vec_count([1u64, 2u64], "borrowed failure", mut count)) {
        .Ok(values) => values == [1u64, 2u64],
        .Err(_) => false,
    }
    assert count == 2
}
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
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "shared_text_error_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)
