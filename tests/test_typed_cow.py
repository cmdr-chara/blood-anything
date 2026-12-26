import json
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


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedCowTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_cow_content_copies_differentially(self):
        source = self.root / "cow.rs"
        source.write_text("""
use std::borrow::Cow;
struct Key<'a> { key: Cow<'a, str> }
fn borrowed(x: &str) -> Key<'_> { Key { key: Cow::Borrowed(x) } }
fn owned(x: String) -> Key<'static> { Key { key: Cow::Owned(x) } }
fn numeric(x: Key<'_>) -> bool { x.key == "true" }
fn into_value(x: Cow<'_, str>) -> String { x.into_owned() }
fn text_len(x: Cow<'_, str>) -> usize { x.len() }
fn never(x: Cow<'_, str>) -> Option<Cow<'_, str>> { None }
fn byte_len(x: Cow<'_, [u8]>) -> usize { x.len() }
pub fn run(n: u32) -> u32 {
    let text = if n & 1 == 0 { "true" } else { "false" };
    let mut total = if numeric(borrowed(text)) { 10 } else { 20 };
    total += if numeric(owned(String::from("true"))) { 1 } else { 2 };
    total += into_value(Cow::Owned(n.to_string())).len() as u32;
    total += text_len(Cow::Borrowed("é")) as u32;
    total += if never(Cow::Borrowed("x")).is_none() { 4 } else { 8 };
    total += byte_len(Cow::Owned([n as u8, 3].to_vec())) as u32;
    total += byte_len(Cow::Borrowed(&[n as u8, 3])) as u32;
    total
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["run"])
        self.assertEqual(report["verified_samples"], 32)
        for name in [
            "borrowed",
            "owned",
            "numeric",
            "into_value",
            "text_len",
            "never",
            "byte_len",
            "run",
        ]:
            self.assertIsNone(items[name]["todo"], name)
        blood = (self.root / "port" / "module.blood").read_text() + (self.root / "port" / "port.blood").read_text()
        self.assertIn("struct Key { key: BaCowStr }", blood)
        self.assertIn("Borrowed {", blood)
        self.assertIn("Owned {", blood)
        self.assertIn("baCowStrRead((x.key).clone()) == \"true\"", blood)


    def test_cow_as_ref_read_in_trait_impls(self):
        source = self.root / "cow_asref.rs"
        source.write_text(r"""
use std::borrow::Cow;

pub trait AppendLen {
    fn append_len(&mut self, out: &mut String) -> usize;
}
impl<'a> AppendLen for Cow<'a, str> {
    fn append_len(&mut self, out: &mut String) -> usize {
        out.push_str(self.as_ref());
        self.as_ref().len()
    }
}
impl<'a> AppendLen for &'a Cow<'a, str> {
    fn append_len(&mut self, out: &mut String) -> usize {
        out.push_str(self.as_ref());
        self.as_ref().len()
    }
}
fn make_owned(calls: &mut u32) -> Cow<'static, str> {
    *calls += 1;
    Cow::Owned("abc".to_string())
}
pub fn asref_effect(calls: &mut u32) -> usize {
    let mut cow = make_owned(calls);
    let mut out = String::new();
    let len = cow.append_len(&mut out);
    len + out.len() + (*calls as usize) + if out == "abc" { 100 } else { 0 }
}
pub fn asref_literal() -> usize {
    let mut cow = Cow::Borrowed("xy");
    let mut out = String::new();
    let len = cow.append_len(&mut out);
    len + out.len() + if out == "xy" { 100 } else { 0 }
}
pub fn bytes_asref(x: Cow<'static, [u8]>) -> usize {
    x.as_ref().len() + x.as_ref()[0] as usize
}
pub fn bytes_owned() -> usize {
    bytes_asref(Cow::Owned(vec![7, 8]))
}
pub fn bytes_borrowed() -> usize {
    bytes_asref(Cow::Borrowed(&[7, 8]))
}
pub struct Odd(Cow<'static, str>);
impl AsRef<str> for Odd {
    fn as_ref(&self) -> &str { "odd" }
}
pub fn custom_asref() -> usize {
    Odd(Cow::Owned("longer".into())).as_ref().len()
}
""")
        output = self.root / "port"
        report, items = self.translate(source, output)
        self.assertEqual(report["blocked"], 0)
        for name in [
            "std__borrow__Cow__a__str__append_len",
            "__a_std__borrow__Cow__a__str__append_len",
            "asref_effect",
            "asref_literal",
            "bytes_asref",
            "bytes_owned",
            "bytes_borrowed",
            "custom_asref",
        ]:
            self.assertIsNone(items[name]["todo"], name)
        oracle = self.root / "oracle.rs"
        oracle.write_text(source.read_text() + r"""
fn main() {
    println!("namespace baport");
    let mut calls = 0u32;
    let effect = asref_effect(&mut calls);
    println!("test \"cow as_ref effect and content\" {{");
    println!("    let calls: u32 = 0");
    println!("    assert asref_effect(mut calls) == {effect}u64");
    println!("    assert calls == {calls}u32");
    println!("}}");
    println!("test \"cow as_ref literal\" {{ assert asref_literal() == {}u64 }}", asref_literal());
    println!("test \"cow bytes as_ref owned\" {{ assert bytes_owned() == {}u64 }}", bytes_owned());
    println!("test \"cow bytes as_ref borrowed\" {{ assert bytes_borrowed() == {}u64 }}", bytes_borrowed());
    println!("test \"custom as_ref impl remains direct\" {{ assert custom_asref() == {}u64 }}", custom_asref());
}
""")
        binary = self.root / "oracle"
        subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition", "2024", oracle, "-o", binary], check=True)
        (output / "cow_asref_test.blood").write_bytes(subprocess.check_output([binary]))
        subprocess.run(["blood", "check", "--db", self.root / "check.db"], cwd=output, check=True)
        subprocess.run(["blood", "test", "--engine", "native", "--db", self.root / "test.db"], cwd=output, check=True)

    def test_lossy_utf8_keeps_variant_and_consumes_input_once(self):
        source = self.root / "lossy.rs"
        source.write_text(r"""
use std::borrow::Cow;

pub fn decode(bytes: &[u8]) -> Cow<'_, str> {
    String::from_utf8_lossy(bytes)
}
pub fn owned(bytes: &Vec<u8>) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}
pub fn once(hits: &mut i32) -> String {
    String::from_utf8_lossy({ *hits += 1; &[0xf0, 0x90, 0x80, 0x80] }).into_owned()
}
pub fn literal() -> String {
    String::from_utf8_lossy(&[0xe0, 0x80, 0x80]).into_owned()
}

