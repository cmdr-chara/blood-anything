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

pub fn entity_kind(ent: &str) -> u32 {
    match ent {
        "lt" => 1,
        _ if ent.starts_with('#') => 2,
        _ if ent.starts_with('x') => 3,
        _ if ent.starts_with('\n') => 4,
        _ if ent.starts_with('🙂') => 5,
        _ if ent.starts_with('"') => 6,
        _ if ent.ends_with('"') => 7,
        _ if ent.ends_with('\n') => 8,
        _ if ent.ends_with('é') => 9,
        _ if ent.ends_with('🙂') => 10,
        _ => 11,
    }
}

pub fn effect(ent: &str, counter: &mut Counter) -> bool {
    ent.starts_with({
        counter.value += 1;
        '#'
    }) || ent.ends_with({
        counter.value += 10;
        'é'
    })
}
'''

ORACLE = SOURCE + r'''
fn main() {
    assert_eq!(entity_kind("lt"), 1);
    assert_eq!(entity_kind("#65"), 2);
    assert_eq!(entity_kind("x41"), 3);
    assert_eq!(entity_kind("\nstart"), 4);
    assert_eq!(entity_kind("🙂face"), 5);
    assert_eq!(entity_kind("\"quote"), 6);
    assert_eq!(entity_kind("quote\""), 7);
    assert_eq!(entity_kind("line\n"), 8);
    assert_eq!(entity_kind("accenté"), 9);
    assert_eq!(entity_kind("face🙂"), 10);
    assert_eq!(entity_kind("amp"), 11);
    assert_eq!(entity_kind(""), 11);

    let mut counter = Counter { value: 0 };
    assert!(effect("#x", &mut counter));
    assert_eq!(counter.value, 1);
    assert!(effect("xé", &mut counter));
    assert_eq!(counter.value, 12);
    assert!(!effect("x", &mut counter));
    assert_eq!(counter.value, 23);
}
'''

DYNAMIC = r'''
pub fn dynamic(ent: &str, c: char) -> u32 {
    match ent {
        _ if ent.starts_with(c) => 1,
        _ => 2,
    }
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TextGuardCharLiterals(unittest.TestCase):
    def test_literal_char_patterns_in_guards(self):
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

            source = root / "input.rs"
            source.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["rust"]: f["todo"] for f in report["functions"] if f["todo"]}
            self.assertEqual(todos, {})

            (port / "guard_test.blood").write_text(r'''namespace baport
test "char literal guard patterns" {
    assert entity_kind("lt") == 1u32
    assert entity_kind("#65") == 2u32
    assert entity_kind("x41") == 3u32
    assert entity_kind("\u{a}start") == 4u32
    assert entity_kind("🙂face") == 5u32
    assert entity_kind("\"quote") == 6u32
    assert entity_kind("quote\"") == 7u32
    assert entity_kind("line\u{a}") == 8u32
    assert entity_kind("accenté") == 9u32
    assert entity_kind("face🙂") == 10u32
    assert entity_kind("amp") == 11u32
    assert entity_kind("") == 11u32
    let counter = Counter { value: 0u32 }
    assert effect("#x", mut counter) == true
    assert counter.value == 1u32
    assert effect("xé", mut counter) == true
    assert counter.value == 12u32
    assert effect("x", mut counter) == false
    assert counter.value == 23u32
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "guard_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1", native.stdout + native.stderr)
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

            negative_source = root / "negative.rs"
            negative_source.write_text(DYNAMIC)
            negative_port = root / "negative-port"
            subprocess.run([*CLI, negative_source, negative_port], check=True, stdout=subprocess.DEVNULL)
            negative_report = json.loads((negative_port / "translation.json").read_text())
            dynamic = negative_report["functions"][0]
            self.assertEqual(dynamic["rust"], "dynamic")
            self.assertEqual(dynamic["todo"], "match guard")
            negative_check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "negative.db"],
                cwd=negative_port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(negative_check.returncode, 0, negative_check.stdout + negative_check.stderr)
            self.assertEqual(json.loads(negative_check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
