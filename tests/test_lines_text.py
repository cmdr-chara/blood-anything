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

fn source<'a>(counter: &mut Counter, input: &'a str) -> &'a str {
    counter.value += 1;
    input
}

pub fn all(s: &str) -> Vec<&str> {
    s.lines().collect()
}

pub fn collect_nonempty(s: &str) -> Vec<String> {
    s.lines().filter(|line| !line.is_empty()).map(str::to_string).collect()
}

pub fn nonempty_borrowed(s: &str) -> Vec<&str> {
    s.lines().filter(|line| !line.is_empty()).collect()
}

pub fn all_effect<'a>(counter: &mut Counter, s: &'a str) -> Vec<&'a str> {
    source(counter, s).lines().collect()
}

pub fn sum_lens(s: &str) -> usize {
    let mut n = 0;
    for line in s.lines() {
        n += line.len();
    }
    n
}

pub fn first_two(s: &str) -> Vec<String> {
    s.lines().take(2).map(str::to_string).collect()
}

pub fn source_effect(counter: &mut Counter, s: &str) -> Vec<String> {
    source(counter, s).lines().filter(|line| !line.is_empty()).map(str::to_string).collect()
}

pub fn count_lines(s: &str) -> usize {
    s.lines().count()
}

pub fn first_line(s: &str) -> Option<&str> {
    s.lines().next()
}

pub fn last_line(s: &str) -> Option<&str> {
    s.lines().last()
}

pub fn second_line(s: &str) -> Option<&str> {
    s.lines().nth(1)
}

pub fn back_line(s: &str) -> Option<&str> {
    s.lines().next_back()
}

pub fn nth_back_line(s: &str) -> Option<&str> {
    s.lines().nth_back(1)
}

pub fn stored(s: &str) -> Option<&str> {
    let mut it = s.lines();
    it.next()
}
'''

ORACLE = SOURCE + r'''
fn main() {
    let sample = "a\n\nb\r\nc\rd\r\nlast";
    assert_eq!(all(sample), vec!["a", "", "b", "c\rd", "last"]);
    assert_eq!(collect_nonempty(sample), vec!["a", "b", "c\rd", "last"]);
    assert_eq!(nonempty_borrowed(sample), vec!["a", "b", "c\rd", "last"]);
    assert_eq!(sum_lens(sample), 9);
    assert_eq!(first_two("a\n\nb"), vec!["a", ""]);
    assert_eq!(first_two(""), Vec::<String>::new());
    assert_eq!(first_two("\n"), vec![""]);
    assert_eq!(first_two("a\r"), vec!["a\r"]);
    assert_eq!(first_two("a\rb"), vec!["a\rb"]);
    assert_eq!(first_two("é🙂\r\n猫\n"), vec!["é🙂", "猫"]);
    assert_eq!(collect_nonempty(""), Vec::<String>::new());
    assert_eq!(collect_nonempty("\n"), Vec::<String>::new());
    assert_eq!(collect_nonempty("\r\n"), Vec::<String>::new());
    assert_eq!(count_lines(sample), 5);
    assert_eq!(count_lines(""), 0);
    assert_eq!(first_line(sample).as_deref(), Some("a"));
    assert_eq!(first_line(""), None);
    assert_eq!(last_line(sample).as_deref(), Some("last"));
    assert_eq!(last_line("a\n").as_deref(), Some("a"));
    assert_eq!(second_line(sample).as_deref(), Some(""));
    assert_eq!(second_line("a"), None);
    assert_eq!(back_line(sample).as_deref(), Some("last"));
    assert_eq!(back_line("a\r").as_deref(), Some("a\r"));
    assert_eq!(nth_back_line(sample).as_deref(), Some("c\rd"));
    assert_eq!(nth_back_line("a"), None);
    let mut counter = Counter { value: 0 };
    assert_eq!(source_effect(&mut counter, "x\n\ny"), vec!["x", "y"]);
    assert_eq!(counter.value, 1);
    let mut counter = Counter { value: 0 };
    assert_eq!(all_effect(&mut counter, "x\n\r\ny"), vec!["x", "", "y"]);
    assert_eq!(counter.value, 1);
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class LinesText(unittest.TestCase):
    def test_lines(self):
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
                "all",
                "collect_nonempty",
                "nonempty_borrowed",
                "sum_lens",
                "first_two",
                "source_effect",
                "all_effect",
                "count_lines",
                "first_line",
                "last_line",
                "second_line",
                "back_line",
                "nth_back_line",
            ]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIsNotNone(items["stored"]["todo"])

            (port / "lines_test.blood").write_text(r'''namespace baport
test "str lines exact" {
    assert all("a\n\nb\r\nc\rd\r\nlast") == ["a", "", "b", "c\rd", "last"]
    assert collect_nonempty("a\n\nb\r\nc\rd\r\nlast") == ["a", "b", "c\rd", "last"]
    assert nonempty_borrowed("a\n\nb\r\nc\rd\r\nlast") == ["a", "b", "c\rd", "last"]
    assert sum_lens("a\n\nb\r\nc\rd\r\nlast") == 9u64
    assert first_two("a\n\nb") == ["a", ""]
    assert first_two("") == []
    assert first_two("\n") == [""]
    assert first_two("a\r") == ["a\r"]
    assert first_two("a\rb") == ["a\rb"]
    assert first_two("é🙂\r\n猫\n") == ["é🙂", "猫"]
    assert collect_nonempty("") == []
    assert collect_nonempty("\n") == []
    assert collect_nonempty("\r\n") == []
    assert count_lines("a\n\nb\r\nc\rd\r\nlast") == 5u64
    assert count_lines("") == 0u64
    assert first_line("a\n\nb\r\nc\rd\r\nlast") == Option<str>.Some("a")
    assert first_line("") == Option<str>.None
    assert last_line("a\n\nb\r\nc\rd\r\nlast") == Option<str>.Some("last")
    assert last_line("a\n") == Option<str>.Some("a")
    assert second_line("a\n\nb\r\nc\rd\r\nlast") == Option<str>.Some("")
    assert second_line("a") == Option<str>.None
    assert back_line("a\n\nb\r\nc\rd\r\nlast") == Option<str>.Some("last")
    assert back_line("a\r") == Option<str>.Some("a\r")
    assert nth_back_line("a\n\nb\r\nc\rd\r\nlast") == Option<str>.Some("c\rd")
    assert nth_back_line("a") == Option<str>.None
    let counter = Counter { value: 0u32 }
    assert source_effect(mut counter, "x\n\ny") == ["x", "y"]
    assert counter.value == 1u32
    let direct = Counter { value: 0u32 }
    assert all_effect(mut direct, "x\n\r\ny") == ["x", "", "y"]
    assert direct.value == 1u32
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "lines_test.blood"],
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