struct Bytes;
impl std::ops::Deref for Bytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] { panic!("custom conversion") }
}
fn indirect(b: &Bytes) -> String { String::from_utf8_lossy(b).into_owned() }
""")
        output = self.root / "port"
        report, items = self.translate(source, output)
        self.assertEqual(report["blocked"], 1)
        self.assertTrue(items["indirect"]["todo"])
        oracle = self.root / "oracle.rs"
        oracle.write_text(source.read_text() + r"""
fn main() {
    println!("namespace baport");
    let mut cases: Vec<Vec<u8>> = vec![
        vec![], vec![0], "naïve 界 �".into(), vec![0x80, 0xbf, 0xc0, 0xaf],
        vec![0xe0, 0x80, 0x80], vec![0xed, 0xa0, 0x80], vec![0xf4, 0x90, 0x80, 0x80],
        vec![0xe2, 0x82], vec![0xf0, 0x90, 0x80], vec![0xc2, 0x41, 0x80],
        vec![0xf0, 0x90, 0x80, 0x41, 0xf5], vec![0xff, 0xe2, 0x82, 0xac, 0xfe],
    ];
    for len in 60..68 {
        let mut bytes = vec![0xff];
        bytes.extend("é".repeat(len / 2).as_bytes());
        bytes.extend([0xf0, 0x90, 0x80, 0x80, 0xc2]);
        cases.push(bytes);
    }
    for (i, bytes) in cases.iter().enumerate() {
        let result = decode(bytes);
        let borrowed = matches!(result, Cow::Borrowed(_));
        let expected = result.escape_unicode();
        println!("test \"lossy UTF-8 {i}\" {{");
        println!("    let input: Vec<u8> = {bytes:?}");
        println!("    let text = decode(input[..])");
        println!("    assert baCowStrIsBorrowed(text) == {borrowed}");
        println!("    assert baCowStrRead(text) == \"{expected}\"");
        println!("    assert owned(input) == \"{}\"", owned(bytes).escape_unicode());
        println!("}}");
    }
    let mut hits = 0;
    println!("test \"lossy argument\" {{");
    println!("    let calls: i32 = 0");
    println!("    assert once(mut calls) == \"{}\"", once(&mut hits).escape_unicode());
    println!("    assert calls == {hits}");
    println!("    assert literal() == \"{}\"", literal().escape_unicode());
    println!("}}");
}
""")
        binary = self.root / "oracle"
        subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition", "2024", oracle, "-o", binary],
                       check=True)
        (output / "lossy_test.blood").write_bytes(subprocess.check_output([binary]))
        subprocess.run(["blood", "check", "--db", self.root / "check.db"], cwd=output, check=True)
        subprocess.run(["blood", "test", "--engine", "native", "--db", self.root / "test.db"],
                       cwd=output, check=True)

    def test_lossy_utf16(self):
        source = self.root / "units.rs"
        source.write_text("""
