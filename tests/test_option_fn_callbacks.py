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

fn local(n: u32) -> Option<char> {
    char::from_u32(n + 1)
}

fn panic_on_call(n: u32) -> Option<char> {
    panic!("called {n}")
}

fn source(counter: &mut Counter, value: Option<u32>) -> Option<u32> {
    counter.value += 1;
    value
}

pub fn decode_hex(s: &str) -> Option<char> {
    u32::from_str_radix(s, 16).ok().and_then(char::from_u32)
}

pub fn decode_dec(s: &str) -> Option<char> {
    s.parse::<u32>().ok().and_then(char::from_u32)
}

pub fn direct(n: u32) -> Option<char> {
    Some(n).and_then(char::from_u32)
}

pub fn local_char(n: u32) -> Option<char> {
    Some(n).and_then(local)
}

pub fn missing_panic() -> Option<char> {
    None.and_then(panic_on_call)
}

pub fn effect(counter: &mut Counter, present: bool) -> Option<char> {
    let input = if present { Some(65) } else { None };
    source(counter, input).and_then(char::from_u32)
}

fn parse_i32(s: &str) -> Option<i32> {
    s.parse().ok()
}

pub fn and_parse(s: Option<&str>) -> Option<i32> {
    s.and_then(parse_i32)
}

pub fn last_empty(v: Vec<Vec<u16>>) -> bool {
    v.last().is_some_and(Vec::is_empty)
}

pub enum MaybeStaticStr<'a> {
    Borrowed(&'a str),
    Static(&'static str),
}

pub fn wrap<'a>(path: Option<&'a str>) -> Option<MaybeStaticStr<'a>> {
    path.map(MaybeStaticStr::Borrowed)
}

