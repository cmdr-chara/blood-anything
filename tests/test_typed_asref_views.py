import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
import re

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

SKILL = ROOT / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


SOURCE = """use std::borrow::Cow;

fn find_byte(needle: u8, haystack: &[u8]) -> Option<usize> {
    haystack.iter().position(|byte| *byte == needle)
}

pub fn bytes_noexpansion<T: AsRef<[u8]>>(replacement: &T) -> Option<bool> {
    let replacement = replacement.as_ref();
    match find_byte(b'$', replacement) {
        Some(_) => None,
        None => Some(replacement.len() % 2 == 0),
    }
}

pub fn text_noexpansion<T: AsRef<str>>(replacement: &T) -> Option<bool> {
    let replacement = replacement.as_ref();
    match find_byte(b'$', replacement.as_bytes()) {
        Some(_) => None,
        None => Some(replacement.len() % 2 == 0),
    }
}

pub fn bytes_slice(x: &mut &[u8]) -> Option<bool> { bytes_noexpansion(x) }
pub fn bytes_vec(x: &mut Vec<u8>) -> Option<bool> { bytes_noexpansion(x) }
pub fn bytes_vec_shared(x: &&Vec<u8>) -> Option<bool> { bytes_noexpansion(x) }
pub fn bytes_cow(x: &mut Cow<'_, [u8]>) -> Option<bool> { bytes_noexpansion(x) }
pub fn bytes_cow_shared(x: &&Cow<'_, [u8]>) -> Option<bool> { bytes_noexpansion(x) }
pub fn text_str(x: &mut &str) -> Option<bool> { text_noexpansion(x) }
pub fn text_string(x: &mut String) -> Option<bool> { text_noexpansion(x) }
pub fn text_string_shared(x: &&String) -> Option<bool> { text_noexpansion(x) }
pub fn text_cow(x: &mut Cow<'_, str>) -> Option<bool> { text_noexpansion(x) }
pub fn text_cow_shared(x: &&Cow<'_, str>) -> Option<bool> { text_noexpansion(x) }
pub fn literal() -> Option<bool> { text_noexpansion(&"abcd") }
pub fn effect(calls: &mut usize) -> Option<bool> {
    text_noexpansion(&{ *calls += 1; "abcd" })
}

fn score(value: Option<bool>) -> u32 {
    match value {
        Some(false) => 0,
        Some(true) => 1,
        None => 2,
    }
}

pub fn numeric(seed: u32) -> u32 {
    let dollar = seed % 2 == 1;
    let mut byte_vec = if dollar { vec![b'$', 1, 2] } else { vec![1, 2, 3] };
    let byte_vec_shared_value = if dollar { vec![b'$', 1, 2] } else { vec![1, 2, 3] };
    let byte_vec_ref = &byte_vec_shared_value;
    let borrowed_bytes: &[u8] = if dollar { b"$x" } else { b"xx" };
    let mut borrowed_byte_cow = Cow::Borrowed(borrowed_bytes);
    let shared_byte_cow = Cow::Borrowed(borrowed_bytes);
    let borrowed_byte_ref = &shared_byte_cow;
    let mut owned_byte_cow: Cow<'_, [u8]> = Cow::Owned(if dollar { vec![b'$', 1] } else { vec![1, 2] });

    let mut text_owned = if dollar { "$ab".to_owned() } else { "abc".to_owned() };
    let text_shared_value = if dollar { "$ab".to_owned() } else { "abc".to_owned() };
    let text_owned_ref = &text_shared_value;
    let borrowed_text = if dollar { "$x" } else { "xx" };
    let mut borrowed_text_cow = Cow::Borrowed(borrowed_text);
    let shared_text_cow = Cow::Borrowed(borrowed_text);
    let borrowed_text_ref = &shared_text_cow;
    let mut owned_text_cow: Cow<'_, str> = Cow::Owned(if dollar { "$x".to_owned() } else { "xx".to_owned() });

    let mut calls = 0usize;

    let values = [
        score(bytes_vec(&mut byte_vec)),
        score(bytes_vec_shared(&byte_vec_ref)),
        score(bytes_cow(&mut borrowed_byte_cow)),
        score(bytes_cow_shared(&borrowed_byte_ref)),
        score(bytes_cow(&mut owned_byte_cow)),
        score(text_string(&mut text_owned)),
        score(text_string_shared(&text_owned_ref)),
        score(text_cow(&mut borrowed_text_cow)),
        score(text_cow_shared(&borrowed_text_ref)),
        score(text_cow(&mut owned_text_cow)),
        score(literal()),
        score(effect(&mut calls)),
    ];
    let mut total = calls as u32;
    let mut power = 1u32;
    for value in values {
        total = total.wrapping_add(value.wrapping_mul(power));
        power = power.wrapping_mul(3);
    }
    total
}

fn layout<T: AsRef<[u8]>>(src: &T) -> usize {
    src.as_ref().len() + std::mem::size_of::<T>()
}
pub fn observes_layout(bytes: &[u8; 3]) -> usize { layout(bytes) }
"""

