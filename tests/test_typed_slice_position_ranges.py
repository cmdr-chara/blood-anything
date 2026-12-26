import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

MANIFEST = '[package]\nname = "{}"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n'

DEP = r'''
pub fn first_even(xs: &[u8]) -> Option<usize> {
    xs.iter().position(|&b| b % 2 == 0)
}

pub fn consume_two(xs: &[u8]) -> (Option<usize>, Option<u8>, usize) {
    let mut it = xs.iter();
    let _ = it.next();
    let pos = it.position(|&b| b == 9);
    let next = it.next().copied();
    (pos, next, it.count())
}

pub fn slice_to(s: &str, i: usize) -> &str { &s[..i] }
pub fn slice_from(s: &str, i: usize) -> &str { &s[i..] }
pub fn first_byte(s: &str) -> u8 { s.as_bytes()[0] }
pub fn promoted() -> u8 { let r = &7u8; *r }

pub fn mutating_position(xs: &[u8]) -> (Option<usize>, u32) {
    let mut calls = 0u32;
    let pos = xs.iter().position(|&b| {
        calls += 1;
        b == 9
    });
    (pos, calls)
}
'''

APP = r'''
pub fn run(xs: &[u8]) -> u64 {
    dep::first_even(xs).map_or(99, |x| x as u64)
}
pub fn state(xs: &[u8]) -> (Option<usize>, Option<u8>, usize) { dep::consume_two(xs) }
pub fn st(s: &str, i: usize) -> &str { dep::slice_to(s, i) }
pub fn sf(s: &str, i: usize) -> &str { dep::slice_from(s, i) }
pub fn byte_app(s: &str) -> u8 { dep::first_byte(s) }
pub fn promoted_app() -> u8 { dep::promoted() }
pub fn mutating_app(xs: &[u8]) -> (Option<usize>, u32) { dep::mutating_position(xs) }
'''

MAIN = r'''
fn main() {
    println!("empty={}", app::run(&[]));
    println!("odd={}", app::run(&[1, 3]));
    println!("even={}", app::run(&[1, 4, 2]));
    println!("first={}", app::run(&[2]));
    println!("state_hit={:?}", app::state(&[1, 9, 8, 9]));
    println!("state_miss={:?}", app::state(&[1, 2, 3]));
    println!("to={}", app::st("éx", 2));
    println!("from={}", app::sf("éx", 2));
    println!("byte={}", app::byte_app("éx"));
    println!("promoted={}", app::promoted_app());
}
'''

EXPECTED_ORACLE = [
    "empty=99",
    "odd=99",
    "even=1",
    "first=0",
    "state_hit=(Some(0), Some(8), 1)",
    "state_miss=(None, None, 0)",
    "to=é",
    "from=x",
    "byte=195",
    "promoted=7",
]

BLOOD_TEST = r'''
test "slice position ranges oracle" {
    assert run([]) == 99
    assert run([1u8, 3u8]) == 99
    assert run([1u8, 4u8, 2u8]) == 1
    assert run([2u8]) == 0
    assert state([1u8, 9u8, 8u8, 9u8]) == (Option<u64>.Some(0), Option<u8>.Some(8), 1)
    assert state([1u8, 2u8, 3u8]) == (Option<u64>.None, Option<u8>.None, 0)
    assert st("éx", 2u64) == "é"
    assert sf("éx", 2u64) == "x"
    assert byte_app("éx") == 195u8
    assert promoted_app() == 7u8
}
'''

PANIC_TEST = r'''
test "str range boundary panics" {
    let _ = st("éx", 1u64)
}
'''


class SlicePositionRanges(unittest.TestCase):
    def test_slice_position_ranges(self):
        if not shutil.which("blood"):
            self.skipTest("blood not installed")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ("dep", "app"):
                (root / name / "src").mkdir(parents=True)
                (root / name / "Cargo.toml").write_text(MANIFEST.format(name))
            with (root / "app/Cargo.toml").open("a") as manifest:
                manifest.write('[dependencies]\ndep = { path = "../dep" }\n')
            (root / "dep/src/lib.rs").write_text(DEP)
            (root / "app/src/lib.rs").write_text(APP)
            (root / "app/src/main.rs").write_text(MAIN)

            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root / "app",
                check=True, capture_output=True, text=True, timeout=300,
            ).stdout
            self.assertEqual(oracle.splitlines(), EXPECTED_ORACLE)

            port = root / "port"
            translated = subprocess.run(
                [*CLI, root / "app/Cargo.toml", port], cwd=ROOT,
                capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for name in ("run", "state", "st", "sf", "byte_app", "promoted_app"):
                self.assertIsNone(functions[name]["todo"], name)
            self.assertIsNotNone(functions["mutating_app"]["todo"])

            blood = (port / "port.blood").read_text()
            self.assertNotIn("fn mutating_app", blood)
            (port / "port.blood").write_text(blood + BLOOD_TEST)
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-store"],
                cwd=port, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout).get("diagnostics", []), [])
            test = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-store"],
                cwd=port,
                env={"PATH": subprocess.os.environ["PATH"], "BLOOD_NO_VERDICT_CACHE": "1"},
                capture_output=True, text=True,
            )
            self.assertEqual(test.returncode, 0, test.stdout + test.stderr)
            self.assertIn("executed=1 passed=1", test.stdout)

            panic_port = root / "panicport"
            panic_port.mkdir()
            (panic_port / "package.blood").write_text((port / "package.blood").read_text())
            (panic_port / "port.blood").write_text(blood + PANIC_TEST)
            trapped = subprocess.run(
                ["blood", "test", "str range boundary panics", "--engine", "native", "--db", root / "panic-store"],
                cwd=panic_port,
                env={"PATH": subprocess.os.environ["PATH"], "BLOOD_NO_VERDICT_CACHE": "1"},
                capture_output=True, text=True,
            )
            self.assertNotEqual(trapped.returncode, 0, trapped.stdout + trapped.stderr)
            self.assertIn("utf8_boundary", trapped.stdout + trapped.stderr)


if __name__ == "__main__":
    unittest.main()
