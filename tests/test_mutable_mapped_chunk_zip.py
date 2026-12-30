"""Zip a mapped chunk cursor into a mutable slice without losing poll order."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


DEP = r"""
use std::slice::ChunksExact;
pub trait Read: Copy {
    type Unit: Copy;
    const WIDTH: u8;
    fn read(items: &[Self::Unit]) -> &Self;
}
#[repr(transparent)]
#[derive(Copy, Clone)]
pub struct Pair(pub [u8; 2]);
impl Read for Pair {
    type Unit = u8;
    const WIDTH: u8 = 2;
    #[inline(never)]
    fn read(items: &[u8]) -> &Self {
        assert_eq!(items.len(), 2);
        assert_ne!(items[0], 99);
        unsafe { &*(items.as_ptr() as *const Self) }
    }
}
impl Read for u8 {
    type Unit = u8;
    const WIDTH: u8 = 1;
    #[inline(never)]
    fn read(items: &[u8]) -> &Self { &items[0] }
}
impl Read for u16 {
    type Unit = u8;
    const WIDTH: u8 = 0;
    fn read(_: &[u8]) -> &Self { &0 }
}
pub struct Storage<T>(pub Vec<T>);
pub struct Records<'a, R: Read>(ChunksExact<'a, R::Unit>);
impl<'a, R: Read + 'a> Iterator for Records<'a, R> {
    type Item = &'a R;
    fn next(&mut self) -> Option<&'a R> {
        self.0.next().map(|s| R::read(s))
    }
}
impl<T: Copy> Storage<T> {
    pub fn records<R: Read<Unit=T>>(&self) -> Records<'_, R> {
        Records(self.0.chunks_exact(R::WIDTH as usize))
    }
}
"""

APP = r"""
use dep::{Pair, Read, Storage};

