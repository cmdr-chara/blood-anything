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
class IntoIteratorCallback(unittest.TestCase):
    def test_vec_into_iter_into_callback_and_view_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    Text(String),
    List(Vec<Out>),
}

impl From<String> for Out {
    fn from(value: String) -> Self { Out::Text(value) }
}

impl<T: Into<Out>> From<Vec<T>> for Out {
    fn from(value: Vec<T>) -> Self {
        Out::List(value.into_iter().map(Into::into).collect())
    }
}

pub fn convert<T: Into<Out>>(value: Vec<T>) -> Out {
    Out::from(value)
}

pub fn convert_slice<T: Clone + Into<Out>>(value: &[T]) -> Out {
    Out::List(value.iter().cloned().map(Into::into).collect())
}

pub fn convert_indirect<T: Into<Out>>(value: Vec<T>) -> Out {
    let callback = Into::into;
    Out::List(value.into_iter().map(callback).collect())
}

pub fn summary(value: &Out) -> String {
    match value {
        Out::Text(text) => format!("T:{text}"),
        Out::List(items) => {
            let parts: Vec<String> = items.iter().map(summary).collect();
            format!("L{}[{}]", items.len(), parts.join(","))
        }
    }
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["Out_from_2"]["todo"])
            self.assertIsNone(items["convert"]["todo"])
            self.assertIsNone(items["convert_slice"]["todo"])
            self.assertEqual(items["convert_indirect"]["todo"], "value std::convert::Into::into")

            check_env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors", "port.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=check_env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            check_report = json.loads(check.stdout)
            self.assertTrue(check_report["ok"])
            self.assertEqual(check_report["diagnostics"], [])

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

fn expect_list(move value: Out, len: u64) -> Vec<Out> {
    match move value {
        .List { field0: items } => {
            assert items.len() == len
            items
        }
        .Text { field0: _ } => { assert false }
    }
}

test "direct generic into conversion" {
    let empty: Vec<str> = []
    let empty_items = expect_list(move convert<str>(move empty), 0)
    assert empty_items.len() == 0

    let one: Vec<str> = ["xyz"]
    let one_items = expect_list(move convert<str>(move one), 1)
    expect_text(move one_items[0].clone(), "xyz")

    let two: Vec<str> = ["a", "bc"]
    let two_items = expect_list(move convert<str>(move two), 2)
    expect_text(move two_items[0].clone(), "a")
    expect_text(move two_items[1].clone(), "bc")

    let slice: [str] = ["x", "yz"]
    let slice_items = expect_list(move convert_slice<str>(slice), 2)
    expect_text(move slice_items[0].clone(), "x")
    expect_text(move slice_items[1].clone(), "yz")
}
""")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "direct_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=check_env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)

            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + r"""
fn main() {
    let empty: Vec<String> = vec![];
    println!("empty {}", summary(&convert(empty)));
    println!("one {}", summary(&convert(vec!["xyz".to_string()])));
    println!("two {}", summary(&convert(vec!["a".to_string(), "bc".to_string()])));
    println!("slice {}", summary(&convert_slice(&["x".to_string(), "yz".to_string()])));
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            output = subprocess.check_output([binary], text=True)
            self.assertEqual(
                output,
                "empty L0[]\none L1[T:xyz]\ntwo L2[T:a,T:bc]\nslice L2[T:x,T:yz]\n",
            )