pub fn wrap_static(path: Option<&'static str>) -> Option<MaybeStaticStr<'static>> {
    path.map(MaybeStaticStr::Static)
}

fn borrowed(s: &str) -> Option<&str> {
    Some(s)
}

pub fn borrowed_callback() -> Option<&'static str> {
    Some("x").and_then(borrowed)
}
'''

ORACLE = SOURCE + r'''
fn main() {
    assert_eq!(decode_hex("41"), Some('A'));
    assert_eq!(decode_hex("1f642"), Some('🙂'));
    assert_eq!(decode_hex("d800"), None);
    assert_eq!(decode_hex("dfff"), None);
    assert_eq!(decode_hex("10ffff"), char::from_u32(0x10ffff));
    assert_eq!(decode_hex("110000"), None);
    assert_eq!(decode_hex("ffffffff"), None);
    assert_eq!(decode_hex("100000000"), None);
    assert_eq!(decode_hex(""), None);
    assert_eq!(decode_dec("65"), Some('A'));
    assert_eq!(decode_dec("4294967295"), None);
    assert_eq!(decode_dec("4294967296"), None);
    assert_eq!(direct(0), Some('\0'));
    assert_eq!(direct(0xd7ff), Some('\u{d7ff}'));
    assert_eq!(direct(0xe000), Some('\u{e000}'));
    assert_eq!(local_char(64), Some('A'));
    assert_eq!(missing_panic(), None);
    assert_eq!(and_parse(Some("42")), Some(42));
    assert_eq!(and_parse(Some("bad")), None);
    assert_eq!(and_parse(None), None);
    assert!(!last_empty(Vec::new()));
    assert!(last_empty(vec![Vec::new()]));
    assert!(last_empty(vec![vec![1], Vec::new()]));
    assert!(!last_empty(vec![Vec::new(), vec![2]]));
    match wrap(Some("x")) {
        Some(MaybeStaticStr::Borrowed(text)) => assert_eq!(text, "x"),
        _ => panic!("wrong borrowed constructor"),
    }
    assert!(wrap(None).is_none());
    match wrap_static(Some("y")) {
        Some(MaybeStaticStr::Static(text)) => assert_eq!(text, "y"),
        _ => panic!("wrong static constructor"),
    }
    let mut counter = Counter { value: 0 };
    assert_eq!(effect(&mut counter, true), Some('A'));
    assert_eq!(counter.value, 1);
    assert_eq!(effect(&mut counter, false), None);
    assert_eq!(counter.value, 2);
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class OptionFnCallbacks(unittest.TestCase):
    def test_and_then_function_items(self):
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
                "decode_hex",
                "decode_dec",
                "direct",
                "local_char",
                "missing_panic",
                "effect",
                "and_parse",
                "last_empty",
                "wrap",
                "wrap_static",
            ]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIsNotNone(items["borrowed_callback"]["todo"])

            (port / "option_fn_test.blood").write_text(r'''namespace baport
test "option function callbacks" {
    assert decode_hex("41") == Option<u32>.Some(65u32)
    assert decode_hex("1f642") == Option<u32>.Some(128578u32)
    assert decode_hex("d800") == Option<u32>.None
    assert decode_hex("dfff") == Option<u32>.None
    assert decode_hex("10ffff") == Option<u32>.Some(1114111u32)
    assert decode_hex("110000") == Option<u32>.None
    assert decode_hex("ffffffff") == Option<u32>.None
    assert decode_hex("100000000") == Option<u32>.None
    assert decode_hex("") == Option<u32>.None
    assert decode_dec("65") == Option<u32>.Some(65u32)
    assert decode_dec("4294967295") == Option<u32>.None
    assert decode_dec("4294967296") == Option<u32>.None
    assert direct(0u32) == Option<u32>.Some(0u32)
    assert direct(55295u32) == Option<u32>.Some(55295u32)
    assert direct(57344u32) == Option<u32>.Some(57344u32)
    assert local_char(64u32) == Option<u32>.Some(65u32)
    assert missing_panic() == Option<u32>.None
    assert and_parse(Option<str>.Some("42")) == Option<i32>.Some(42)
    assert and_parse(Option<str>.Some("bad")) == Option<i32>.None
    assert and_parse(Option<str>.None) == Option<i32>.None
    assert last_empty([]) == false
    assert last_empty([[]]) == true
    assert last_empty([[1u16], []]) == true
    assert last_empty([[], [2u16]]) == false
    assert match wrap(Option<str>.Some("x")) { .Some(v) => match v { .Borrowed { field0: text } => text == "x", _ => false }, .None => false }
    assert wrap(Option<str>.None).is_none()
    assert match wrap_static(Option<str>.Some("y")) { .Some(v) => match v { .Static { field0: text } => text == "y", _ => false }, .None => false }
    let counter = Counter { value: 0u32 }
    assert effect(mut counter, true) == Option<u32>.Some(65u32)
    assert counter.value == 1u32
    assert effect(mut counter, false) == Option<u32>.None
    assert counter.value == 2u32
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "option_fn_test.blood"],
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


    def test_static_trait_callbacks_and_effectful_block_rejection(self):
        source = r'''
pub struct Counter {
    value: u32,
}

fn inc(n: u32) -> u32 {
    n + 1
}

pub fn none_block(counter: &mut Counter) -> Option<u32> {
    None.map({
        counter.value += 1;
        inc
    })
}

pub fn some_block(counter: &mut Counter) -> Option<u32> {
    Some(1).map({
        counter.value += 1;
        inc
    })
}

trait FromU32 {
    fn from_u32(n: u32) -> Self;
}

pub struct Wrap(u32);

impl FromU32 for Wrap {
    fn from_u32(n: u32) -> Self {
        Wrap(n + 10)
    }
}

pub fn trait_callback(n: u32) -> Option<Wrap> {
    Some(n).map(Wrap::from_u32)
}

trait CharFromU32 {
    fn from_u32(n: u32) -> Self;
}

impl CharFromU32 for char {
    fn from_u32(_n: u32) -> Self {
        'x'
    }
}

pub fn char_trait_callback(n: u32) -> Option<char> {
    Some(n).map(<char as CharFromU32>::from_u32)
}
'''
        oracle = source + r'''
fn main() {
    let mut counter = Counter { value: 0 };
    assert_eq!(none_block(&mut counter), None);
    assert_eq!(counter.value, 1);
    assert_eq!(some_block(&mut counter), Some(2));
    assert_eq!(counter.value, 2);
    assert_eq!(trait_callback(5).map(|w| w.0), Some(15));
    assert_eq!(char_trait_callback(0), Some('x'));
    assert_eq!(char_trait_callback(0x110000), Some('x'));
}
'''
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle_path = root / "oracle.rs"
            oracle_path.write_text(oracle)
            compile_result = subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle_path, "-o", root / "oracle-bin"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compile_result.returncode, 0, compile_result.stderr)
            subprocess.run([root / "oracle-bin"], check=True)

            input_rs = root / "input.rs"
            input_rs.write_text(source)
            port = root / "port"
            subprocess.run([*CLI, input_rs, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["none_block", "some_block"]:
                self.assertIsNotNone(items[name]["todo"], name)
            for name in ["trait_callback", "char_trait_callback"]:
                self.assertIsNone(items[name]["todo"], name)

            (port / "trait_test.blood").write_text("""namespace baport
test "static trait callbacks use the selected implementation" {
    assert match trait_callback(5u32) { .Some(v) => v.field0 == 15u32, .None => false }
    assert char_trait_callback(0u32) == Option<u32>.Some(120u32)
    assert char_trait_callback(1114112u32) == Option<u32>.Some(120u32)
}
""")

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "trait_test.blood"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                          native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()
