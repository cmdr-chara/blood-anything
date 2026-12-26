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


DEP_SOURCE = r'''
pub fn new() -> String {
    let mut s = String::new();
    s.push('x');
    s
}

pub fn wrap() -> String {
    let mut s = new();
    s.push('!');
    s
}

pub fn is_meta_character(c: char) -> bool {
    match c {
        '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '|' | '[' | ']' | '{'
        | '}' | '^' | '$' | '#' | '&' | '-' | '~' => true,
        _ => false,
    }
}

pub fn escape_into(text: &str, buf: &mut String) {
    buf.reserve(text.len());
    for c in text.chars() {
        if is_meta_character(c) {
            buf.push('\\');
        }
        buf.push(c);
    }
}

pub fn escape(text: &str) -> String {
    let mut quoted = String::new();
    escape_into(text, &mut quoted);
    quoted
}
'''

LOCAL_TAIL = r'''
pub fn escape_reuse(text: &str) -> (String, usize) {
    let mut out = String::new();
    escape_into(text, &mut out);
    out.push('!');
    let len = out.len();
    (out, len)
}

pub fn reserve_reuse(extra: usize) -> String {
    let mut out = String::new();
    out.push('a');
    out.reserve(extra);
    out.push('!');
    out
}

pub fn reserve_effects(mark: &mut u8, extra: usize) -> String {
    let mut out = String::new();
    (*{ *mark += 1; &mut out }).reserve({ *mark += 10; extra });
    out.push('x');
    out
}

pub struct ReserveCounter { hits: usize }
impl ReserveCounter {
    pub fn reserve(&mut self, additional: usize) {
        self.hits += additional + 1;
    }
}

pub fn custom_reserve() -> usize {
    let mut counter = ReserveCounter { hits: 0 };
    counter.reserve(2);
    counter.hits
}

pub fn reserve_huge() {
    let mut out = String::new();
    out.push('a');
    out.reserve(isize::MAX as usize);
}

pub fn reserve_huge_effect(mark: &mut u8) {
    let mut out = String::new();
    out.push('a');
    (*{ *mark += 1; &mut out }).reserve(isize::MAX as usize);
}
'''

APP_SOURCE = (r'''
pub fn escape(text: &str) -> String {
    depescape::escape(text)
}
pub fn shadow_new() -> String {
    depescape::wrap()
}
''' + LOCAL_TAIL).replace("escape_into(text", "depescape::escape_into(text", 1)

ORACLE = DEP_SOURCE + LOCAL_TAIL + r'''
fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("huge") => return reserve_huge(),
        Some("effect") => return reserve_huge_effect(&mut 0),
        _ => {}
    }
    for text in ["", "abc", "a$é🦀", "\\.+*?()|[]{}^$#&-~xz"] {
        println!("escape|{text}|{}", escape(text));
    }
    let reused = escape_reuse("é$");
    println!("reuse|{}|{}", reused.0, reused.1);
    println!("reserve|{}", reserve_reuse(3));
    let mut mark = 0u8;
    let text = reserve_effects(&mut mark, 2);
    println!("effects|{mark}|{text}");
    println!("custom|{}", custom_reserve());
    println!("shadow|{}", wrap());
}
'''


@unittest.skipUnless(installed(), "pinned rust toolchain or blood is unavailable")
class TypedStringReserveChars(unittest.TestCase):
    def test_string_reserve_and_chars_machine(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dep = root / "dep"
            app = root / "app"
            (dep / "src").mkdir(parents=True)
            (app / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text('[package]\nname="alloc"\nversion="0.1.0"\nedition="2021"\n')
            (dep / "src/lib.rs").write_text(DEP_SOURCE)
            (app / "Cargo.toml").write_text('[package]\nname="app"\nversion="0.1.0"\nedition="2021"\n[dependencies]\ndepescape={package="alloc",path="../dep"}\n')
            (app / "src/lib.rs").write_text(APP_SOURCE)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            binary = root / "oracle-bin"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", binary],
                check=True,
            )
            oracle_out = subprocess.check_output([binary], text=True)
            self.assertIn("escape|a$é🦀|a\\$é🦀", oracle_out)
            self.assertIn("reuse|é\\$!|5", oracle_out)
            self.assertIn("reserve|a!", oracle_out)
            self.assertIn("effects|11|x", oracle_out)
            self.assertIn("custom|3", oracle_out)
            self.assertIn("shadow|x!", oracle_out)

            for case in ["huge", "effect"]:
                panic = subprocess.run([binary, case], capture_output=True, text=True)
                self.assertNotEqual(panic.returncode, 0)
                self.assertIn("capacity overflow", panic.stderr)

            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "escape", "escape_reuse", "reserve_reuse", "reserve_effects",
                "custom_reserve", "shadow_new", "reserve_huge", "reserve_huge_effect",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            blood = (port / "port.blood").read_text()
            self.assertIn("assert baReserve", blood)
            self.assertNotIn(".len() + baReserve", blood)
            self.assertIn("std.text.scalar_at", blood)
            self.assertIn("std.text.push_scalar", blood)

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            (port / "behavior.blood").write_text(r'''namespace baport

test "reserve and chars preserve text semantics" {
    assert escape("") == ""
    assert escape("abc") == "abc"
    assert escape("a\u{24}é🦀") == "a\\\u{24}é🦀"
    assert escape("\\.+*?()|[]{}^\u{24}#&-~xz") == "\\\\\\.\\+\\*\\?\\(\\)\\|\\[\\]\\{\\}\\^\\\u{24}\\#\\&\\-\\~xz"
    let reused = escape_reuse("é\u{24}")
    assert reused == ("é\\\u{24}!", 5u64)
    assert reserve_reuse(3u64) == "a!"
}

test "reserve evaluates receiver once before its argument" {
    let mark: u8 = 0u8
    assert reserve_effects(mut mark, 2u64) == "x"
    assert mark == 11u8
    assert custom_reserve() == 3u64
    assert shadow_new() == "x!"
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            db = root / "native" / "native.db"
            db.parent.mkdir()
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(db)],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=2 passed=2", result.stdout + result.stderr)

            huge_cases = [
                ("huge_test.blood", "namespace baport\n\ntest \"huge reserve traps\" {\n    reserve_huge()\n}\n"),
                ("huge_effect_test.blood", "namespace baport\n\ntest \"huge reserve evaluates receiver before trapping\" {\n    let mark: u8 = 0u8\n    reserve_huge_effect(mut mark)\n}\n"),
            ]
            for filename, source in huge_cases:
                (port / filename).write_text(source)
                huge_db = root / ("native-" + filename) / "native.db"
                huge_db.parent.mkdir()
                huge = subprocess.run(
                    ["blood", "test", "--engine", "native", "--db", str(huge_db)],
                    cwd=port,
                    env=env,
                    capture_output=True,
                    text=True,
                )
                self.assertNotEqual(huge.returncode, 0)
                self.assertIn("failed=1", huge.stdout + huge.stderr)
                function = "reserve_huge_effect" if "effect" in filename else "reserve_huge"
                self.assertIn(f"assertion_failed in baport:baport.{function} at", huge.stdout + huge.stderr)
                (port / filename).unlink()



if __name__ == "__main__":
    unittest.main()