pub fn decode(v: &[u16]) -> String { String::from_utf16_lossy(v) }
pub fn vector(v: &Vec<u16>) -> String { String::from_utf16_lossy(v) }
pub fn once(n: &mut usize) -> String {
    String::from_utf16_lossy({ *n += 1; &[0xd800, 0xd801, 0xdc00] })
}
struct Units;
impl std::ops::Deref for Units {
    type Target = [u16];
    fn deref(&self) -> &[u16] { panic!("custom conversion") }
}
fn indirect(v: &Units) -> String { String::from_utf16_lossy(v) }
""")
        output = self.root / "port"
        report, items = self.translate(source, output)
        self.assertEqual(report["blocked"], 1)
        self.assertTrue(items["indirect"]["todo"])
        oracle = self.root / "oracle.rs"
        oracle.write_text(source.read_text() + r"""
fn main() {
    println!("namespace baport");
    let cases = [
        vec![], vec![0, 97, 0xfffd, 0xffff], vec![0xd800], vec![0xdc00],
        vec![0xd7ff, 0xd800, 0xdc00, 0xdbff, 0xdfff, 0xe000],
        vec![0xd800, 0xd801, 0xdc01, 0xdc02], vec![0xd800, 65, 0xdfff],
        vec![0xdfff, 0xdbff], vec![0x1234, 0xd83d, 0xde00, 0x1234],
    ];
    for (i, units) in cases.iter().enumerate() {
        let text = decode(units);
        let expected = text.escape_unicode();
        println!("test \"lossy UTF-16 {i}\" {{");
        println!("    let input: Vec<u16> = {units:?}");
        println!("    assert decode(input[..]) == \"{expected}\"");
        println!("    assert vector(input) == \"{expected}\"");
        println!("}}");
    }
    let mut hits = 0;
    println!("test \"one evaluation\" {{");
    println!("    let hits: u64 = 0");
    println!("    assert once(mut hits) == \"{}\"", once(&mut hits).escape_unicode());
    println!("    assert hits == {hits}");
    println!("}}");
}
""")
        binary = self.root / "oracle"
        subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition", "2024", oracle, "-o", binary],
                       check=True)
        (output / "units_test.blood").write_bytes(subprocess.check_output([binary]))
        subprocess.run(["blood", "check", "--db", self.root / "check.db"], cwd=output, check=True)
        result = subprocess.check_output(
            ["blood", "test", "--engine", "native", "--db", self.root / "test.db"],
            cwd=output, text=True,
        )
        self.assertIn("picked=10 executed=10 passed=10 failed=0 skipped=0 refused=0", result)

    def test_observable_cow_variant_translates(self):
        source = self.root / "cow_negative.rs"
        source.write_text("""
use std::borrow::Cow;
fn variant(x: Cow<'_, str>) -> u32 {
    match x { Cow::Borrowed(_) => 1, Cow::Owned(_) => 2 }
}
fn variant_bytes(x: Cow<'_, [u8]>) -> u32 {
    match x { Cow::Borrowed(_) => 1, Cow::Owned(_) => 2 }
}
fn identity(x: Cow<'_, str>) -> Cow<'_, str> { x }
fn byte_owned(x: Vec<u8>) -> Cow<'static, [u8]> { Cow::Owned(x) }
pub fn run(n: u32) -> u32 { n }
""")
        report, items = self.translate(source, self.root / "port")
        for name in ["variant", "variant_bytes", "identity", "byte_owned", "run"]:
            self.assertIsNone(items[name]["todo"], name)
        self.assertEqual(report["translated"], 5)
        self.assertEqual(report["blocked"], 0)
        blood = "".join(p.read_text() for p in (self.root / "port").glob("*.blood") if p.is_file())
        self.assertIn(".Borrowed {", blood)
        self.assertIn("baCowStrIntoOwned", blood)


if __name__ == "__main__":
    unittest.main()
