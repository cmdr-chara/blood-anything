import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest


SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]


def installed():
    return (shutil.which("blood") and shutil.which("rustup")
            and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True))


DEPENDENCY = r'''
pub fn strip(s: &str) -> &str { s.trim_matches(|c: char| c <= ' ') }
pub fn end(s: &str, c: char) -> &str { s.trim_end_matches(c) }
pub fn risky(s: &str) -> &str {
    s.trim_matches(|c| { assert!(c != '!'); c == ' ' })
}
'''

SOURCE = r'''
pub fn padded(s: &str) -> &str { dep::strip(s) }
pub fn ending(s: &str, c: char) -> &str { dep::end(s, c) }
pub fn generic<T>(s: &str, c: char, _value: T) -> usize {
    s.trim_matches(move |x| x == c).len()
}
pub fn specialized(s: &str) -> usize { generic(s, '界', 1) }
pub fn both(s: &str) -> &str { s.trim_matches('界') }
pub fn front(s: &str) -> &str { s.trim_start_matches(['界', '/']) }
pub fn back(s: &str) -> &str {
    s.trim_end_matches(|x: char| x == ';' || x.is_ascii_whitespace())
}
pub fn chars<'a>(s: &'a str, xs: &[char]) -> &'a str { s.trim_matches(xs) }
pub fn captured(s: &str, sep: char) -> &str { s.trim_matches(|x| x == sep) }
pub fn spaces(s: &str) -> &str { s.trim_matches(char::is_whitespace) }
pub fn standard(s: &str) -> &str { str::trim_end(str::trim_start(s)) }
pub fn ascii(s: &str) -> &str { s.trim_ascii_start().trim_ascii_end() }
pub fn local(s: &str) -> &str {
    let test = |c: char| matches!(c, '/' | 'é');
    s.trim_matches(test)
}
pub fn suffix<'a>(s: &'a str, by: &str) -> &'a str { s.trim_end_matches(by) }
fn is_sep(c: char) -> bool { c == '界' || c == '/' }
pub fn all(s: &str, c: char) -> Vec<&str> { s.split(c).collect() }
pub fn partial(s: &str, n: usize) -> Vec<&str> { s.splitn(n, is_sep).collect() }
pub fn from_end(s: &str, n: usize) -> Vec<&str> { s.rsplitn(n, ['界', '/']).collect() }
pub fn with_sep(s: &str) -> Vec<&str> { s.split_inclusive(|c| c == '界').collect() }
pub fn terms(s: &str) -> Vec<&str> { s.rsplit_terminator('/').collect() }
pub fn words(s: &str) -> Vec<&str> { s.split_ascii_whitespace().collect() }
pub fn final_word(s: &str) -> Option<&str> { s.split_whitespace().next_back() }
pub fn rebound(mut s: &str) -> (&str, &str) {
    let old = s.trim_start_matches({ s = "new"; "界" });
    (s, old)
}
pub fn literal_set(s: &str) -> Vec<&str> { s.split(&['é', '界'][..]).collect() }
pub fn first(s: &str) -> Option<(&str, &str)> { s.split_once(['界', '/']) }
pub fn last_pair(s: &str) -> Option<(&str, &str)> { s.rsplit_once(|c| c == '界') }
pub fn tail(s: &str) -> Option<&str> { str::rsplit(s, is_sep).next() }
pub fn final_part(s: &str) -> Option<&str> { s.split('/').next_back() }
pub fn reverse_last(s: &str) -> Option<&str> { s.rsplit(|c| if c == '/' { true } else { c == '界' }).last() }
pub fn penultimate(s: &str) -> Option<&str> { s.split_terminator('/').nth_back(1) }
pub fn header(s: &str) -> Option<&str> {
    let trimmed = dep::strip(s);
    Some(match trimmed.find('/') { Some(i) => &trimmed[..i], None => trimmed })
}
pub struct Row { pub text: String }
pub fn lookup<'a>(rows: &'a [Row], key: &str) -> Option<&'a Row> {
    rows.iter().position(|r| r.text.trim_matches('/') == key).map(|i| &rows[i])
}
'''

