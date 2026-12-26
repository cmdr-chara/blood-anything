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


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class OwnedVecIntoSemantics(unittest.TestCase):
    def translate(self, root, name, text):
        source = root / f"{name}.rs"
        source.write_text(text)
        port = root / name
        subprocess.run([*CLI, source, port], check=True)
        return source, port

    def test_linear_order_early_break_generic_and_large_vec(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source, port = self.translate(root, "linear", r"""pub enum Out {
    Text(String),
    List(Vec<Out>),
}

impl From<String> for Out {
    fn from(value: String) -> Self { Out::Text(value) }
}

pub fn convert<T: Into<Out>>(value: Vec<T>) -> Out {
    Out::List(value.into_iter().map(Into::into).collect())
}

pub fn keep(values: Vec<String>, removed: &[bool]) -> Vec<String> {
    values.into_iter().zip(removed.iter())
        .filter(|(_, flag)| !**flag)
        .map(|(item, _)| item)
        .collect()
}

pub fn take_owned<T>(value: Vec<T>, limit: u64) -> u64 {
    let mut seen = 0u64;
    for _item in value.into_iter() {
        seen += 1;
        if seen == limit {
            break;
        }
    }
    seen
}

pub fn sum_owned(values: Vec<u64>, limit: u64) -> u64 {
    let mut total = 0u64;
    for item in values.into_iter() {
        total = total * 10 + item;
        if total >= limit {
            break;
        }
    }
    total
}
""")
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["convert"]["todo"])
            self.assertIsNone(items["keep"]["todo"])
            self.assertIsNone(items["take_owned"]["todo"])
            self.assertIsNone(items["sum_owned"]["todo"])
            generated = (port / "port.blood").read_text()
            self.assertIn("in move ", generated)
            self.assertNotIn(".remove(0)", generated)

            (port / "direct_test.blood").write_text("""namespace baport

impl BaTrait_std_convert_Into<Out> for str {
    fn into_T(move arg0: str) -> Out { Out_from(move arg0) }
}

fn expect_text(move value: Out, expected: str) {
    match move value {
        .Text { field0: text } => assert text == expected,
        .List { field0: _ } => assert false,
    }
}

test "generic early break and order" {
    let words: Vec<str> = ["a", "b", "c", "d"]
    let removed: Vec<bool> = [false, true, false]
    let result = keep(move words, removed)
    assert result.len() == 2
    assert result[0] == "a"
    assert result[1] == "c"
    assert removed.len() == 3
    let texts: Vec<str> = ["a", "b", "c", "d", "e"]
    assert take_owned<str>(move texts, 3) == 3
    assert sum_owned(move [7u64, 8u64, 9u64], 78) == 78
    assert sum_owned(move [7u64, 8u64, 9u64], 1000) == 789
}

test "conversion preserves forward order" {
    let values: Vec<str> = ["first", "second", "third"]
    match convert<str>(move values) {
        .List { field0: items } => {
            expect_text(move items[0].clone(), "first")
            expect_text(move items[1].clone(), "second")
            expect_text(move items[2].clone(), "third")
        }
        .Text { field0: _ } => assert false,
    }
}

test "large conversion is linear enough" {
    let values: Vec<str> = []
    let i: u64 = 0
    while i < 50000 {
        values.push("abcd")
        i += 1
    }
    match convert<str>(move values) {
        .List { field0: items } => assert items.len() == 50000,
        .Text { field0: _ } => assert false,
    }
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "direct_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=3", runtime.stdout + runtime.stderr)
            self.assertIn("passed=3", runtime.stdout + runtime.stderr)

            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + r"""
fn main() {
    let words = ["a", "b", "c", "d"].map(String::from).to_vec();
    assert_eq!(keep(words, &[false, true, false]), ["a", "c"]);
    println!("sum_break {}", sum_owned(vec![7, 8, 9], 78));
    println!("sum_all {}", sum_owned(vec![7, 8, 9], 1000));
    println!("take {}", take_owned(vec!["a", "b", "c", "d", "e"], 3));
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            output = subprocess.check_output([binary], text=True)
            self.assertEqual(output, "sum_break 78\nsum_all 789\ntake 3\n")

    def test_multiple_into_targets_are_rejected_not_miscompiled(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            _, port = self.translate(root, "multi", r"""pub enum Out { Text(String), List(Vec<Out>) }
pub enum Out2 { Text(String), List(Vec<Out2>) }
impl From<String> for Out { fn from(value: String) -> Self { Out::Text(value) } }
impl From<String> for Out2 { fn from(value: String) -> Self { Out2::Text(value) } }
pub fn convert_two<T: Into<Out> + Into<Out2>>(left: Vec<T>, right: Vec<T>) -> u64 {
    let a: Vec<Out> = left.into_iter().map(Into::into).collect();
    let b: Vec<Out2> = right.into_iter().map(Into::into).collect();
    a.len() as u64 + b.len() as u64
}
""")
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNotNone(items["convert_two"]["todo"])
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors", "port.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertTrue(json.loads(check.stdout)["ok"])

    def test_custom_drop_element_type_stays_unrepresentable(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            _, port = self.translate(root, "drop", r"""pub enum Out { Text(String), List(Vec<Out>) }
pub struct D(pub u64);
impl Drop for D { fn drop(&mut self) {} }
impl From<D> for Out { fn from(value: D) -> Self { Out::Text(value.0.to_string()) } }
pub fn convert<T: Into<Out>>(value: Vec<T>) -> Out {
    Out::List(value.into_iter().map(Into::into).collect())
}
pub fn root() -> u64 {
    match convert(vec![D(1), D(2)]) { Out::List(v) => v.len() as u64, _ => 0 }
}
""")
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["convert"]["todo"])
            self.assertEqual(items["Out_from"]["todo"], "unsupported item D")
            self.assertEqual(items["root"]["todo"], "unsupported item D")
