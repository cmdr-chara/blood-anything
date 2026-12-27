import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate"]


def installed():
    return shutil.which("blood") and shutil.which("rustc")


@unittest.skipUnless(installed(), "requires Blood and rustc")
class OperatorMir(unittest.TestCase):
    def test_std_operator_impls_inline_from_mir(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "ops.rs"
            source.write_text(r'''
use std::num::Wrapping as W;
use std::ops::{Add, AddAssign};

pub fn wrap_mix(x: u32, n: usize, calls: &mut u64) -> u32 {
    let mut a = W({ *calls += 1; x });
    a += W(7);
    a = a ^ W(3);
    a <<= n;
    a = a >> 1;
    a -= W(2);
    a.0 + *calls as u32
}
pub fn wrap_literal() -> u32 {
    (W(1u32) << 32usize).0 + (W(0x8000_0000u32) >> 31usize).0
}
pub fn binary_effects(x: u32, calls: &mut u64) -> u32 {
    let a = W({ *calls = *calls * 10 + 1; x });
    let b = W({ *calls = *calls * 10 + 2; x + 1 });
    (a + b).0 + *calls as u32
}
pub fn ref_assign(prime: &u64, value: &u32, calls: &mut u64) -> (u64, u32) {
    let mut counter = 1u64;
    counter += { *calls += 1; prime };
    let mut number = 103u32;
    number %= value;
    (counter + *calls, number)
}
pub fn rem_zero(zero: u32) -> u32 {
    let mut x = 7u32;
    x %= &zero;
    x
}
pub fn add_overflow(addend: &u64) -> u64 {
    let mut x = u64::MAX;
    x += addend;
    x
}
pub fn computed_assign(mut a: [W<u32>; 2], b: W<u32>) -> u32 {
    a[0] += b;
    a[0].0
}

pub struct Custom(pub u32);
impl Add for Custom {
    type Output = Custom;
    fn add(self, rhs: Custom) -> Custom { Custom(self.0 + rhs.0 * 10) }
}
impl AddAssign for Custom {
    fn add_assign(&mut self, rhs: Custom) { self.0 = self.0 + rhs.0 * 100; }
}
pub fn custom_ops() -> u32 {
    let mut x = Custom(2);
    x = x + Custom(3);
    x += Custom(4);
    x.0
}
''')
            runner = root / "runner.rs"
            runner.write_text(r'''
include!("ops.rs");
fn main() {
    let mut calls = 0u64;
    println!("wrap32={}", wrap_mix(5, 32, &mut calls));
    assert_eq!(calls, 1);
    println!("wrap5={}", wrap_mix(5, 5, &mut calls));
    assert_eq!(calls, 2);
    println!("literal={}", wrap_literal());
    let mut ecalls = 0u64;
    println!("effects={}", binary_effects(3, &mut ecalls));
    assert_eq!(ecalls, 12);
    let mut rcalls = 0u64;
    println!("ref={:?}", ref_assign(&41, &10, &mut rcalls));
    assert_eq!(rcalls, 1);
    println!("custom={}", custom_ops());
    println!("indexed={}", computed_assign([W(u32::MAX), W(4)], W(3)));
    assert!(std::panic::catch_unwind(|| rem_zero(0)).is_err());
    assert!(std::panic::catch_unwind(|| add_overflow(&1)).is_err());
}
''')
            binary = root / "runner"
            subprocess.run(["rustc", runner, "-o", binary], check=True)
            oracle = subprocess.run([binary], check=True, capture_output=True, text=True).stdout
            values = dict(line.split("=", 1) for line in oracle.strip().splitlines())
            self.assertEqual(values["wrap32"], "6")
            self.assertEqual(values["wrap5"], "240")
            self.assertEqual(values["literal"], "2")
            self.assertEqual(values["effects"], "19")
            self.assertEqual(values["ref"], "(43, 3)")
            self.assertEqual(values["custom"], "432")

            port = root / "port"
            subprocess.run([*CLI, source, port, "--rustc"], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["wrap_mix", "wrap_literal", "binary_effects", "ref_assign", "rem_zero", "add_overflow", "custom_ops"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIsNone(items["computed_assign"]["todo"])

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors"], cwd=port,
                check=True, capture_output=True, text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            (port / "operator_test.blood").write_text(f'''namespace baport

test "std operator mir semantics" {{
    let c1: u64 = 0
    assert wrap_mix(5u32, 32, mut c1) == {values["wrap32"]}u32
    assert c1 == 1u64
    let c2: u64 = 1
    assert wrap_mix(5u32, 5, mut c2) == {values["wrap5"]}u32
    assert c2 == 2u64
    assert wrap_literal() == {values["literal"]}u32
    let ec: u64 = 0
    assert binary_effects(3u32, mut ec) == {values["effects"]}u32
    assert ec == 12u64
    let rc: u64 = 0
    let pair = ref_assign(41u64, 10u32, mut rc)
    assert pair.0 == 43u64
    assert pair.1 == 3u32
    assert rc == 1u64
    assert custom_ops() == {values["custom"]}u32
    let max = Ext_std__num__Wrapping<u32> {{ field0: 4294967295u32 }}
    let four = Ext_std__num__Wrapping<u32> {{ field0: 4u32 }}
    let three = Ext_std__num__Wrapping<u32> {{ field0: 3u32 }}
    assert computed_assign([max, four], three) == {values["indexed"]}u32
}}

test "remainder zero traps" {{
    let v = rem_zero(0u32)
    assert v == v
}}

test "primitive reference addition overflow traps" {{
    let v = add_overflow(1u64)
    assert v == v
}}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            db = root / "operator.db"
            result = subprocess.run(
                ["blood", "test", "std operator mir semantics", "--engine", "native", "--db", db, "--json"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            data = json.loads(result.stdout)
            self.assertEqual(data["executed"], 1)
            self.assertEqual(data["passed"], 1)
            for name in ["remainder zero traps", "primitive reference addition overflow traps"]:
                trap = subprocess.run(
                    ["blood", "test", name, "--engine", "native", "--db", root / f"{name}.db"],
                    cwd=port, env=env, capture_output=True, text=True,
                )
                self.assertNotEqual(trap.returncode, 0, name)
                self.assertIn("blood trap:", trap.stdout + trap.stderr)


if __name__ == "__main__":
    unittest.main()
