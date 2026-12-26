import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

SOURCE = r'''
#[derive(Debug)]
pub struct Pair {
    pub text: String,
    pub ch: char,
    pub num: u32,
}

pub fn debug_values(s: &str, c: char, x: u32) -> String {
    format!("{:?}|{:?}|{:?}", s, c, x)
}

pub fn debug_record(s: &str, c: char, x: u32) -> String {
    format!("{:?}", Pair { text: s.to_string(), ch: c, num: x })
}

pub fn debug_option(s: Option<&str>, c: Option<char>) -> String {
    format!("{:?}|{:?}", s, c)
}

pub fn debug_literals() -> String {
    format!("{:?}|{:?}|{:?}", "a\n'", 'é', 7)
}

pub fn debug_effect(s: &str, c: char) -> (usize, String) {
    let mut calls = 0usize;
    let text = format!("{:?}|{:?}", { calls += 1; s }, { calls += 1; c });
    (calls, text)
}

pub fn debug_float(x: f64) -> String {
    format!("{x:?}")
}
'''

RUNNER = r'''
extern crate sample;
fn main() {
    let s = "a'\"\\\n\t\r\u{0}\u{7}é\u{301}\u{200d}\u{200b}🦀";
    let c = '\0';
    println!("{}", sample::debug_values(s, c, 42));
    println!("{}", sample::debug_record(s, c, 42));
    println!("{}", sample::debug_option(Some(s), Some(c)));
    println!("{}", sample::debug_option(None, None));
    println!("{}", sample::debug_literals());
    let effect = sample::debug_effect(s, c);
    println!("{}|{}", effect.0, effect.1);
}
'''


def blood_string(text: str) -> str:
    out = []
    for c in text:
        code = ord(c)
        if c == "\\":
            out.append("\\\\")
        elif c == '"':
            out.append('\\"')
        elif c == "\n":
            out.append("\\n")
        elif c == "\t":
            out.append("\\t")
        elif c == "\r":
            out.append("\\r")
        elif code < 32 or code in (0x7F, 0x85, 0x200B, 0x2028, 0x2029):
            out.append(f"\\u{{{code:x}}}")
        else:
            out.append(c)
    return '"' + "".join(out) + '"'


def installed():
    return shutil.which("rustc") and shutil.which("blood")


@unittest.skipUnless(installed(), "requires rustc and Blood")
class FormatDebugText(unittest.TestCase):
    def test_unicode_debug_text_matches_rust(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            port = root / "port"
            source.write_text(SOURCE)
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            blocked = {f["name"]: f["todo"] for f in report["functions"] if f["todo"]}
            self.assertEqual(blocked, {"debug_float": "fmt debug text"})
            for name in ["debug_values", "debug_record", "debug_option", "debug_literals", "debug_effect"]:
                self.assertIn(name, report["symbols"])

            subprocess.run(
                ["rustc", "--crate-type", "rlib", "--crate-name", "sample", source, "-o", root / "libsample.rlib"],
                check=True,
            )
            runner = root / "runner.rs"
            runner.write_text(RUNNER)
            subprocess.run(
                ["rustc", runner, "--extern", f"sample={root / 'libsample.rlib'}", "-o", root / "runner"],
                check=True,
            )
            oracle = subprocess.check_output([root / "runner"], text=True).splitlines()
            self.assertEqual(len(oracle), 6)

            s = "a'\"" + "\\" + "\n\t\r\x00\x07é\u0301\u200d\u200b🦀"
            bs = blood_string(s)
            lines = [
                "namespace baport",
                "",
                'test "debug text unicode oracle" {',
                f"    let s = {bs}",
                f"    assert debug_values(s.clone(), 0u32, 42u32) == {blood_string(oracle[0])}",
                f"    assert debug_record(s.clone(), 0u32, 42u32) == {blood_string(oracle[1])}",
                f"    assert debug_option(.Some(s.clone()), .Some(0u32)) == {blood_string(oracle[2])}",
                f"    assert debug_option(.None, .None) == {blood_string(oracle[3])}",
                f"    assert debug_literals() == {blood_string(oracle[4])}",
                "}",
                "",
            ]
            effect_count, effect_text = oracle[5].split("|", 1)
            self.assertEqual(effect_count, "2")
            lines.insert(-2, f"    assert debug_effect(s.clone(), 0u32) == (2u64, {blood_string(effect_text)})")
            (port / "behavior.blood").write_text("\n".join(lines))
            subprocess.run(["blood", "check"], cwd=port, check=True)

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            env["BLOOD_DB"] = str(root / "blood-db")
            if os.environ.get("BLOOD_CC"):
                env["BLOOD_CC"] = os.environ["BLOOD_CC"]
            tested = subprocess.run(
                ["blood", "test", "--engine", "native"],
                cwd=port,
                env=env,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertIn("executed=1 passed=1", tested.stdout)


if __name__ == "__main__":
    unittest.main()
