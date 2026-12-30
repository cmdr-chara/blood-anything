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


SOURCE = r'''
pub fn ascii(s: &str) -> bool { s.is_ascii() }
pub fn guarded(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) if x.is_ascii() && y.is_ascii() => x.eq_ignore_ascii_case(y),
        _ => false,
    }
}
pub fn explicit(a: &str, b: &str) -> bool { str::eq_ignore_ascii_case(a, b) }
pub fn owned(a: String, b: String) -> bool { a.is_ascii() && a.eq_ignore_ascii_case(&b) }
pub fn rebound(mut s: &str) -> bool { s.eq_ignore_ascii_case({ s = "A"; s }) }
pub fn effects(s: &str) -> usize {
    let mut n = 0;
    let yes = str::is_ascii({ n += 1; s });
    if yes { n += 10; }
    n
}
pub fn raw(b: &[u8]) -> bool { <[u8]>::is_ascii(b) }
pub fn same(a: &[u8], b: &[u8]) -> bool { a.eq_ignore_ascii_case(b) }
pub fn bytes(s: &str) -> bool { s.as_bytes().is_ascii() }
pub fn scan(s: &str, pat: &str, from: usize) -> Option<usize> {
    s.as_bytes()[from..].windows(pat.len()).position(|w| w == pat.as_bytes())
}
pub fn differs(pat: &str, bytes: &[u8]) -> bool { pat.as_bytes() != bytes }
pub fn evaluated(s: &str, pat: &str) -> usize {
    let mut n = 0;
    let yes = { n += 1; s }.as_bytes() == { n *= 2; pat }.as_bytes();
    if yes { n += 10; }
    n
}
pub fn switched(mut b: &[u8]) -> bool { b.eq_ignore_ascii_case({ b = b"A"; b }) }
'''

ORACLE = r'''
fn main() {
    println!("namespace baport");
    let pairs = [("", ""), ("a", "A"), ("[", "{"), ("A\0b", "a\0C"), ("\u{7f}", "\u{80}"),
                 ("éZ", "éz"), ("é", "É"), ("İ", "i"), ("界", "界"), ("🐈", "🐈a")];
    for (i, (a, b)) in pairs.into_iter().enumerate() {
        let x = format!("\"{}\"", a.escape_unicode());
        let y = format!("\"{}\"", b.escape_unicode());
        println!("test \"ASCII {i}\" {{");
        println!("    assert ascii({x}) == {}", ascii(a));
        println!("    assert bytes({x}) == {}", bytes(a));
        println!("    assert evaluated({x}, {y}) == {}", evaluated(a, b));
        println!("    assert differs({x}, {y}) == {}", differs(a, b.as_bytes()));
        if !b.is_empty() {
            for start in 0..=a.len() {
                let pos = scan(a, b, start).map_or(".None".to_string(), |i| format!(".Some({i})"));
                println!("    assert scan({x}, {y}, {start}) == Option<u64>{pos}");
            }
        }
        println!("    assert guarded(.Some({x}), .Some({y})) == {}", guarded(Some(a), Some(b)));
        println!("    assert explicit({x}, {y}) == {}", explicit(a, b));
        println!("    assert owned({x}, {y}) == {}", owned(a.to_owned(), b.to_owned()));
        println!("    assert effects({x}) == {}", effects(a));
        println!("    assert rebound({x}) == {}", rebound(a));
        println!("    assert switched({x}) == {}", switched(a.as_bytes()));
        println!("}}");
    }
    println!("test \"byte slices\" {{");
    for (a, b) in [(b"".as_slice(), b"".as_slice()), (b"A", b"a"), (b"@", b"\x60"),
                   (b"\x80", b"\xa0"), (b"\xffB", b"\xffb"), (b"X\0", b"x")] {
        let left = format!("{a:?}");
        let right = format!("{b:?}");
        println!("    assert raw({left}) == {}", raw(a));
        println!("    assert same({left}, {right}) == {}", same(a, b));
    }
    println!("}}");
}
'''


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup") and TOOLCHAIN in
                     subprocess.check_output(["rustup", "toolchain", "list"], text=True),
                     "requires Blood and the pinned rustc-dev nightly")
class AsciiText(unittest.TestCase):
    def translate(self, code):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"
        source = self.root / "sample.rs"
        source.write_text(code)
        subprocess.run([*CLI, source, self.port], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        return json.loads((self.port / "translation.json").read_text())

    def test_rust_oracle(self):
        report = self.translate(SOURCE)
        self.assertEqual(report["blocked"], 0, report["functions"])
        source = self.root / "oracle.rs"
        source.write_text(SOURCE + ORACLE)
        exe = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", source,
                        "-o", exe], check=True)
        (self.port / "oracle_test.blood").write_bytes(subprocess.check_output([exe]))
        result = subprocess.check_output(["blood", "test"], cwd=self.port, text=True)
        self.assertIn("passed=11 failed=0 skipped=0 refused=0", result)

    def test_reject_custom_deref_and_preserve_local_methods(self):
        report = self.translate(r'''
pub struct Wrapped(pub String);
impl std::ops::Deref for Wrapped {
    type Target = str;
    fn deref(&self) -> &str { self.0.trim() }
}
pub fn receiver(s: &Wrapped) -> bool { s.is_ascii() }
pub fn argument(s: &str, t: &Wrapped) -> bool { str::eq_ignore_ascii_case(s, t) }

pub struct Other;
impl Other {
    pub fn is_ascii(&self) -> bool { false }
    pub fn eq_ignore_ascii_case(&self, _: &str) -> bool { false }
}
pub fn custom() -> bool { Other.is_ascii() || Other.eq_ignore_ascii_case("") }
''')
        blocked = [f["name"] for f in report["functions"] if f["todo"]]
        self.assertCountEqual(blocked, ["receiver", "argument"])
        port = (self.port / "port.blood").read_text()
        self.assertNotIn("baIsAscii", port)
        self.assertNotIn("baEqAsciiBytes", port)
        custom = port.split("pub fn custom()", 1)[1]
        self.assertIn("Other_is_ascii(", custom)
        self.assertIn("Other_eq_ignore_ascii_case(", custom)