pub fn copy_values<R: Read>(data: &Storage<R::Unit>, output: &mut Vec<R>) {
    for (item, out) in data.records::<R>().zip(output.iter_mut()) {
        *out = *item;
    }
}
pub fn copy_values_u8(data: &Storage<u8>, output: &mut Vec<u8>) {
    copy_values::<u8>(data, output)
}
pub fn copy_values_pair_caller(data: &Storage<u8>, output: &mut Vec<Pair>) {
    copy_values::<Pair>(data, output)
}
pub fn reverse_zip_values<R: Read>(data: &Storage<R::Unit>, output: &mut Vec<R>) {
    for (out, item) in output.iter_mut().zip(data.records::<R>()) {
        *out = *item;
    }
}
pub fn take_values<R: Read>(data: &Storage<R::Unit>, output: &mut Vec<R>) {
    for (item, out) in data.records::<R>().zip(output.iter_mut()).take(1) {
        *out = *item;
    }
}
"""

ORACLE = r"""
use dep::{Pair, Storage};
use std::panic::{catch_unwind, AssertUnwindSafe};
fn main() {
    let input = Storage(vec![5u8, 6, 7]);
    let mut out = vec![0u8, 0];
    app::copy_values::<u8>(&input, &mut out);
    assert_eq!(out, vec![5u8, 6]);

    let input = Storage(vec![8u8]);
    let mut out = vec![1u8, 2, 3];
    app::copy_values::<u8>(&input, &mut out);
    assert_eq!(out, vec![8u8, 2, 3]);

    let input = Storage(vec![]);
    let mut out = vec![4u8, 5];
    app::copy_values::<u8>(&input, &mut out);
    assert_eq!(out, vec![4u8, 5]);

    let input = Storage(vec![11u8, 12, 13, 14]);
    let mut out = vec![Pair([0, 0])];
    app::copy_values::<Pair>(&input, &mut out);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].0, [11, 12]);

    let input = Storage(vec![99u8, 6]);
    let mut out = Vec::<Pair>::new();
    assert!(catch_unwind(AssertUnwindSafe(|| app::copy_values::<Pair>(&input, &mut out))).is_err());

    let input = Storage(vec![1u8, 2, 99, 6]);
    let mut out = vec![Pair([0, 0])];
    assert!(catch_unwind(AssertUnwindSafe(|| app::copy_values::<Pair>(&input, &mut out))).is_err());

    let input = Storage(Vec::<u8>::new());
    let mut out = Vec::<u16>::new();
    assert!(catch_unwind(AssertUnwindSafe(|| app::copy_values::<u16>(&input, &mut out))).is_err());
}
"""


@unittest.skipUnless(installed(), "requires Blood and pinned rustc-dev")
class MutableMappedChunkZip(unittest.TestCase):
    def test_zip_poll_order_generic_instance_and_caller(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for name, source in [("dep", DEP), ("app", APP)]:
                package = root / name
                (package / "src").mkdir(parents=True)
                (package / "Cargo.toml").write_text(
                    f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n'
                )
                (package / "src/lib.rs").write_text(source)
            with (root / "app/Cargo.toml").open("a") as manifest:
                manifest.write('[dependencies]\ndep = { path = "../dep" }\n')
            (root / "app/src/main.rs").write_text(ORACLE)
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root / "app", capture_output=True, text=True,
            )
            # The oracle validates every Rust output, mutation remnant, and
            # panic case whose expectations are encoded in the Blood test below.
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            subprocess.run([*CLI, root / "app/Cargo.toml", port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(functions["copy_values"]["todo"])
            self.assertIsNone(functions["copy_values_u8"]["todo"])
            self.assertIsNotNone(functions["reverse_zip_values"]["todo"])
            self.assertIsNotNone(functions["take_values"]["todo"])
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIn("copy_values__u8", instances)
            self.assertIsNone(instances["copy_values__u8"]["todo"])

            blood = (port / "port.blood").read_text()
            generic = blood[blood.index("pub fn copy_values<"):]
            self.assertLess(generic.index("BaTrait_dep_Read.read<R>"), generic.index(">= output.len()"))

            witnesses = r'''
@derive(Copy)
struct Pair { first: u8, second: u8 }
impl BaTrait_dep_Read<u8> for u8 {
    fn WIDTH() -> u8 { 1u8 }
    fn read(s: [u8]) -> Self { s[0] }
}
impl BaTrait_dep_Read<u8> for Pair {
    fn WIDTH() -> u8 { 2u8 }
    fn read(s: [u8]) -> Self {
        assert s.len() == 2
        assert s[0] != 99u8
        Pair { first: s[0], second: s[1] }
    }
}
impl BaTrait_dep_Read<u8> for u16 {
    fn WIDTH() -> u8 { 0u8 }
    fn read(s: [u8]) -> Self { 0u16 }
}
'''
            (port / "port.blood").write_text(blood + witnesses)
            test = r'''namespace baport
test "mapped chunk zip mutable slice" {
    let input = Ext_dep__Storage<u8> { field0: [5u8, 6u8, 7u8] }
    let direct_out: Vec<u8> = [0u8, 0u8]
    copy_values<u8, u8>(input, mut direct_out)
    assert direct_out.len() == 2u64
    assert direct_out[0] == 5u8
    assert direct_out[1] == 6u8

    let short_input = Ext_dep__Storage<u8> { field0: [8u8] }
    let instanced_out: Vec<u8> = [1u8, 2u8, 3u8]
    copy_values__u8(short_input, mut instanced_out)
    assert instanced_out.len() == 3u64
    assert instanced_out[0] == 8u8
    assert instanced_out[1] == 2u8
    assert instanced_out[2] == 3u8

    let empty = Ext_dep__Storage<u8> { field0: [] }
    let caller_out: Vec<u8> = [4u8, 5u8]
    copy_values_u8(empty, mut caller_out)
    assert caller_out.len() == 2u64
    assert caller_out[0] == 4u8
    assert caller_out[1] == 5u8

    let pair_input = Ext_dep__Storage<u8> { field0: [11u8, 12u8, 13u8, 14u8] }
    let pair_out: Vec<Pair> = [Pair { first: 0u8, second: 0u8 }]
    copy_values<u8, Pair>(pair_input, mut pair_out)
    assert pair_out.len() == 1u64
    assert pair_out[0].first == 11u8
    assert pair_out[0].second == 12u8
}
'''
            (port / "chunk_zip_test.blood").write_text(test)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "chunk_zip_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

            panic_cases = {
                "first conversion before empty output": ("[99u8, 6u8]", "[]"),
                "later conversion before exhausted output": ("[1u8, 2u8, 99u8, 6u8]", "[Pair { first: 0u8, second: 0u8 }]"),
                "zero chunk width": ("[]", "[0u16]"),
            }
            for name, (data, output) in panic_cases.items():
                if name == "zero chunk width":
                    body = f"""    let input = Ext_dep__Storage<u8> {{ field0: {data} }}
    let out: Vec<u16> = {output}
    copy_values<u8, u16>(input, mut out)
"""
                else:
                    body = f"""    let input = Ext_dep__Storage<u8> {{ field0: {data} }}
    let out: Vec<Pair> = {output}
    copy_values<u8, Pair>(input, mut out)
"""
                (port / "chunk_zip_panic_test.blood").write_text(
                    f'namespace baport\ntest "{name}" {{\n{body}}}\n'
                )
                trapped = subprocess.run(
                    ["blood", "test", "chunk_zip_panic_test.blood", "--engine", "native", "--db", root / ("panic" + str(len(name)) + ".db")],
                    cwd=port, env=env, capture_output=True, text=True,
                )
                trap_output = trapped.stdout + trapped.stderr
                self.assertNotEqual(trapped.returncode, 0, (name, trap_output))
                self.assertIn("blood trap:", trap_output)


if __name__ == "__main__":
    unittest.main()
