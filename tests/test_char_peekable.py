import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", Path(__file__).resolve().parents[2] / "clones" / "Rust"))
REAL_SOURCE = CHECKOUT / "src/dynamic_programming/is_subsequence.rs"

FIXTURE = r'''
pub fn repeated_peek(s: &str) -> u64 {
    let mut it = s.chars().peekable();
    let a = match it.peek() { Some(&c) => c as u64, None => 0 };
    let b = match it.peek() { Some(&c) => c as u64, None => 0 };
    let c = match it.next() { Some(c) => c as u64, None => 0 };
    let d = match it.next() { Some(c) => c as u64, None => 0 };
    a * 16777216 + b * 65536 + c * 256 + d
}

fn effect_text(order: &mut u64) -> &'static str {
    *order += 1;
    "é猫"
}

pub fn snapshot_once() -> u64 {
    let mut order = 0u64;
    let mut it = effect_text(&mut order).chars().peekable();
    let first = match it.peek() { Some(&c) => c as u32, None => 0 };
    let consumed = match it.next() { Some(c) => c as u32, None => 0 };
    order * 140000 + first as u64 * 300 + consumed as u64
}

pub fn peek_size(s: &str) -> usize {
    let mut it = s.chars().peekable();
    if it.peek().is_none() { return 0; }
    it.size_hint().0
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class CharPeekable(unittest.TestCase):
    def compare(self, source, calls, blocked):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            main = root / "main.rs"
            main.write_text(
                f"#[path = {json.dumps(str(source.resolve()))}] mod fixture;\nfn main() {{\n"
                + "".join(f'    println!("{{}}", fixture::{call});\n' for call in calls)
                + "}\n"
            )
            binary = root / "oracle"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", "-Adead_code", main, "-o", binary],
                check=True,
            )
            expected = subprocess.check_output([binary], text=True).splitlines()
            self.assertEqual(len(expected), len(calls))
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(
                {f["name"]: f["todo"] for f in report["functions"] if f["todo"]}, blocked
            )
            blood = ["namespace baport", 'test "peekable chars against Rust" {']
            for call, result in zip(calls, expected):
                suffix = "u64" if result.isdecimal() else ""
                blood.append(f"    assert {call} == {result}{suffix}")
            blood.append("}")
            (port / "charpeek_test.blood").write_text("\n".join(blood) + "\n")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            checked = subprocess.check_output(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port, env=env, text=True,
            )
            self.assertEqual(json.loads(checked)["diagnostics"], [])
            native = subprocess.check_output(
                ["blood", "test", "--engine", "native", "--db", root / "test.db"],
                cwd=port, env=env, text=True,
            )
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native)

    @unittest.skipUnless(REAL_SOURCE.is_file(), "requires the TheAlgorithms checkout")
    def test_real_is_subsequence(self):
        cases = [
            ("", "ahbgdc"), ("abc", "ahbgdc"), ("axc", "ahbgdc"), ("abc", ""),
            ("é猫", "xéyy猫"), ("猫é", "xéyy猫"), ("😀x", "a😀bx"), ("a😀", "a"),
            ("aaa", "aaaaa"), ("aBc", "abc"), ("hello world", "h e l l o   w o r l d"),
        ]
        calls = [
            f"is_subsequence({json.dumps(sub, ensure_ascii=False)}, {json.dumps(main, ensure_ascii=False)})"
            for sub, main in cases
        ]
        self.compare(REAL_SOURCE, calls, {})

    def test_cursor_effects(self):
        strings = ["", "a", "ab", "é猫", "😀x"]
        calls = [f"repeated_peek({json.dumps(s, ensure_ascii=False)})" for s in strings]
        calls.append("snapshot_once()")
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "fixture.rs"
            source.write_text(FIXTURE)
            self.compare(source, calls, {"peek_size": "unsupported char cursor operation"})
