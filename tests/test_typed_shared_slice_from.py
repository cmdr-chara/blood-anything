import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r'''
use std::rc::Rc;
use std::sync::Arc;

pub struct Strings { pub values: Vec<String> }
pub fn snapshot(input: &Strings) -> Arc<[String]> {
    Arc::from(input.values.as_slice())
}
pub fn local(input: &[String]) -> Rc<[String]> { input.into() }
pub fn bytes(input: &[u8], trace: &mut u64) -> Arc<[u8]> {
    Arc::from({ *trace += 1; input })
}

pub struct Element(pub u64);
impl Clone for Element {
    fn clone(&self) -> Self { panic!("clone effect") }
}
pub fn custom(input: &[Element]) -> Arc<[Element]> { Arc::from(input) }
pub fn count(input: &Arc<[String]>) -> usize { Arc::strong_count(input) }
'''

ORACLE = r'''
fn main() {
    let mut strings = Strings { values: vec!["é".into(), "".into(), "é".into()] };
    let copy = snapshot(&strings);
    let other = local(&strings.values);
    strings.values.clear();
    assert_eq!(&*copy, ["é", "", "é"]);
    assert_eq!(&*other, &*copy);
    assert!(snapshot(&strings).is_empty());
    let mut trace = 0;
    assert_eq!(&*bytes(&[3, 4], &mut trace), [3, 4]);
    assert_eq!(trace, 1);
    assert!(std::panic::catch_unwind(|| custom(&[Element(5)])).is_err());
}
'''

BLOOD = '''
test "shared snapshots are independent and evaluate their input once" {
    let source = Strings { values: ["é", "", "é"] }
    let copied = snapshot(source)
    let other = local(source.values)
    source.values = []
    assert copied.len() == 3 && copied[0] == "é" && copied[1] == "" && copied[2] == "é"
    assert other.len() == 3 && other[0] == "é" && other[1] == "" && other[2] == "é"
    assert snapshot(source).len() == 0
    let trace = 0u64
    let values: Vec<u8> = [3, 4]
    let result = bytes(values, mut trace)
    assert trace == 1 && result.len() == 2 && result[0] == 3 && result[1] == 4
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class SharedSliceFrom(unittest.TestCase):
    def test_shared_snapshots(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "input.rs"
            src.write_text(SOURCE + ORACLE)
            binary = root / "oracle"
            subprocess.run(["rustc", "+" + TOOLCHAIN, "--edition=2024", src, "-o", binary], check=True)
            subprocess.run([binary], check=True, capture_output=True)
            src.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, src, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            for name in ("snapshot", "local", "bytes"):
                self.assertIsNone(todos[name], name)
            for name in ("custom", "count"):
                self.assertIsNotNone(todos[name], name)
            with (port / "port.blood").open("a") as output:
                output.write(BLOOD)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            result = subprocess.run(
                ["blood", "check", "--json", "--all-errors"], cwd=port, env=env,
                capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertTrue(json.loads(result.stdout)["ok"])
            tested = subprocess.run(
                ["blood", "test", "--engine", "native", "port.blood"], cwd=port, env=env,
                capture_output=True, text=True,
            )
            self.assertEqual(tested.returncode, 0, tested.stdout + tested.stderr)
            self.assertIn("executed=1 passed=1", tested.stdout)