ORACLE = r'''
use sample::*;
fn quoted(s: &str) -> String {
    format!("\"{}\"", s.escape_unicode())
}
fn pieces(call: &str, v: Vec<&str>) {
    println!("    {{ let xs = {call}");
    println!("        assert xs.len() == {}", v.len());
    for (i, part) in v.iter().enumerate() {
        println!("        assert xs[{i}] == {}", quoted(part));
    }
    println!("    }}");
}
fn main() {
    println!("namespace baport");
    for (index, s) in ["", "界", "界界", "////", "界/aé界/b界界", "a//b///", "éé猫éé",
                       "\0\x1f \t𐀀 ;\r\n", "\u{a0}a\u{3000}", "\x0b \té\t\x0b"].iter().copied().enumerate() {
        println!("test \"pattern {index}\" {{");
        let q = quoted(s);
        for (name, expected) in [("padded", padded(s)), ("both", both(s)), ("front", front(s)),
                ("back", back(s)), ("spaces", spaces(s)), ("standard", standard(s)),
                ("ascii", ascii(s)), ("local", local(s))] {
            println!("    assert {name}({q}) == {}", quoted(expected));
        }
        println!("    assert ending({q}, 30028) == {}", quoted(ending(s, '界')));
        println!("    assert captured({q}, 233) == {}", quoted(captured(s, 'é')));
        println!("    assert chars({q}, [47, 30028]) == {}", quoted(chars(s, &['/', '界'])));
        println!("    assert generic<i32>({q}, 30028, 1) == {}", generic(s, '界', 1));
        println!("    assert specialized({q}) == {}", specialized(s));
        for by in ["", "éé", "界"] {
            println!("    assert suffix({q}, {}) == {}", quoted(by), quoted(suffix(s, by)));
        }
        pieces(&format!("all({q}, 30028)"), all(s, '界'));
        pieces(&format!("with_sep({q})"), with_sep(s));
        pieces(&format!("terms({q})"), terms(s));
        pieces(&format!("words({q})"), words(s));
        pieces(&format!("literal_set({q})"), literal_set(s));
        for n in [0, 1, 2, 4, 20] {
            pieces(&format!("partial({q}, {n})"), partial(s, n));
            pieces(&format!("from_end({q}, {n})"), from_end(s, n));
        }
        let (new, old) = rebound(s);
        println!("    let (new_text, old_text) = rebound({q})");
        println!("    assert new_text == {} && old_text == {}", quoted(new), quoted(old));
        for (name, pair) in [("first", first(s)), ("last_pair", last_pair(s))] {
            match pair {
                Some((a,b)) => println!("    assert match {name}({q}) {{ .Some((a,b)) => a == {} && b == {}, .None => false }}", quoted(a), quoted(b)),
                None => println!("    assert {name}({q}).is_none()"),
            }
        }
        for (name, part) in [("tail", tail(s)), ("penultimate", penultimate(s)), ("header", header(s)),
                             ("final_part", final_part(s)), ("reverse_last", reverse_last(s)),
                             ("final_word", final_word(s))] {
            match part {
                Some(t) => println!("    assert match {name}({q}) {{ .Some(v) => v == {}, .None => false }}", quoted(t)),
                None => println!("    assert {name}({q}).is_none()"),
            }
        }
        println!("}}");
    }
    let rows = [Row { text: "/abc/".to_string() }];
    println!("test \"lookup trimmed key\" {{");
    println!("    let rows: [Row; 1] = [Row {{ text: \"/abc/\" }}]");
    println!("    assert match lookup(rows, \"abc\") {{ .Some(v) => v.text == {}, .None => false }}", quoted(&lookup(&rows, "abc").unwrap().text));
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TextPatterns(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.port = self.root / "port"

    def translate(self, source, *flags):
        subprocess.run([*CLI, source, self.port, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        return json.loads((self.port / "translation.json").read_text())

    def test_rust_oracle(self):
        for name, code in [("sample", SOURCE), ("dep", DEPENDENCY)]:
            crate = self.root / name
            (crate / "src").mkdir(parents=True)
            manifest = f'[package]\nname="{name}"\nversion="0.1.0"\nedition="2021"\n'
            if name == "sample":
                manifest += '[dependencies]\ndep = { path = "../dep" }\n'
            (crate / "Cargo.toml").write_text(manifest)
            (crate / "src/lib.rs").write_text(code)
        sample = self.root / "sample"
        (sample / "src/main.rs").write_text(ORACLE)
        report = self.translate(sample / "Cargo.toml")
        self.assertEqual(report["blocked"], 0)
        oracle = subprocess.check_output(
            ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], cwd=sample, text=True
        )
        (self.port / "oracle_test.blood").write_text(oracle)
        result = subprocess.check_output(["blood", "test"], cwd=self.port, text=True)
        self.assertIn("passed=11 failed=0 skipped=0 refused=0", result)

    def test_order_and_literals(self):
        source = self.root / "effects.rs"
        source.write_text(r'''
