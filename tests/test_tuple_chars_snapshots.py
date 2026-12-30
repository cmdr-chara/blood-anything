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

fn upper(c: char) -> char {
    let mut it = c.to_uppercase();
    match (it.next(), it.next()) {
        (Some(u), None) => u,
        _ => c,
    }
}

fn lower(c: char) -> char {
    let mut it = c.to_lowercase();
    match (it.next(), it.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

pub fn equals_ignore_case(a: &str, b: &str) -> bool {
    let (mut x, mut y) = (a.chars(), b.chars());
    loop {
        match (x.next(), y.next()) {
            (None, None) => return true,
            (Some(c1), Some(c2)) => {
                if c1 == c2 {
                    continue;
                }
                let (u1, u2) = (upper(c1), upper(c2));
                if u1 == u2 || lower(u1) == lower(u2) {
                    continue;
                }
                return false;
            }
            _ => return false,
        }
    }
}

pub fn pair_order(counter: &mut Counter, a: &str, b: &str) -> bool {
    let (mut x, mut y) = ({ add(counter, 1); a }.chars(), { add(counter, 2); b }.chars());
    let first = x.next();
    let second = y.next();
    first.is_some() && second.is_some()
}

pub fn scalars(s: &str) -> std::str::Chars<'_> { s.chars() }
pub fn offsets(s: &str) -> std::str::CharIndices<'_> { s.char_indices() }
pub fn scalar(c: &mut std::str::Chars<'_>) -> Option<char> { c.next() }
pub fn indexed(c: &mut std::str::CharIndices<'_>) -> Option<(usize, char)> { c.next() }

pub fn mixed_bad(a: &str, bytes: &[u8]) -> bool {
    let (mut x, mut y) = (a.chars(), bytes.iter());
    x.next().is_some() && y.next().is_some()
}
'''

ORACLE = SOURCE + r'''
fn main() {
    assert!(equals_ignore_case("hello", "HELLO"));
    assert!(equals_ignore_case("Éclair", "éclair"));
    assert!(equals_ignore_case("🙂a", "🙂A"));
    assert!(!equals_ignore_case("abc", "abcd"));
    assert!(!equals_ignore_case("ß", "SS"));
    assert!(!equals_ignore_case("İ", "i"));
    assert!(equals_ignore_case("Σ", "σ"));
    assert!(equals_ignore_case("Σ", "ς"));

    let mut chars = scalars("é水");
    let mut positions = offsets("é水");
    for expected in [Some((0, 'é')), Some((2, '水')), None, None] {
        assert_eq!(indexed(&mut positions), expected);
        assert_eq!(scalar(&mut chars), expected.map(|(_, c)| c));
    }
    let mut counter = Counter { value: 0 };
    assert!(pair_order(&mut counter, "a", "z"));
    assert_eq!(counter.value, 12);
    assert!(!pair_order(&mut counter, "", "z"));
    assert_eq!(counter.value, 1212);
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TupleCharsSnapshots(unittest.TestCase):
    def test_destructured_chars_snapshots(self):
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
            for name in ["equals_ignore_case", "pair_order", "scalars", "offsets", "scalar", "indexed"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIsNotNone(items["mixed_bad"]["todo"])

            (port / "tuple_chars_test.blood").write_text('''namespace baport
test "destructured chars snapshots" {
    let chars = scalars("é水")
    let positions = offsets("é水")
    assert scalar(mut chars) == Option<u32>.Some(233)
    assert indexed(mut positions) == Option<(u64, u32)>.Some((0, 233))
    assert scalar(mut chars) == Option<u32>.Some(27700)
    assert indexed(mut positions) == Option<(u64, u32)>.Some((2, 27700))
    assert scalar(mut chars) == Option<u32>.None
    assert indexed(mut positions) == Option<(u64, u32)>.None
    assert scalar(mut chars) == Option<u32>.None
    assert indexed(mut positions) == Option<(u64, u32)>.None
    assert equals_ignore_case("hello", "HELLO")
    assert equals_ignore_case("Éclair", "éclair")
    assert equals_ignore_case("🙂a", "🙂A")
    assert equals_ignore_case("abc", "abcd") == false
    assert equals_ignore_case("ß", "SS") == false
    assert equals_ignore_case("İ", "i") == false
    assert equals_ignore_case("Σ", "σ")
    assert equals_ignore_case("Σ", "ς")

    let counter = Counter { value: 0u32 }
    assert pair_order(mut counter, "a", "z")
    assert counter.value == 12u32
    assert pair_order(mut counter, "", "z") == false
    assert counter.value == 1212u32
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "tuple_chars_test.blood"],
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
