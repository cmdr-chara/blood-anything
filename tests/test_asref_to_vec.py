"""Parameterized AsRef witnesses and exact slice to_vec cloning."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed

APP = r'''
#[derive(Debug, PartialEq, Eq)]
pub struct IncCopy(pub u8);
impl Copy for IncCopy {}
impl Clone for IncCopy {
    fn clone(&self) -> Self { IncCopy(self.0 + 1) }
}
#[derive(Copy, Clone)]
pub struct BufU8(pub [u8; 3]);
impl AsRef<[u8]> for BufU8 {
    fn as_ref(&self) -> &[u8] { &self.0 }
}
#[derive(Copy, Clone)]
pub struct BufInc(pub [IncCopy; 2]);
impl AsRef<[IncCopy]> for BufInc {
    fn as_ref(&self) -> &[IncCopy] { &self.0 }
}
#[derive(Copy, Clone)]
pub struct Guarded(pub [u8; 1]);
impl AsRef<[u8]> for Guarded {
    fn as_ref(&self) -> &[u8] {
        if self.0[0] == 99 {
            panic!("guard");
        }
        &self.0
    }
}
#[derive(Copy, Clone)]
pub struct Multi(pub [u8; 1], pub [u16; 1]);
impl AsRef<[u8]> for Multi {
    fn as_ref(&self) -> &[u8] { &self.0 }
}
impl AsRef<[u16]> for Multi {
    fn as_ref(&self) -> &[u16] { &self.1 }
}
pub fn clone_slice<T: Clone, B: AsRef<[T]> + ?Sized>(values: &B) -> Vec<T> {
    values.as_ref().to_vec()
}
pub fn caller(values: &BufU8) -> Vec<u8> {
    clone_slice(values)
}
pub fn direct(values: &BufU8) -> Vec<u8> {
    clone_slice::<u8, BufU8>(values)
}
pub fn caller_two(values: &BufU8) -> Vec<u8> {
    direct(values)
}
pub fn temp_array() -> Vec<u8> {
    [13u8, 14, 15].as_ref().to_vec()
}
pub fn temp_vec() -> Vec<u8> {
    AsRef::<[u8]>::as_ref(&vec![16u8, 17]).to_vec()
}
pub fn mixed_u8(values: &Multi) -> Vec<u8> {
    clone_slice::<u8, Multi>(values)
}
pub fn mixed_u16(values: &Multi) -> Vec<u16> {
    clone_slice::<u16, Multi>(values)
}
pub fn caller_inc(values: &BufInc) -> Vec<IncCopy> {
    clone_slice(values)
}
'''

ORACLE = r'''
fn main() {
    let buf = app::BufU8([1, 2, 3]);
    assert_eq!(app::clone_slice::<u8, app::BufU8>(&buf), vec![1, 2, 3]);
    assert_eq!(app::caller(&buf), vec![1, 2, 3]);
    assert_eq!(app::direct(&buf), vec![1, 2, 3]);
    assert_eq!(app::caller_two(&buf), vec![1, 2, 3]);
    assert_eq!(app::temp_array(), vec![13, 14, 15]);
    assert_eq!(app::temp_vec(), vec![16, 17]);
    let multi = app::Multi([7], [300]);
    assert_eq!(app::mixed_u8(&multi), vec![7]);
    assert_eq!(app::mixed_u16(&multi), vec![300]);
    let inc = app::BufInc([app::IncCopy(1), app::IncCopy(3)]);
    assert_eq!(
        app::clone_slice::<app::IncCopy, app::BufInc>(&inc),
        vec![app::IncCopy(2), app::IncCopy(4)]
    );
    assert_eq!(app::clone_slice::<u8, app::Guarded>(&app::Guarded([7])), vec![7]);
    assert!(std::panic::catch_unwind(|| {
        app::clone_slice::<u8, app::Guarded>(&app::Guarded([99]));
    }).is_err());
    assert!(std::panic::catch_unwind(|| {
        app::clone_slice::<app::IncCopy, app::BufInc>(&app::BufInc([
            app::IncCopy(255),
            app::IncCopy(0),
        ]));
    }).is_err());
}
'''

@unittest.skipUnless(installed(), "requires Blood and pinned rustc-dev")
class AsRefToVec(unittest.TestCase):
    def test_parameterized_asref_to_vec_matches_rust(self):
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
            for name in ["BufU8_as_ref", "BufInc_as_ref", "Guarded_as_ref", "Multi_as_ref", "Multi_as_ref_2", "clone_slice", "caller", "direct", "caller_two", "temp_array", "temp_vec", "mixed_u8", "mixed_u16"]:
                self.assertIsNone(functions[name]["todo"], name)
            self.assertIsNotNone(functions["caller_inc"]["todo"])
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIsNone(instances["clone_slice__u8_BufU8"]["todo"])
            self.assertIsNone(instances["clone_slice__u8_Multi"]["todo"])
            self.assertIsNone(instances["clone_slice__u16_Multi"]["todo"])
            self.assertIsNotNone(instances["clone_slice__IncCopy_BufInc"]["todo"])
            blood = (port / "port.blood").read_text()
            self.assertIn("fn as_ref_T(arg0: Self) -> T from { arg0 }", blood)
            self.assertIn("impl BaTrait_std_convert_AsRef<[u8]> for BufU8", blood)
            self.assertIn("impl BaTrait_std_convert_AsRef<[IncCopy]> for BufInc", blood)
            self.assertIn("impl BaTrait_std_convert_AsRef<[u8]> for Guarded", blood)
            self.assertNotIn("impl BaTrait_std_convert_AsRef<[u8]> for Multi", blood)
            self.assertNotIn("impl BaTrait_std_convert_AsRef<[u16]> for Multi", blood)

            clone_from = "    fn clone_from(mut arg0: Self, arg1: Self) -> ()\n" in blood
            def clone_impl(ty):
                extra = f"    fn clone_from(mut arg0: {ty}, arg1: {ty}) -> () {{ arg0 = arg1 }}\n" if clone_from else ""
                return f"impl BaTrait_std_clone_Clone for {ty} {{\n{extra}    fn clone_op(arg0: {ty}) -> {ty} {{ arg0 }}\n}}\n"
            clone_impls = clone_impl("BufU8") + clone_impl("BufInc") + clone_impl("Guarded")
            (port / "asref_test.blood").write_text(f'''namespace baport
{clone_impls}
test "asref to vec" {{
    let direct_generic = clone_slice<u8, BufU8>(BufU8 {{ field0: [1u8, 2u8, 3u8] }})
    assert direct_generic == [1u8, 2u8, 3u8]
    let instance = clone_slice__u8_BufU8(BufU8 {{ field0: [4u8, 5u8, 6u8] }})
    assert instance == [4u8, 5u8, 6u8]
    let caller_out = caller(BufU8 {{ field0: [7u8, 8u8, 9u8] }})
    assert caller_out == [7u8, 8u8, 9u8]
    let direct_out = direct(BufU8 {{ field0: [10u8, 11u8, 12u8] }})
    assert direct_out == [10u8, 11u8, 12u8]
    let two_level = caller_two(BufU8 {{ field0: [18u8, 19u8, 20u8] }})
    assert two_level == [18u8, 19u8, 20u8]
    assert temp_array() == [13u8, 14u8, 15u8]
    assert temp_vec() == [16u8, 17u8]
    let mixed = Multi {{ field0: [7u8], field1: [300u16] }}
    assert clone_slice__u8_Multi(mixed) == [7u8]
    assert clone_slice__u16_Multi(mixed) == [300u16]
    assert mixed_u8(mixed) == [7u8]
    assert mixed_u16(mixed) == [300u16]
    let effects = clone_slice<IncCopy, BufInc>(BufInc {{ field0: [IncCopy {{ field0: 1u8 }}, IncCopy {{ field0: 3u8 }}] }})
    assert effects.len() == 2u64
    assert effects[0].field0 == 2u8
    assert effects[1].field0 == 4u8
    let guarded = clone_slice<u8, Guarded>(Guarded {{ field0: [7u8] }})
    assert guarded == [7u8]
}}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."], cwd=port, env=env, capture_output=True, text=True)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(["blood", "test", "asref_test.blood", "--engine", "native", "--db", root / "native.db"], cwd=port, env=env, capture_output=True, text=True)
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)

            (port / "asref_guard_test.blood").write_text(f'''namespace baport
test "asref guard panic" {{
    let _ = clone_slice<u8, Guarded>(Guarded {{ field0: [99u8] }})
}}
''')
            guarded = subprocess.run(["blood", "test", "asref_guard_test.blood", "--engine", "native", "--db", root / "guard.db"], cwd=port, env=env, capture_output=True, text=True)
            guard_output = guarded.stdout + guarded.stderr
            self.assertNotEqual(guarded.returncode, 0, guard_output)
            self.assertIn("blood trap: assertion_failed", guard_output)
            self.assertIn("listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", guard_output)

            (port / "asref_overflow_test.blood").write_text(f'''namespace baport
test "clone overflow panic" {{
    let _ = clone_slice<IncCopy, BufInc>(BufInc {{ field0: [IncCopy {{ field0: 255u8 }}, IncCopy {{ field0: 0u8 }}] }})
}}
''')
            overflow = subprocess.run(["blood", "test", "asref_overflow_test.blood", "--engine", "native", "--db", root / "overflow.db"], cwd=port, env=env, capture_output=True, text=True)
            overflow_output = overflow.stdout + overflow.stderr
            self.assertNotEqual(overflow.returncode, 0, overflow_output)
            self.assertIn("blood trap: integer_overflow", overflow_output)
            self.assertIn("listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", overflow_output)

if __name__ == "__main__":
    unittest.main()
