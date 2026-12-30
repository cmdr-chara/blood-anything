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

fn add(counter: &mut Counter, n: u32) -> usize {
    counter.value = counter.value * 10 + n;
    n as usize
}

pub fn pair(s: &str, a: usize, b: usize) -> Option<String> {
    s.get(a..b).map(str::to_string)
}

pub fn ranged(s: &str, range: std::ops::Range<usize>) -> Option<String> {
    s.get(range).map(str::to_string)
}

pub fn full(s: &str) -> Option<String> {
    s.get(..).map(str::to_string)
}

pub fn from(s: &str, a: usize) -> Option<String> {
    s.get(a..).map(str::to_string)
}

pub fn to(s: &str, b: usize) -> Option<String> {
    s.get(..b).map(str::to_string)
}

pub fn inclusive(s: &str, a: usize, b: usize) -> Option<String> {
    s.get(a..=b).map(str::to_string)
}

pub fn reversed_fields(counter: &mut Counter, s: &str) -> Option<String> {
    ({ add(counter, 3); s }).get(std::ops::Range {
        end: { add(counter, 2); 3 },
        start: { add(counter, 1); 1 },
    }).map(str::to_string)
}

pub fn owned(s: &str) -> Option<String> {
    let text = String::from(s);
    text.get(1..3).map(str::to_string)
}

pub fn bound_tuple(s: &str) -> Option<String> {
    use std::ops::Bound::*;
    s.get((Included(0usize), Excluded(1usize))).map(str::to_string)
}
'''

ORACLE = SOURCE + r'''
fn main() {
    let s = "aé🙂";
    assert_eq!(pair(s, 0, 1).as_deref(), Some("a"));
    assert_eq!(pair(s, 1, 3).as_deref(), Some("é"));
    assert_eq!(pair(s, 3, 7).as_deref(), Some("🙂"));
    assert_eq!(pair(s, 7, 7).as_deref(), Some(""));
    assert_eq!(pair(s, 1, 2), None);
    assert_eq!(pair(s, 2, 3), None);
    assert_eq!(pair(s, 4, 5), None);
    assert_eq!(pair(s, 3, 1), None);
    assert_eq!(pair(s, 0, 8), None);
    assert_eq!(ranged(s, 1..3).as_deref(), Some("é"));
    assert_eq!(full(s).as_deref(), Some(s));
    assert_eq!(full("").as_deref(), Some(""));
    assert_eq!(from(s, 3).as_deref(), Some("🙂"));
    assert_eq!(from(s, 7).as_deref(), Some(""));
    assert_eq!(from(s, 8), None);
    assert_eq!(to(s, 3).as_deref(), Some("aé"));
    assert_eq!(to(s, 7).as_deref(), Some(s));
    assert_eq!(to(s, 8), None);
    assert_eq!(inclusive(s, 1, 2).as_deref(), Some("é"));
    assert_eq!(inclusive(s, 1, 1), None);
    assert_eq!(inclusive(s, 6, 6), None);
    assert_eq!(inclusive(s, 0, 6).as_deref(), Some(s));
    assert_eq!(inclusive(s, 0, usize::MAX), None);
    let mut counter = Counter { value: 0 };
    assert_eq!(reversed_fields(&mut counter, s).as_deref(), Some("é"));
    assert_eq!(counter.value, 321);
    assert_eq!(owned(s).as_deref(), Some("é"));
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class StrGetUtf8(unittest.TestCase):
    def test_range_get(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            compile_result = subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", root / "oracle-bin"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compile_result.returncode, 0, compile_result.stderr)
            subprocess.run([root / "oracle-bin"], check=True)

            input_rs = root / "input.rs"
            input_rs.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, input_rs, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "pair",
                "ranged",
                "full",
                "from",
                "to",
                "inclusive",
                "reversed_fields",
                "owned",
            ]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIsNotNone(items["bound_tuple"]["todo"])

            (port / "str_get_test.blood").write_text(r'''namespace baport
test "utf8 range get" {
    assert pair("aé🙂", 0u64, 1u64) == Option<str>.Some("a")
    assert pair("aé🙂", 1u64, 3u64) == Option<str>.Some("é")
    assert pair("aé🙂", 3u64, 7u64) == Option<str>.Some("🙂")
    assert pair("aé🙂", 7u64, 7u64) == Option<str>.Some("")
    assert pair("aé🙂", 1u64, 2u64) == Option<str>.None
    assert pair("aé🙂", 2u64, 3u64) == Option<str>.None
    assert pair("aé🙂", 4u64, 5u64) == Option<str>.None
    assert pair("aé🙂", 3u64, 1u64) == Option<str>.None
    assert pair("aé🙂", 0u64, 8u64) == Option<str>.None
    assert ranged("aé🙂", (1u64, 3u64)) == Option<str>.Some("é")
    assert full("aé🙂") == Option<str>.Some("aé🙂")
    assert full("") == Option<str>.Some("")
    assert from("aé🙂", 3u64) == Option<str>.Some("🙂")
    assert from("aé🙂", 7u64) == Option<str>.Some("")
    assert from("aé🙂", 8u64) == Option<str>.None
    assert to("aé🙂", 3u64) == Option<str>.Some("aé")
    assert to("aé🙂", 7u64) == Option<str>.Some("aé🙂")
    assert to("aé🙂", 8u64) == Option<str>.None
    assert inclusive("aé🙂", 1u64, 2u64) == Option<str>.Some("é")
    assert inclusive("aé🙂", 1u64, 1u64) == Option<str>.None
    assert inclusive("aé🙂", 6u64, 6u64) == Option<str>.None
    assert inclusive("aé🙂", 0u64, 6u64) == Option<str>.Some("aé🙂")
    assert inclusive("aé🙂", 0u64, 18446744073709551615u64) == Option<str>.None
    let counter = Counter { value: 0u32 }
    assert reversed_fields(mut counter, "aé🙂") == Option<str>.Some("é")
    assert counter.value == 321u32
    assert owned("aé🙂") == Option<str>.Some("é")
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "str_get_test.blood"],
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
