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
pub fn direct_next(s: &str) -> Option<char> {
    let mut chars = s.chars();
    chars.next()
}

pub fn both_ends(s: &str) -> bool {
    let mut chars = s.chars();
    while let (Some(c1), Some(c2)) = (chars.next(), chars.next_back()) {
        if c1 != c2 {
            return false;
        }
    }
    true
}

pub fn pair_codes(s: &str) -> u64 {
    let mut out = 0u64;
    let mut chars = s.chars();
    while let (Some(front), Some(back)) = (chars.next(), chars.next_back()) {
        out = out * 1000 + front as u64 * 100 + back as u64;
    }
    out
}

pub fn filtered_palindrome(s: &str) -> bool {
    let mut chars = s
        .chars()
        .filter(|c| c.is_alphanumeric())
        .map(|c| c.to_ascii_lowercase());
    while let (Some(c1), Some(c2)) = (chars.next(), chars.next_back()) {
        if c1 != c2 {
            return false;
        }
    }
    true
}

pub fn mapped_sum(s: &str) -> u64 {
    let mut total = 0u64;
    let mut chars = s.chars().map(|c| c as u32);
    while let (Some(front), Some(back)) = (chars.next(), chars.next_back()) {
        total += front as u64 * 10 + back as u64;
    }
    total
}

pub fn lazy_reverse(binary_num: String) -> String {
    let bits = binary_num.chars();
    bits.rev().collect()
}

pub fn temporary_next(s: String) -> Option<char> {
    s.chars().next()
}
'''

ORACLE = SOURCE + r'''
fn main() {
    assert_eq!(direct_next("abc"), Some('a'));
    assert!(both_ends("aba"));
    assert!(both_ends(""));
    assert!(both_ends("!!!"));
    assert!(!both_ends("abc"));
    assert_eq!(pair_codes("abcd"), 9809899);
    assert_eq!(pair_codes("abc"), 9799);
    assert!(filtered_palindrome("A man, a plan, a canal: Panama"));
    assert!(!filtered_palindrome("0P"));
    assert_eq!(mapped_sum("abcd"), 1070 + 1079);
    assert_eq!(lazy_reverse("abc".to_string()), "cba");
    assert_eq!(temporary_next("xy".to_string()), Some('x'));
}
'''

CAPTURED = r'''
pub fn captured(s: &str, needle: char) -> bool {
    let mut chars = s.chars().filter(|c| *c == needle);
    matches!(chars.next(), Some(_))
}
'''

EFFECTFUL = r'''
pub fn effectful(s: &str, calls: &mut u64) -> bool {
    let mut chars = s.chars().filter(|c| {
        *calls += 1;
        c.is_alphanumeric()
    });
    matches!(chars.next(), Some(_))
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class CharsSnapshot(unittest.TestCase):
    def translate(self, root: Path, source: str, name: str) -> Path:
        input_rs = root / f"{name}.rs"
        input_rs.write_text(source)
        port = root / f"{name}-port"
        subprocess.run([*CLI, input_rs, port], check=True, stdout=subprocess.DEVNULL)
        return port

    def test_double_ended_chars_snapshots_match_rust(self):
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
            for name in [
                "direct_next",
                "both_ends",
                "pair_codes",
                "filtered_palindrome",
                "mapped_sum",
                "lazy_reverse",
                "temporary_next",
            ]:
                self.assertIsNone(items[name]["todo"], name)

            (port / "chars_snapshot_test.blood").write_text('''namespace baport
test "double ended chars snapshots" {
    assert direct_next("abc") == Option<u32>.Some(97)
    assert both_ends("aba")
    assert both_ends("")
    assert both_ends("!!!")
    assert !both_ends("abc")
    assert pair_codes("abcd") == 9809899
    assert pair_codes("abc") == 9799
    assert filtered_palindrome("A man, a plan, a canal: Panama")
    assert !filtered_palindrome("0P")
    assert mapped_sum("abcd") == 2149
    assert lazy_reverse(move "abc") == "cba"
    assert temporary_next(move "xy") == Option<u32>.Some(120)
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "chars_snapshot_test.blood"],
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

    def test_captured_or_effectful_filters_stay_todo(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for name, source in [("captured", CAPTURED), ("effectful", EFFECTFUL)]:
                port = self.translate(root, source, name)
                report = json.loads((port / "translation.json").read_text())
                item = report["functions"][0]
                self.assertIsNotNone(item["todo"], item)


if __name__ == "__main__":
    unittest.main()
