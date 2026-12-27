import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r'''
pub struct Numbers { pub start: u64, pub end: u64 }
pub struct Cursor { pub current: u64, pub end: u64 }
impl IntoIterator for Numbers {
    type Item = u64;
    type IntoIter = Cursor;
    fn into_iter(self) -> Cursor { Cursor { current: self.start, end: self.end } }
}
impl Iterator for Cursor {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.current >= self.end { return None; }
        let n = self.current;
        self.current += 1;
        Some(n)
    }
}
pub fn extend_log<I: IntoIterator<Item=u64>>(input: I, trace: &mut Vec<u64>) -> Vec<u64> {
    let mut out = vec![9];
    out.extend(input.into_iter().map(|n| {
        trace.push(n);
        n + 10
    }));
    out
}

pub fn texts<I: IntoIterator<Item=S>, S: AsRef<str>>(input: I) -> Vec<String> {
    let mut out = Vec::new();
    out.extend(input.into_iter().map(|s| s.as_ref().to_string()));
    out
}
pub fn pair(a: &str, b: &str) -> Vec<String> { texts([a, b]) }
'''

ORACLE = r'''
fn main() {
    let mut trace = Vec::new();
    assert_eq!(extend_log(Numbers { start: 1, end: 4 }, &mut trace), [9, 11, 12, 13]);
    assert_eq!(extend_log(Numbers { start: 4, end: 4 }, &mut trace), [9]);
    assert_eq!(trace, [1, 2, 3]);
    assert_eq!(texts(["é", ""]), ["é", ""]);
    assert_eq!(pair("é", ""), ["é", ""]);
}
'''

BLOOD = '''
struct Words { values: Vec<str> }
impl BaTrait_std_convert_AsRef for str {
    fn as_ref_str(arg0: Self) -> str { arg0.clone() }
}
impl BaTrait_std_iter_Iterator<str> for Words {}
impl BaTrait_std_iter_IntoIterator<str, Words> for Words {
    fn into_iter(move arg0: Self) -> Words { arg0 }
    fn into_iter_next(mut arg0: Words) -> Option<str> {
        if arg0.values.len() == 0 { return .None }
        match (try arg0.values.remove(0)) { .Ok(word) => .Some(word), .Err(_) => { assert false } }
    }
}

test "extend from opaque map and borrowed array" {
    let trace: Vec<u64> = []
    let out = extend_log<Cursor, Numbers>(Numbers { start: 1, end: 4 }, mut trace)
    assert out.len() == 4 && out[0] == 9 && out[1] == 11 && out[2] == 12 && out[3] == 13
    let empty = extend_log<Cursor, Numbers>(Numbers { start: 4, end: 4 }, mut trace)
    assert empty.len() == 1 && empty[0] == 9
    assert trace.len() == 3 && trace[0] == 1 && trace[1] == 2 && trace[2] == 3
    let generic = texts<Words, Words, str>(Words { values: ["é", ""] })
    assert generic.len() == 2 && generic[0] == "é" && generic[1] == ""
    let direct = texts____str__2___str(["é", ""])
    assert direct.len() == 2 && direct[0] == "é" && direct[1] == ""
    let called = pair("é", "")
    assert called.len() == 2 && called[0] == "é" && called[1] == ""
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class OpaqueIteratorExtend(unittest.TestCase):
    def test_effects_and_specialization(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "input.rs"
            src.write_text(SOURCE + ORACLE)
            binary = root / "oracle"
            subprocess.run(["rustc", "+" + TOOLCHAIN, "--edition=2024", src, "-o", binary], check=True)
            subprocess.run([binary], check=True)

            src.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, src, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            for name in ("extend_log", "texts", "pair"):
                self.assertIsNone(todos[name], name)
            with (port / "port.blood").open("a") as output:
                output.write(BLOOD)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors"], cwd=port, env=env,
                capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stderr + check.stdout)
            self.assertTrue(json.loads(check.stdout)["ok"])
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "port.blood"], cwd=port, env=env,
                capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            self.assertIn("executed=1 passed=1", result.stdout)
