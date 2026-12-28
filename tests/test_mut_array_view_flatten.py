"""Exact mutable slice-to-array views and scalar Vec::into_flattened."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed

APP = r'''
pub fn palette(indices: &[u8], palette: &[(u8, u8, u8)], transparent: Option<u8>) -> Vec<[u8; 4]> {
    let mut full_palette = vec![[0u8; 4]; 256];
    let full_palette: &mut [[u8; 4]; 256] = full_palette.as_mut_slice().try_into().unwrap();
    for ((r, g, b), entry) in palette.iter().zip(full_palette.iter_mut()) {
        *entry = [*r, *g, *b, 255];
    }
    if let Some(index) = transparent {
        full_palette[index as usize][3] = 0;
    }
    indices.iter().map(|&index| full_palette[index as usize]).collect()
}
pub fn view_len() -> usize {
    let mut values = vec![[0u8; 2]; 2];
    let view: &mut [[u8; 2]; 2] = values.as_mut_slice().try_into().unwrap();
    view.len()
}
pub fn owner_after() -> Vec<[u8; 2]> {
    let mut values = vec![[0u8; 2]; 2];
    let view: &mut [[u8; 2]; 2] = values.as_mut_slice().try_into().unwrap();
    view[0][0] = 7;
    values[1][0] = 9;
    values
}
pub fn flatten_scalar(values: Vec<[u8; 2]>) -> Vec<u8> {
    values.into_flattened()
}
pub fn flatten_zero(values: Vec<[u8; 0]>) -> Vec<u8> {
    values.into_flattened()
}
pub fn flatten_effect(values: Vec<[u8; 2]>, log: &mut Vec<u8>) -> Vec<u8> {
    fn make(values: Vec<[u8; 2]>, log: &mut Vec<u8>) -> Vec<[u8; 2]> {
        log.push(1);
        values
    }
    make(values, log).into_flattened()
}
pub fn flatten_n<const N: usize>(values: Vec<[u8; N]>) -> Vec<u8> {
    values.into_flattened()
}
pub fn flatten_n2(values: Vec<[u8; 2]>) -> Vec<u8> {
    flatten_n(values)
}
pub fn flatten_u16(values: Vec<[u16; 2]>) -> Vec<u16> {
    values.into_flattened()
}
pub fn flatten_bool(values: Vec<[bool; 2]>) -> Vec<bool> {
    values.into_flattened()
}
#[derive(Debug, PartialEq, Eq)]
pub struct OddCopy(pub u8);
impl Copy for OddCopy {}
impl Clone for OddCopy {
    fn clone(&self) -> Self {
        panic!("Clone must not be invoked")
    }
}
pub fn flatten_copy<T: Copy>(values: Vec<[T; 2]>) -> Vec<T> {
    values.into_flattened()
}
pub fn flatten_copy_odd(values: Vec<[OddCopy; 2]>) -> Vec<OddCopy> {
    flatten_copy(values)
}
pub static CLONE_INCREMENTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[derive(Debug, PartialEq, Eq)]
pub struct CountCopy(pub u8);
impl Copy for CountCopy {}
impl Clone for CountCopy {
    fn clone(&self) -> Self {
        CLONE_INCREMENTS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        *self
    }
}
pub fn flatten_copy_count(values: Vec<[CountCopy; 2]>) -> Vec<CountCopy> {
    flatten_copy(values)
}
fn takes_fixed(view: &mut [[u8; 2]; 2]) {
    view[1][0] = 8;
}
pub fn pass_fixed() -> Vec<[u8; 2]> {
    let mut values = vec![[0u8; 2]; 2];
    let view: &mut [[u8; 2]; 2] = values.as_mut_slice().try_into().unwrap();
    takes_fixed(view);
    values
}
pub fn partial_view() {
    let mut values = vec![[0u8; 2]; 2];
    let slice = values.as_mut_slice();
    let view: &mut [[u8; 2]; 1] = (&mut slice[1..]).try_into().unwrap();
    view[0][0] = 1;
}
pub fn flatten_nonscalar(values: Vec<[Vec<u8>; 2]>) -> Vec<Vec<u8>> {
    values.into_flattened()
}
pub fn mismatch() -> usize {
    let mut values = vec![[0u8; 2]; 1];
    let view: &mut [[u8; 2]; 2] = values.as_mut_slice().try_into().unwrap();
    view.len()
}
'''

ORACLE = r'''
fn main() {
    let out = app::palette(&[0, 1, 2], &[(10, 20, 30), (40, 50, 60)], Some(1));
    assert_eq!(out, vec![[10,20,30,255],[40,50,60,0],[0,0,0,0]]);
    assert_eq!(app::view_len(), 2);
    let owner = app::owner_after();
    assert_eq!(owner[0], [7, 0]);
    assert_eq!(owner[1], [9, 0]);
    let fixed = app::pass_fixed();
    assert_eq!(fixed[1], [8, 0]);
    assert_eq!(app::flatten_scalar(vec![[1, 2], [3, 4]]), vec![1, 2, 3, 4]);
    assert_eq!(app::flatten_scalar(Vec::<[u8; 2]>::new()), Vec::<u8>::new());
    assert_eq!(app::flatten_zero(vec![[0u8; 0], [0u8; 0]]), Vec::<u8>::new());
    assert_eq!(app::flatten_n::<2>(vec![[1, 2], [3, 4]]), vec![1, 2, 3, 4]);
    assert_eq!(app::flatten_n2(vec![[5, 6]]), vec![5, 6]);
    assert_eq!(app::flatten_u16(vec![[257, 2]]), vec![257u16, 2]);
    assert_eq!(app::flatten_bool(vec![[true, false]]), vec![true, false]);
    assert_eq!(
        app::flatten_copy_odd(vec![[app::OddCopy(3), app::OddCopy(4)]]),
        vec![app::OddCopy(3), app::OddCopy(4)]
    );
    use std::sync::atomic::Ordering;
    app::CLONE_INCREMENTS.store(0, Ordering::SeqCst);
    assert_eq!(
        app::flatten_copy::<app::CountCopy>(vec![[app::CountCopy(1), app::CountCopy(2)]]),
        vec![app::CountCopy(1), app::CountCopy(2)]
    );
    assert_eq!(app::CLONE_INCREMENTS.load(Ordering::SeqCst), 0);
    assert_eq!(
        app::flatten_copy_count(vec![[app::CountCopy(3), app::CountCopy(4)]]),
        vec![app::CountCopy(3), app::CountCopy(4)]
    );
    assert_eq!(app::CLONE_INCREMENTS.load(Ordering::SeqCst), 0);
    let mut log = Vec::new();
    assert_eq!(app::flatten_effect(vec![[5, 6]], &mut log), vec![5, 6]);
    assert_eq!(log, vec![1]);
    assert!(std::panic::catch_unwind(app::mismatch).is_err());
}
'''

@unittest.skipUnless(installed(), "requires Blood and pinned rustc-dev")
class MutArrayViewFlatten(unittest.TestCase):
    def test_views_and_flatten_match_rust(self):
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
            for name in [
                "palette", "view_len", "owner_after", "flatten_scalar", "flatten_effect",
                "flatten_n", "flatten_n2", "flatten_u16", "flatten_bool", "flatten_zero",
                "flatten_copy", "flatten_copy_odd", "flatten_copy_count",
            ]:
                self.assertIsNone(functions[name]["todo"], name)
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIsNone(instances["flatten_n__2"]["todo"])
            for name in ["flatten_nonscalar", "pass_fixed", "partial_view"]:
                self.assertIsNotNone(functions[name]["todo"], name)
            blood = (port / "port.blood").read_text()
            generic_start = blood.index("pub fn flatten_copy<T")
            generic_body = blood[generic_start:blood.index("\n}\n", generic_start)]
            self.assertIn("copy_value", generic_body)
            self.assertNotIn("clone_op", generic_body)
            caller_start = blood.index("pub fn flatten_copy_count")
            caller_body = blood[caller_start:blood.index("\n}\n", caller_start)]
            self.assertNotIn("clone_op", caller_body)

            (port / "array_view_test.blood").write_text(r'''namespace baport
struct K2 {}
impl BaConst_usize for K2 { fn value() -> u64 { 2u64 } }
impl BaTrait_std_marker_Copy for OddCopy {
    fn copy_value(value: OddCopy) -> OddCopy { value }
}
impl BaTrait_std_marker_Copy for CountCopy {
    fn copy_value(value: CountCopy) -> CountCopy { value }
}
test "mutable array view and flatten" {
    let out = palette([0u8, 1u8, 2u8], [(10u8, 20u8, 30u8), (40u8, 50u8, 60u8)], .Some(1u8))
    assert out.len() == 3u64
    assert out[0] == [10u8, 20u8, 30u8, 255u8]
    assert out[1] == [40u8, 50u8, 60u8, 0u8]
    assert out[2] == [0u8, 0u8, 0u8, 0u8]
    assert view_len() == 2u64
    let owner = owner_after()
    assert owner[0] == [7u8, 0u8]
    assert owner[1] == [9u8, 0u8]
    assert flatten_scalar([[1u8, 2u8], [3u8, 4u8]]) == [1u8, 2u8, 3u8, 4u8]
    assert flatten_scalar([]) == []
    assert flatten_zero([[], []]) == []
    assert flatten_n<K2>([[1u8, 2u8], [3u8, 4u8]]) == [1u8, 2u8, 3u8, 4u8]
    assert flatten_n__2([[1u8, 2u8], [3u8, 4u8]]) == [1u8, 2u8, 3u8, 4u8]
    assert flatten_n2([[5u8, 6u8]]) == [5u8, 6u8]
    assert flatten_u16([[257u16, 2u16]]) == [257u16, 2u16]
    assert flatten_bool([[true, false]]) == [true, false]
    let copied_generic = flatten_copy<OddCopy>([[OddCopy { field0: 3u8 }, OddCopy { field0: 4u8 }]])
    assert copied_generic.len() == 2u64
    assert copied_generic[0].field0 == 3u8
    assert copied_generic[1].field0 == 4u8
    let copied_odd = flatten_copy_odd([[OddCopy { field0: 5u8 }, OddCopy { field0: 6u8 }]])
    assert copied_odd[0].field0 == 5u8
    assert copied_odd[1].field0 == 6u8
    let counted_generic = flatten_copy<CountCopy>([[CountCopy { field0: 1u8 }, CountCopy { field0: 2u8 }]])
    assert counted_generic[0].field0 == 1u8
    assert counted_generic[1].field0 == 2u8
    let counted_caller = flatten_copy_count([[CountCopy { field0: 3u8 }, CountCopy { field0: 4u8 }]])
    assert counted_caller[0].field0 == 3u8
    assert counted_caller[1].field0 == 4u8
    let log: Vec<u8> = []
    assert flatten_effect([[5u8, 6u8]], mut log) == [5u8, 6u8]
    assert log == [1u8]
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."], cwd=port, env=env, capture_output=True, text=True)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(["blood", "test", "array_view_test.blood", "--engine", "native", "--db", root / "native.db"], cwd=port, env=env, capture_output=True, text=True)
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)

            (port / "array_view_panic_test.blood").write_text('namespace baport\ntest "length mismatch traps" {\n    let _ = mismatch()\n}\n')
            trapped = subprocess.run(["blood", "test", "array_view_panic_test.blood", "--engine", "native", "--db", root / "panic.db"], cwd=port, env=env, capture_output=True, text=True)
            trap_output = trapped.stdout + trapped.stderr
            self.assertNotEqual(trapped.returncode, 0, trap_output)
            self.assertIn("blood trap:", trap_output)

if __name__ == "__main__":
    unittest.main()
