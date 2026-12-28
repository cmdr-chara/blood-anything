"""Exact primitive Vec::dedup lowering."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed

APP = r'''
pub fn dedup_u8(mut values: Vec<u8>) -> Vec<u8> {
    values.dedup();
    values
}
pub fn dedup_f64(mut values: Vec<f64>) -> Vec<f64> {
    values.dedup();
    values
}
pub fn dedup_bool(mut values: Vec<bool>) -> Vec<bool> {
    values.dedup();
    values
}
pub fn dedup_reused(mut values: Vec<u8>) -> (Vec<u8>, usize) {
    values.dedup();
    let len = values.len();
    (values, len)
}
pub struct EqEffect(pub u8);
impl PartialEq for EqEffect {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}
pub fn dedup_effect(mut values: Vec<EqEffect>) -> Vec<EqEffect> {
    values.dedup();
    values
}
pub fn dedup_wide(mut values: Vec<u128>) -> Vec<u128> {
    values.dedup();
    values
}
pub fn dedup_tuple(mut values: Vec<(u8, u8)>) -> Vec<(u8, u8)> {
    values.dedup();
    values
}
'''

ORACLE = r'''
fn main() {
    assert_eq!(app::dedup_u8(vec![]), Vec::<u8>::new());
    assert_eq!(app::dedup_u8(vec![1, 1, 2, 2, 2, 1, 1, 3]), vec![1, 2, 1, 3]);
    assert_eq!(app::dedup_u8(vec![4, 5, 6]), vec![4, 5, 6]);
    assert_eq!(app::dedup_u8(vec![9]), vec![9]);
    assert_eq!(app::dedup_bool(vec![true, true, false, false, true]), vec![true, false, true]);
    let nan = f64::NAN;
    let floats = app::dedup_f64(vec![nan, nan, 1.0, 1.0, 2.0, 1.0]);
    assert_eq!(floats.len(), 5);
    assert!(floats[0].is_nan());
    assert!(floats[1].is_nan());
    assert_eq!(floats[2..], [1.0, 2.0, 1.0]);
    let neg_zero = f64::from_bits(1u64 << 63);
    let pos_zero = f64::from_bits(0);
    let neg_first = app::dedup_f64(vec![neg_zero, pos_zero]);
    assert_eq!(neg_first.len(), 1);
    assert_eq!(neg_first[0].to_bits(), 1u64 << 63);
    let pos_first = app::dedup_f64(vec![pos_zero, neg_zero]);
    assert_eq!(pos_first.len(), 1);
    assert_eq!(pos_first[0].to_bits(), 0);
    let nan1 = f64::from_bits(0x7ff8000000000001);
    let nan2 = f64::from_bits(0x7ff8000000000002);
    let nans = app::dedup_f64(vec![nan1, nan1, nan2, nan1]);
    assert_eq!(nans.len(), 4);
    assert_eq!(
        nans.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
        vec![nan1.to_bits(), nan1.to_bits(), nan2.to_bits(), nan1.to_bits()]
    );
    let (reused, len) = app::dedup_reused(vec![7, 7, 8]);
    assert_eq!(len, 2);
    assert_eq!(reused, vec![7, 8]);
}
'''

@unittest.skipUnless(installed(), "requires Blood and pinned rustc-dev")
class VecDedup(unittest.TestCase):
    def test_primitive_dedup_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            package = root / "app"
            (package / "src").mkdir(parents=True)
            (package / "Cargo.toml").write_text('[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n')
            (package / "src/lib.rs").write_text(APP)
            (package / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=package, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            subprocess.run([*CLI, package / "Cargo.toml", port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in ["dedup_u8", "dedup_f64", "dedup_bool", "dedup_reused"]:
                self.assertIsNone(functions[name]["todo"], (name, functions[name]["todo"]))
            self.assertIsNotNone(functions["dedup_effect"]["todo"])
            self.assertIsNotNone(functions["dedup_wide"]["todo"])
            self.assertIsNotNone(functions["dedup_tuple"]["todo"])

            (port / "dedup_test.blood").write_text(r'''namespace baport
test "primitive vec dedup" {
    let empty: Vec<u8> = []
    assert dedup_u8(empty) == []
    assert dedup_u8([1u8, 1u8, 2u8, 2u8, 2u8, 1u8, 1u8, 3u8]) == [1u8, 2u8, 1u8, 3u8]
    assert dedup_u8([4u8, 5u8, 6u8]) == [4u8, 5u8, 6u8]
    assert dedup_u8([9u8]) == [9u8]
    assert dedup_bool([true, true, false, false, true]) == [true, false, true]
    let floats = dedup_f64([0.0f64/0.0f64, 0.0f64/0.0f64, 1.0f64, 1.0f64, 2.0f64, 1.0f64])
    assert floats.len() == 5u64
    assert floats[0].is_nan()
    assert floats[1].is_nan()
    assert floats[2] == 1.0f64
    assert floats[3] == 2.0f64
    assert floats[4] == 1.0f64
    let neg_first = dedup_f64([f64.from_bits(9223372036854775808u64), f64.from_bits(0u64)])
    assert neg_first.len() == 1u64
    assert neg_first[0].to_bits() == 9223372036854775808u64
    let pos_first = dedup_f64([f64.from_bits(0u64), f64.from_bits(9223372036854775808u64)])
    assert pos_first.len() == 1u64
    assert pos_first[0].to_bits() == 0u64
    let nan1 = f64.from_bits(9221120237041090561u64)
    let nan2 = f64.from_bits(9221120237041090562u64)
    let nans = dedup_f64([nan1, nan1, nan2, nan1])
    assert nans.len() == 4u64
    assert nans[0].to_bits() == 9221120237041090561u64
    assert nans[1].to_bits() == 9221120237041090561u64
    assert nans[2].to_bits() == 9221120237041090562u64
    assert nans[3].to_bits() == 9221120237041090561u64
    let (reused, len) = dedup_reused([7u8, 7u8, 8u8])
    assert len == 2u64
    assert reused == [7u8, 8u8]
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."], cwd=port, env=env, capture_output=True, text=True)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(["blood", "test", "dedup_test.blood", "--engine", "native", "--db", root / "native.db"], cwd=port, env=env, capture_output=True, text=True)
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)

if __name__ == "__main__":
    unittest.main()
