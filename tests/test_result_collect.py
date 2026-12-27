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
#[derive(Debug, PartialEq)]
pub enum Bad {
    Bad,
}

pub fn counted(s: &str, calls: &mut u64) -> Result<String, Bad> {
    s.chars()
        .map(|c| {
            *calls += 1;
            if c.is_alphabetic() {
                Ok(c)
            } else {
                Err(Bad::Bad)
            }
        })
        .collect()
}

pub fn filtered(s: &str) -> Result<String, Bad> {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| {
            if c.is_alphabetic() {
                Ok(c.to_ascii_lowercase())
            } else {
                Err(Bad::Bad)
            }
        })
        .collect()
}

pub fn generic_error<E: Clone>(s: &str, err: E) -> Result<String, E> {
    s.chars()
        .map(|c| if c.is_alphabetic() { Ok(c) } else { Err(err.clone()) })
        .collect()
}
'''

ORACLE = SOURCE + r'''
fn main() {
    let mut calls = 0;
    assert_eq!(counted("abc", &mut calls).as_deref(), Ok("abc"));
    assert_eq!(calls, 3);
    calls = 0;
    assert_eq!(counted("ab!cd", &mut calls), Err(Bad::Bad));
    assert_eq!(calls, 3);
    assert_eq!(filtered("Madam Curie").as_deref(), Ok("madamcurie"));
    assert_eq!(filtered("hello!"), Err(Bad::Bad));
    assert_eq!(generic_error("ab", 9u8).as_deref(), Ok("ab"));
    assert_eq!(generic_error("ab!cd", 9u8), Err(9u8));
}
'''

PIECES = r'''
pub fn pieces() -> Result<String, ()> {
    ["a", "b"].iter().map(|piece| Ok(*piece)).collect()
}
'''

BORROWED_ERROR = r'''
pub fn borrowed<'a>(error: &'a str) -> Result<String, &'a str> {
    ['a'].iter().map(|c| if c.is_ascii_alphabetic() { Ok(*c) } else { Err(error) }).collect()
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ResultCollect(unittest.TestCase):
    def translate(self, root: Path, source: str, name: str) -> Path:
        input_rs = root / f"{name}.rs"
        input_rs.write_text(source)
        port = root / f"{name}-port"
        subprocess.run([*CLI, input_rs, port], check=True)
        return port

    def test_result_collect_short_circuits_and_preserves_error(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", root / "oracle-bin"],
                check=True,
            )
            subprocess.run([root / "oracle-bin"], check=True)

            port = self.translate(root, SOURCE, "input")
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["counted", "filtered", "generic_error"]:
                self.assertIsNone(items[name]["todo"], name)

            (port / "result_collect_test.blood").write_text('''namespace baport
test "result collect short circuit" {
    let calls: u64 = 0
    let good = try counted("abc", mut calls)
    assert match good { .Ok(text) => text == "abc", .Err(_) => false }
    assert calls == 3
    calls = 0
    let bad = try counted("ab!cd", mut calls)
    assert match bad { .Ok(_) => false, .Err(_) => true }
    assert calls == 3
    assert match (try filtered("Madam Curie")) { .Ok(text) => text == "madamcurie", .Err(_) => false }
    assert match (try filtered("hello!")) { .Ok(_) => false, .Err(_) => true }
    let direct_ok = generic_error<u8>("ab", 9u8)
    assert match direct_ok { .Ok(text) => text == "ab", .Err(_) => false }
    let direct_bad = generic_error<u8>("ab!cd", 9u8)
    assert match direct_bad { .Ok(_) => false, .Err(err) => err == 9 }
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "result_collect_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)

            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    def test_unsupported_result_collect_shapes_stay_todo(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for name, source in [("pieces", PIECES), ("borrowed", BORROWED_ERROR)]:
                port = self.translate(root, source, name)
                report = json.loads((port / "translation.json").read_text())
                item = report["functions"][0]
                self.assertIsNotNone(item["todo"], item)
                self.assertIn("collect result", item["todo"], item)


if __name__ == "__main__":
    unittest.main()
