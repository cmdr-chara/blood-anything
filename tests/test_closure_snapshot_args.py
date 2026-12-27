import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


POSITIVE = r'''
fn make_text(order: &mut u32, digit: u32) -> String {
    *order = *order * 10 + digit;
    if digit == 1 { "é".to_string() } else { "猫".to_string() }
}

pub fn ordered_inputs(n: u32) -> u32 {
    let mut order = 0;
    let combine = |a: &str, b: &str| (a.len() * 10 + b.len()) as u32 + n % 3;
    let lengths = combine(&make_text(&mut order, 1), &make_text(&mut order, 2));
    order * 100 + lengths
}

pub fn repeated_text(n: u32) -> u32 {
    let len = |d: &str| d.len() as u32 + n % 7;
    let mut owned = if n % 2 == 0 { "ab".to_string() } else { "abcde".to_string() };
    let first = len(&owned);
    owned.push('!');
    let second = len(&owned);
    first.wrapping_mul(100).wrapping_add(second).wrapping_add(owned.len() as u32)
}

pub fn direct_string(n: u32) -> u32 {
    let len = |d: &String| d.len() as u32;
    let owned = if n % 2 == 0 { "xy".to_string() } else { "xyzw".to_string() };
    let a = len(&owned);
    let b = len(&owned);
    a.wrapping_mul(10).wrapping_add(b).wrapping_add(n % 3)
}

pub fn vec_text(n: u32) -> u32 {
    let len = |d: &[u8]| d.len() as u32 + n % 5;
    let mut bytes = if n % 2 == 0 { vec![1u8, 2] } else { vec![1u8, 2, 3, 4] };
    let first = len(&bytes);
    bytes.push(9);
    let second = len(&bytes);
    first * 100 + second + bytes.len() as u32
}
'''

NEGATIVE = r'''
pub struct TextBox(String);
impl std::ops::Deref for TextBox {
    type Target = str;
    fn deref(&self) -> &str { &self.0 }
}
pub fn custom_deref(v: TextBox) -> u32 {
    let len = |d: &str| d.len() as u32;
    len(&v)
}

pub struct CloneRow { value: u32 }
impl Clone for CloneRow {
    fn clone(&self) -> Self { CloneRow { value: self.value + 1 } }
}
pub fn handwritten_vec(n: u32) -> u32 {
    let rows = vec![CloneRow { value: n }];
    let read = |d: &[CloneRow]| d.len() as u32;
    read(&rows)
}
pub fn boxed_vec(n: u32) -> u32 {
    let rows = Box::new(vec![n as u8]);
    let read = |d: &[u8]| d.len() as u32;
    read(&rows)
}

pub fn cell_vec(n: u32) -> u32 {
    let rows = vec![std::cell::Cell::new(n)];
    let read = |d: &[std::cell::Cell<u32>]| d.len() as u32;
    read(&rows)
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ClosureSnapshotArguments(unittest.TestCase):
    def test_borrowed_snapshot_arguments_differentially(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "positive.rs"
            source.write_text(POSITIVE)
            port = root / "port"
            subprocess.run([*CLI, source, port, "--verify"], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["blocked"], 0)
            self.assertCountEqual(
                report["verified_symbols"], ["repeated_text", "direct_string", "vec_text", "ordered_inputs"]
            )
            self.assertEqual(report["verified_samples"], 128)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            (port / "closure_snapshot_test.blood").write_text("""namespace baport
test "closure snapshot arguments" {
    assert ordered_inputs(0) == 1223
    assert repeated_text(0) == 206
    assert repeated_text(1) == 613
    assert direct_string(0) == 22
    assert direct_string(1) == 45
    assert vec_text(0) == 206
    assert vec_text(1) == 511
}
""")
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "closure_snapshot_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "native.db"), "test", "--engine", "native", "closure_snapshot_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)

    def test_effectful_or_mutable_snapshots_stay_todo(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "negative.rs"
            source.write_text(NEGATIVE)
            port = root / "negative-port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["custom_deref", "handwritten_vec", "cell_vec", "boxed_vec"]:
                self.assertEqual(items[name]["todo"], "non-scalar closure argument", name)


if __name__ == "__main__":
    unittest.main()
