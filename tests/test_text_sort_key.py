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
pub fn sort_lower(mut xs: Vec<String>) -> Vec<String> {
    xs.sort_by_key(|x| x.to_lowercase());
    xs
}

pub fn sort_borrowed(mut xs: Vec<&str>) -> Vec<String> {
    xs.sort_by_key(|x| *x);
    xs.iter().map(|x| x.to_string()).collect()
}

pub fn sort_clone_key(xs: &mut [String]) {
    xs.sort_by_key(|x| x.clone());
}

pub fn eq_order(calls: &mut u64) -> bool {
    {
        *calls = *calls * 10 + 1;
        String::from("a")
    }
    .eq({
        *calls = *calls * 10 + 2;
        "a"
    }) && *calls == 12
}

pub fn eq_cross(s: String, t: &str) -> bool {
    s.eq(&t) && s.len() > 0
}

pub fn eq_direct(s: &str, t: &str) -> bool {
    s.eq(t)
}
'''

ORACLE = SOURCE + r'''
fn main() {
    let mut lower = vec!["bB".to_string(), "Aa".to_string(), "aa".to_string(), "zz".to_string(), "A".to_string()];
    lower = sort_lower(lower);
    assert_eq!(lower, vec!["A", "Aa", "aa", "bB", "zz"]);
    assert_eq!(sort_borrowed(vec!["b", "A", "a", "B"]), vec!["A", "B", "a", "b"]);
    let mut cloned = vec!["bb".to_string(), "A".to_string(), "a".to_string(), "B".to_string()];
    sort_clone_key(&mut cloned);
    assert_eq!(cloned, vec!["A", "B", "a", "bb"]);
    let mut calls = 0;
    assert!(eq_order(&mut calls));
    assert_eq!(calls, 12);
    assert!(eq_cross("abc".to_string(), "abc"));
    assert!(!eq_cross("abc".to_string(), "abd"));
    assert!(eq_direct("é", "é"));
    assert!(!eq_direct("é", "e"));
}
'''

OPTIONAL_KEY = r'''
pub fn optional_text_key(xs: &mut [String]) {
    xs.sort_by_key(|x| if x.is_empty() { None } else { Some(x.clone()) });
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TextSortKey(unittest.TestCase):
    def test_text_keys_and_borrowing_eq(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", root / "oracle-bin"],
                check=True,
            )
            subprocess.run([root / "oracle-bin"], check=True)

            source = root / "input.rs"
            source.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["sort_lower", "sort_borrowed", "sort_clone_key", "eq_order", "eq_cross", "eq_direct"]:
                self.assertIsNone(items[name]["todo"], name)

            (port / "text_sort_test.blood").write_text('''namespace baport
test "text sort keys stable and exact" {
    let lower: Vec<str> = ["bB", "Aa", "aa", "zz", "A"]
    assert sort_lower(move lower) == ["A", "Aa", "aa", "bB", "zz"]
    let borrowed: Vec<str> = ["b", "A", "a", "B"]
    assert sort_borrowed(move borrowed) == ["A", "B", "a", "b"]
    let cloned: Vec<str> = ["bb", "A", "a", "B"]
    sort_clone_key(mut cloned)
    assert cloned == ["A", "B", "a", "bb"]
}
test "text eq borrows operands in order" {
    let calls: u64 = 0
    assert eq_order(mut calls)
    assert calls == 12
    assert eq_cross(move "abc".clone(), "abc")
    assert !eq_cross(move "abc".clone(), "abd")
    assert eq_direct("é", "é")
    assert !eq_direct("é", "e")
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "text_sort_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=2 passed=2 failed=0", native.stdout + native.stderr)

            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    def test_optional_text_key_stays_todo(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(OPTIONAL_KEY)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            item = report["functions"][0]
            self.assertEqual(item["todo"], "sort key", item)


if __name__ == "__main__":
    unittest.main()