ORACLE_MAIN = """
fn main() {
    let arr = [1u8, 2, 3];
    let mut slice = &arr[..];
    assert_eq!(bytes_slice(&mut slice), Some(false));
    let dollar_arr = [b'$', 2, 3];
    let mut dollar_slice = &dollar_arr[..];
    assert_eq!(bytes_slice(&mut dollar_slice), None);

    let mut vec = vec![1u8, 2, 3];
    assert_eq!(bytes_vec(&mut vec), Some(false));
    let shared_vec = vec![1u8, 2, 3];
    let shared_vec_ref = &shared_vec;
    assert_eq!(bytes_vec_shared(&shared_vec_ref), Some(false));
    let mut dollar_vec = vec![b'$', 2, 3];
    assert_eq!(bytes_vec(&mut dollar_vec), None);

    let borrowed_bytes: Cow<'_, [u8]> = Cow::Borrowed(b"xx");
    let mut borrowed_bytes_mut = borrowed_bytes.clone();
    assert_eq!(bytes_cow(&mut borrowed_bytes_mut), Some(true));
    let borrowed_bytes_ref = &borrowed_bytes;
    assert_eq!(bytes_cow_shared(&borrowed_bytes_ref), Some(true));
    let mut owned_bytes: Cow<'_, [u8]> = Cow::Owned(vec![1, 2]);
    assert_eq!(bytes_cow(&mut owned_bytes), Some(true));
    let dollar_bytes: Cow<'_, [u8]> = Cow::Borrowed(b"$x");
    let dollar_bytes_ref = &dollar_bytes;
    assert_eq!(bytes_cow_shared(&dollar_bytes_ref), None);

    let mut text = "abc";
    assert_eq!(text_str(&mut text), Some(false));
    let mut owned = "abc".to_owned();
    assert_eq!(text_string(&mut owned), Some(false));
    let shared = "abc".to_owned();
    let shared_ref = &shared;
    assert_eq!(text_string_shared(&shared_ref), Some(false));
    let mut dollar_owned = "$ab".to_owned();
    assert_eq!(text_string(&mut dollar_owned), None);

    let borrowed_text: Cow<'_, str> = Cow::Borrowed("xx");
    let mut borrowed_text_mut = borrowed_text.clone();
    assert_eq!(text_cow(&mut borrowed_text_mut), Some(true));
    let borrowed_text_ref = &borrowed_text;
    assert_eq!(text_cow_shared(&borrowed_text_ref), Some(true));
    let mut owned_text: Cow<'_, str> = Cow::Owned("xx".to_owned());
    assert_eq!(text_cow(&mut owned_text), Some(true));
    let dollar_text: Cow<'_, str> = Cow::Borrowed("$x");
    let dollar_text_ref = &dollar_text;
    assert_eq!(text_cow_shared(&dollar_text_ref), None);

    assert_eq!(literal(), Some(true));
    let mut calls = 0usize;
    assert_eq!(effect(&mut calls), Some(true));
    assert_eq!(calls, 1);
    assert_ne!(numeric(0), numeric(1));
}
"""

