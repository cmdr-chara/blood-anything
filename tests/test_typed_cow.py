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
