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
    it.size_hint().0
}
'''


def run(command, cwd):
    return subprocess.run(command, cwd=cwd, capture_output=True, text=True)


def compile_rlib(source, root, crate):
    library = root / f"lib{crate}.rlib"
    result = run(
        ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", "--crate-type", "rlib", source, "-o", library],
        root,
    )
    return result, library


def compile_oracle(root, crate, library, main):
    main_rs = root / "main.rs"
    main_rs.write_text(main)
    binary = root / "oracle"
    result = run(
        ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", main_rs, "--extern", f"{crate}={library}", "-o", binary],
        root,
    )
    return result, binary


@unittest.skipUnless(installed() and REAL_SOURCE.is_file(), "requires Blood, pinned rustc-dev and the TheAlgorithms checkout")
class CharPeekable(unittest.TestCase):
    def test_real_is_subsequence_and_cursor_effects(self):
        cases = [
            ("", "ahbgdc"), ("abc", "ahbgdc"), ("axc", "ahbgdc"), ("abc", ""),
            ("é猫", "xéyy猫"), ("猫é", "xéyy猫"), ("😀x", "a😀bx"), ("a😀", "a"),
            ("aaa", "aaaaa"), ("aBc", "abc"), ("hello world", "h e l l o   w o r l d"),
        ]
        strings = ["", "a", "ab", "é猫", "😀x"]
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle_root = root / "oracle"
            oracle_root.mkdir()
            result, library = compile_rlib(REAL_SOURCE, oracle_root, "is_subsequence")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            main_lines = ["use is_subsequence::is_subsequence;", "fn main() {"]
            for sub, main in cases:
                main_lines.append(f"    println!(\"{{}}\", is_subsequence({json.dumps(sub, ensure_ascii=False)}, {json.dumps(main, ensure_ascii=False)}));")
            main_lines.append("}")
            result, binary = compile_oracle(oracle_root, "is_subsequence", library, "\n".join(main_lines) + "\n")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            oracle_run = run([binary], oracle_root)
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            expected = [line == "true" for line in oracle_run.stdout.splitlines()]
            self.assertEqual(len(expected), len(cases))

            port = root / "real-port"
            translated = run([*CLI, REAL_SOURCE, port], root)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["is_subsequence"]["todo"])
            blood = ["namespace baport", 'test "real is_subsequence chars peekable" {']
            for (sub, main), value in zip(cases, expected):
                blood.append(
                    f"    assert is_subsequence({json.dumps(sub, ensure_ascii=False)}, {json.dumps(main, ensure_ascii=False)}) == {str(value).lower()}"
                )
            blood.append("}")
            test = port / "is_subsequence_test.blood"
            test.write_text("\n".join(blood) + "\n")
            env = {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "real-test-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)

            fixture_root = root / "fixture"
            fixture_root.mkdir()
            fixture_rs = fixture_root / "fixture.rs"
            fixture_rs.write_text(FIXTURE)
            result, library = compile_rlib(fixture_rs, fixture_root, "charpeek")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            main_lines = ["fn main() {"]
            for text in strings:
                main_lines.append(f"    println!(\"{{}}\", charpeek::repeated_peek({json.dumps(text, ensure_ascii=False)}));")
            main_lines.append('    println!("{}", charpeek::snapshot_once());')
            main_lines.append("}")
            result, binary = compile_oracle(fixture_root, "charpeek", library, "\n".join(main_lines) + "\n")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            oracle_run = run([binary], fixture_root)
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            numbers = [int(line) for line in oracle_run.stdout.splitlines()]
            self.assertEqual(len(numbers), len(strings) + 1)

            fixture_port = root / "fixture-port"
            translated = run([*CLI, fixture_rs, fixture_port], root)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((fixture_port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["repeated_peek"]["todo"])
            self.assertIsNone(items["snapshot_once"]["todo"])
            self.assertEqual(items["peek_size"]["todo"], "unsupported char cursor operation")
            blood = ["namespace baport", 'test "peekable chars cursor effects" {']
            for text, value in zip(strings, numbers):
                blood.append(f"    assert repeated_peek({json.dumps(text, ensure_ascii=False)}) == {value}u64")
            blood.append(f"    assert snapshot_once() == {numbers[-1]}u64")
            blood.append("}")
            test = fixture_port / "charpeek_test.blood"
            test.write_text("\n".join(blood) + "\n")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "fixture-test-db", test],
                cwd=fixture_port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)

            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "fixture-check-db"],
                cwd=fixture_port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            payload = json.loads(check.stdout)
            self.assertTrue(payload["ok"])
            self.assertEqual(payload["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