pub fn ordered(n: u32) -> u32 {
    let mut x = 0;
    let t = { x = x*10+1; "éabcé" }.trim_matches({ x = x*10+2; 'é' });
    let q = { x = x*10+3; "a界b界ccc" }
        .rsplitn({ x = x*10+4; 2 }, { x = x*10+5; '界' })
        .nth({ x = x*10+6; (n % 3) as usize });
    let r = { x = x*10+7; "a猫bb" }.split_once({ x = x*10+8; '猫' });
    x + t.len() as u32 + q.unwrap_or("").len() as u32
        + match r { Some((_, y)) => y.len() as u32, None => 0 }
}
pub fn literal(n: u32) -> u32 {
    let a = "a界b界ccc".rsplitn(2, '界').nth(1).unwrap_or("");
    let b = str::trim_matches("éaé", 'é');
    let c = "  a  ".trim_start_matches(char::is_whitespace);
    let d = "xyxyabc".trim_start_matches("xy");
    let e = "ab,c".split(|c| c == ',').count();
    (a.len()+b.len()+c.len()+d.len()+e) as u32 + n % 2
}
pub fn empty(n: u32) -> u32 {
    let mut state = 0;
    let t = { state += 1; "" }.trim_end_matches([{ state *= 2; 'a' }, { state += 3; 'b' }]);
    let x = { state *= 4; "aa" }.trim_start_matches({ state += 5; if n == 0 { return state; } 'a' });
    state + t.len() as u32 + x.len() as u32
}
pub fn reassign(n: u32) -> u32 {
    let mut s = if n % 2 == 0 { "abccc" } else { "é" };
    let p = s.trim_start_matches({s = "aa"; "ab"});
    let q = s.trim_end_matches({s = "éé"; 'a'});
    (100*p.len() + 10*q.len() + s.len()) as u32
}
''')
        report = self.translate(source, "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["ordered", "literal", "empty", "reassign"])
        self.assertEqual(report["verified_samples"], 128)

    def test_reject_non_total_or_observable_predicates(self):
        (self.root / "src").mkdir()
        (self.root / "dep/src").mkdir(parents=True)
        (self.root / "dep/src/lib.rs").write_text(DEPENDENCY)
        manifest = '[package]\nname="dep"\nversion="0.1.0"\nedition="2021"\n'
        (self.root / "dep/Cargo.toml").write_text(manifest)
        (self.root / "Cargo.toml").write_text(
            manifest.replace('"dep"', '"main"') + '[dependencies]\ndep = { path = "dep" }\n'
        )
        (self.root / "src/lib.rs").write_text(r'''
pub fn mutating(s: &str) -> usize {
    let mut n = 0;
    let t = s.trim_matches(|c| { n += 1; c == 'x' });
    n + t.len()
}
pub fn lazy(s: &str) -> usize {
    let mut visits = 0;
    let _ = s.split(|c| { visits += 1; c == ',' }).next();
    visits
}
pub fn trap(s: &str) -> &str {
    s.trim_end_matches(|c| { assert!(c != 'a'); c == ' ' })
}
pub fn indirect(s: &str, f: fn(char)->bool) -> &str { s.trim_start_matches(f) }
pub fn external(s: &str) -> &str { dep::risky(s) }
pub fn ignored() -> u32 { 42 }
''')
        report = self.translate(self.root / "Cargo.toml")
        self.assertEqual(report["symbols"], ["ignored"])
        self.assertEqual(report["blocked"], 5)
