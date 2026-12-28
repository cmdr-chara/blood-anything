import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


@unittest.skipUnless(
    shutil.which("rustup") and shutil.which("blood")
    and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires Blood and the pinned rustc-dev nightly",
)
class TypedIteratorFunctionItems(unittest.TestCase):
    def translate(self, code, *args):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "callbacks.rs"
            source.write_text(code)
            port = root / "port"
            result = subprocess.run([*CLI, source, port, *args], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            subprocess.run(["blood", "check"], cwd=port, check=True)
            return json.loads((port / "translation.json").read_text())

    def test_text_function_items_differentially(self):
        report = self.translate(r"""
fn hash(xs: &[String]) -> u32 {
    let mut acc = 0u32;
    for x in xs {
        acc = acc.wrapping_mul(37).wrapping_add(1);
        for b in x.bytes() { acc = acc.wrapping_mul(31).wrapping_add(b as u32); }
    }
    acc
}
pub fn trimmed(n: u32) -> u32 {
    let mut calls = 0;
    let fields: Vec<String> = {
        calls += 1;
        if n % 2 == 0 { ";\u{2003}猫;é \t;" } else { "  ; a ;\u{a0}௧;\u{1c}" }
    }.split(';').map(str::trim).map(str::to_owned).collect();
    hash(&fields) ^ calls
}
pub fn owned(n: u32) -> u32 {
    let s = if n % 2 == 0 { "" } else { " a;猫 ;é;;" };
    let parts: Vec<String> = s.split(';').map(str::to_string).collect();
    let words: Vec<String> = s.split_whitespace().map(String::from).collect();
    hash(&parts).wrapping_mul(17).wrapping_add(hash(&words))
}
fn from_slices(input: Vec<&str>) -> Vec<String> {
    input.into_iter().map(str::to_string).collect()
}
pub fn split_owned(n: u32) -> u32 {
    let s = if n % 2 == 0 { "Axe" } else { "猫" };
    hash(&from_slices(vec!["", s, "Cooking"]))
}
pub fn borrowed(n: u32) -> u32 {
    let xs: Vec<String> = " cat;猫 ; ;".split(';').map(str::to_owned).collect();
    let ys: Vec<&str> = xs.iter().map(String::as_str).map(str::trim).collect();
    let mut acc = xs.iter().map(String::as_str).map(str::len).sum::<usize>() as u32;
    for y in ys { acc = acc.wrapping_mul(31).wrapping_add(y.len() as u32); }
    acc ^ (";猫".split(';').skip((n % 3) as usize).any(str::is_empty) as u32)
}
pub fn optional(n: u32) -> u32 {
    let s = if n % 2 == 0 { Some("é") } else { None };
    let name = s.map(str::to_string);
    name.as_ref().map(String::as_str).map(str::len).unwrap_or(7) as u32
}
""", "--verify", "--edges", "--count", "40")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(
            report["verified_symbols"], ["trimmed", "owned", "split_owned", "borrowed", "optional"]
        )
        self.assertEqual(report["verified_samples"], 200)

    def test_reject_lookalikes_and_effectful_callbacks(self):
        report = self.translate(r"""
struct Custom;
impl Custom {
    fn trim(_: &str) -> &str { "custom" }
}
impl ToString for Custom {
    fn to_string(&self) -> String { "manual".to_owned() }
}
pub fn fake(s: &str) -> usize { s.split(';').map(Custom::trim).count() }
pub fn manual() -> usize { [Custom].iter().map(ToString::to_string).count() }
pub fn from_char(s: &str) -> usize { s.chars().map(String::from).count() }
pub fn effects(s: &str) -> usize {
    let mut calls = 0;
    let n = s.split(';').map({ calls += 1; str::trim }).count();
    n + calls
}
pub fn pointer(s: &str, f: fn(&str) -> &str) -> usize { s.split(';').map(f).count() }
""")
        items = {f["name"]: f for f in report["functions"]}
        self.assertEqual(items["fake"]["todo"], "unsupported function callback")
        self.assertEqual(items["pointer"]["todo"], "iterator fn pointer callback")
        self.assertIsNone(items["manual"]["todo"])
        for name in ["from_char", "effects"]:
            self.assertEqual(items[name]["todo"], "iterator callback is not a closure", name)


if __name__ == "__main__":
    unittest.main()
