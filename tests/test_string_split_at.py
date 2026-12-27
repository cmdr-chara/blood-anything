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
pub fn right_owned(s: String, i: usize) -> String {
    let (_, right) = s.split_at(i);
    right.to_string()
}

pub fn left_owned(s: String, i: usize) -> String {
    let (left, _) = s.split_at(i);
    left.to_string()
}

pub fn after_owned(s: String) -> usize {
    let (left, right) = s.split_at(1);
    s.len() * 100 + left.len() * 10 + right.len()
}

pub fn order_owned(s: String, calls: &mut u64) -> u64 {
    let text = { *calls = *calls * 10 + 1; s };
    let mid = { *calls = *calls * 10 + 2; 2usize };
    let (_, right) = text.split_at(mid);
    *calls = *calls * 10 + 3;
    right.len() as u64 + *calls
}
'''

ORACLE = SOURCE + r'''
fn main() {
    assert_eq!(right_owned("abcdef".to_string(), 2), "cdef");
    assert_eq!(left_owned("abcdef".to_string(), 2), "ab");
    assert_eq!(right_owned("é🦀".to_string(), 2), "🦀");
    assert_eq!(left_owned("é🦀".to_string(), 2), "é");
    assert_eq!(right_owned("".to_string(), 0), "");
    assert_eq!(after_owned("abcde".to_string()), 514);
    let mut calls = 0;
    assert_eq!(order_owned("abc".to_string(), &mut calls), 124);
    assert_eq!(calls, 123);
    assert!(std::panic::catch_unwind(|| right_owned("ab".to_string(), 3)).is_err());
    assert!(std::panic::catch_unwind(|| right_owned("é".to_string(), 1)).is_err());
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class StringSplitAt(unittest.TestCase):
    def test_split_at_owned_string_snapshots(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(SOURCE)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", root / "oracle-bin"],
                check=True,
            )
            subprocess.run([root / "oracle-bin"], check=True)

            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["right_owned", "left_owned", "after_owned", "order_owned"]:
                self.assertIsNone(items[name]["todo"], name)

            (port / "split_string_test.blood").write_text('''namespace baport
test "owned string split at" {
    assert right_owned(move "abcdef".clone(), 2) == "cdef"
    assert left_owned(move "abcdef".clone(), 2) == "ab"
    assert right_owned(move "é🦀".clone(), 2) == "🦀"
    assert left_owned(move "é🦀".clone(), 2) == "é"
    assert right_owned(move "".clone(), 0) == ""
    assert after_owned(move "abcde".clone()) == 514
    let calls: u64 = 0
    assert order_owned(move "abc".clone(), mut calls) == 124
    assert calls == 123
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "split_string_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)

            for test_name, call in [
                ("beyond end", 'let ignored = right_owned(move "ab".clone(), 3)'),
                ("utf8 boundary", 'let ignored = right_owned(move "é".clone(), 1)'),
            ]:
                test_file = port / "trap_test.blood"
                test_file.write_text(f'namespace baport\ntest "{test_name}" {{ {call} }}\n')
                trapped = subprocess.run(
                    ["blood", "test", "--engine", "native", "--db", root / f"trap-{test_name}.db", test_file],
                    cwd=port,
                    env=env,
                    capture_output=True,
                    text=True,
                )
                self.assertNotEqual(trapped.returncode, 0, test_name)
                self.assertIn("blood trap:", trapped.stdout + trapped.stderr, test_name)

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