BEHAVIOR = """namespace baport

struct Both { bytes: [u8; 3], text: str }
impl BaTrait_std_convert_AsRef for Both {
    fn as_ref__u8_(arg0: Self) -> [u8] { arg0.bytes[..] }
    fn as_ref_str(arg0: Self) -> str { (arg0.text).clone() }
}

test "direct generic asref bodies use handwritten impls" {
    assert bytes_noexpansion<Both>(Both { bytes: [1u8, 2u8, 3u8], text: "abc" }) == .Some(false)
    assert bytes_noexpansion<Both>(Both { bytes: [36u8, 2u8, 3u8], text: "abc" }) == .None
    assert text_noexpansion<Both>(Both { bytes: [1u8, 2u8, 3u8], text: "abc" }) == .Some(false)
    assert text_noexpansion<Both>(Both { bytes: [1u8, 2u8, 3u8], text: "$$ab" }) == .None
}

test "standard transparent asref views match rust" {
    let bytes: Vec<u8> = [1u8, 2u8, 3u8]
    assert bytes_slice(mut bytes[..]) == .Some(false)
    assert bytes_vec(mut bytes) == .Some(false)
    assert bytes == [1u8, 2u8, 3u8]
    assert bytes_vec_shared([1u8, 2u8, 3u8]) == .Some(false)
    let dollar_bytes: Vec<u8> = [36u8, 2u8, 3u8]
    assert bytes_vec(mut dollar_bytes) == .None

    let text = "abc".clone()
    assert text_str(mut text) == .Some(false)
    assert text == "abc"
    let dollar_text = "$$ab".clone()
    assert text_string(mut dollar_text) == .None
    assert text_string_shared("abc") == .Some(false)
    assert literal() == .Some(true)
    let calls = 0u64
    assert effect(mut calls) == .Some(true)
    assert calls == 1u64
}

test "cow asref reads borrowed and owned payloads" {
    let borrowed_bytes = BaCowBytes.Borrowed { field0: [120u8, 120u8] }
    assert bytes_cow(mut borrowed_bytes) == .Some(true)
    assert bytes_cow_shared(BaCowBytes.Borrowed { field0: [36u8, 120u8] }) == .None
    let owned_bytes = BaCowBytes.Owned { field0: [1u8, 2u8] }
    assert bytes_cow(mut owned_bytes) == .Some(true)

    let borrowed_text = BaCowStr.Borrowed { field0: "xx" }
    assert text_cow(mut borrowed_text) == .Some(true)
    assert text_cow_shared(BaCowStr.Borrowed { field0: "$$x" }) == .None
    let owned_text = BaCowStr.Owned { field0: "xx" }
    assert text_cow(mut owned_text) == .Some(true)
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedAsRefViews(unittest.TestCase):
    def test_transparent_as_ref_views_and_layout_negative(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "views.rs"
            source.write_text(SOURCE)
            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle-bin"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2021", oracle, "-o", binary],
                check=True,
            )
            subprocess.run([binary], check=True)

            port = root / "port"
            subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "12"],
                check=True,
            )
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_symbols"], ["numeric"])
            self.assertEqual(report["verified_samples"], 12)
            items = {item["name"]: item for item in report["functions"]}
            positive = {
                "bytes_noexpansion",
                "text_noexpansion",
                "bytes_slice",
                "bytes_vec",
                "bytes_vec_shared",
                "bytes_cow",
                "bytes_cow_shared",
                "text_str",
                "text_string",
                "text_string_shared",
                "text_cow",
                "text_cow_shared",
                "literal",
                "effect",
                "numeric",
            }
            for name in positive:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["layout"]["todo"], "size_of of a generic type")
            blood = (port / "module.blood").read_text()
            self.assertIn("bytes_noexpansion____u8_", blood)
            self.assertIn("text_noexpansion___str", blood)
            self.assertIn("baCowBytesRead((x).clone())", blood)
            self.assertIn("baCowStrRead((x).clone())", blood)

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            (port / "behavior.blood").write_text(BEHAVIOR)
            db = root / "native" / "native.db"
            db.parent.mkdir()
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(db)],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=3 passed=3", result.stdout + result.stderr)
