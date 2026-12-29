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

fn add(counter: &mut Counter, n: u32) {
    counter.value = counter.value * 10 + n;
}

pub fn parse_spawn(value: &str) -> Option<(i32, i32, i32)> {
    let mut coordinates = value.split(',');
    let x = coordinates.next()?.trim().parse().ok()?;
    let y = coordinates.next()?.trim().parse().ok()?;
    let z = coordinates.next()?.trim().parse().ok()?;
    coordinates.next().is_none().then_some((x, y, z))
}

pub fn string_parts(value: &str) -> Option<(String, String, bool)> {
    let mut parts = value.split("é🙂");
    let first = parts.next()?.to_string();
    let second = parts.next()?.to_string();
    Some((first, second, parts.next().is_none()))
}

pub fn receiver_effect(counter: &mut Counter, value: &str) -> bool {
    let mut parts = { add(counter, 7); value }.split(',');
    parts.next().is_some()
}

pub fn independent(a: &str, b: &str) -> Option<(String, String)> {
    let mut left = a.split(',');
    let mut right = b.split(',');
    let first = left.next()?.to_string();
    let second = right.next()?.to_string();
    Some((first, second))
}

pub fn bad_collect(value: &str) -> usize {
    let mut it = value.split(',');
    let _ = it.next();
    it.count()
}

pub fn words(value: &str, counter: &mut Counter) -> Option<(String, String, bool)> {
    let mut parts = { add(counter, 3); value }.split_whitespace();
    let first = parts.next()?.to_owned();
    let second = parts.next()?.to_owned();
    Some((first, second, parts.next().is_none() && parts.next().is_none()))
}
'''

ORACLE = SOURCE + r'''
fn main() {
    assert_eq!(parse_spawn("1,2,3"), Some((1, 2, 3)));
    assert_eq!(parse_spawn(" 1 , -2 , +3 "), Some((1, -2, 3)));
    assert_eq!(parse_spawn("\u{2003}4\u{2003},5,6"), Some((4, 5, 6)));
    assert_eq!(parse_spawn("1,2"), None);
    assert_eq!(parse_spawn("1,2,3,4"), None);
    assert_eq!(parse_spawn("1,x,3"), None);
    assert_eq!(parse_spawn(""), None);
    assert_eq!(parse_spawn("2147483648,2,3"), None);
    assert_eq!(
        string_parts("aé🙂b").as_ref().map(|(a, b, end)| (a.as_str(), b.as_str(), *end)),
        Some(("a", "b", true))
    );
    assert_eq!(
        string_parts("é🙂xé🙂").as_ref().map(|(a, b, end)| (a.as_str(), b.as_str(), *end)),
        Some(("", "x", false))
    );
    let mut counter = Counter { value: 0 };
    assert!(receiver_effect(&mut counter, "x"));
    assert_eq!(counter.value, 7);
    assert_eq!(words(" \tα\u{2003}\u{a0}b  ", &mut counter), Some(("α".into(), "b".into(), true)));
    assert_eq!(words("ab c d", &mut counter), Some(("ab".into(), "c".into(), false)));
    assert_eq!(words("\u{3000}", &mut counter), None);
    assert_eq!(counter.value, 7333);
    assert_eq!(independent("a,b", "x,y").as_ref().map(|(a, b)| (a.as_str(), b.as_str())), Some(("a", "x")));
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class SplitCursor(unittest.TestCase):
    def test_stored_split_cursor(self):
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
            for name in ["parse_spawn", "string_parts", "receiver_effect", "independent", "words"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIsNotNone(items["bad_collect"]["todo"])

            (port / "split_cursor_test.blood").write_text('''namespace baport
test "stored split cursor" {
    assert match parse_spawn("1,2,3") { .Some(t) => t.0 == 1i32 && t.1 == 2i32 && t.2 == 3i32, .None => false }
    assert match parse_spawn(" 1 , -2 , +3 ") { .Some(t) => t.0 == 1i32 && t.1 == -2i32 && t.2 == 3i32, .None => false }
    assert match parse_spawn("\\u{2003}4\\u{2003},5,6") { .Some(t) => t.0 == 4i32 && t.1 == 5i32 && t.2 == 6i32, .None => false }
    assert match parse_spawn("1,2") { .Some(_) => false, .None => true }
    assert match parse_spawn("1,2,3,4") { .Some(_) => false, .None => true }
    assert match parse_spawn("1,x,3") { .Some(_) => false, .None => true }
    assert match parse_spawn("") { .Some(_) => false, .None => true }
    assert match parse_spawn("2147483648,2,3") { .Some(_) => false, .None => true }

    assert match string_parts("aé🙂b") { .Some(t) => t.0 == "a" && t.1 == "b" && t.2, .None => false }
    assert match string_parts("é🙂xé🙂") { .Some(t) => t.0 == "" && t.1 == "x" && t.2 == false, .None => false }

    let counter = Counter { value: 0u32 }
    assert receiver_effect(mut counter, "x")
    assert counter.value == 7u32
    assert match words(" \\tα\\u{2003}\\u{a0}b  ", mut counter) { .Some(t) => t.0 == "α" && t.1 == "b" && t.2, .None => false }
    assert match words("ab c d", mut counter) { .Some(t) => t.0 == "ab" && t.1 == "c" && !t.2, .None => false }
    assert match words("\\u{3000}", mut counter) { .Some(_) => false, .None => true }
    assert counter.value == 7333u32
    assert match independent("a,b", "x,y") { .Some(t) => t.0 == "a" && t.1 == "x", .None => false }
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "split_cursor_test.blood"],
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
