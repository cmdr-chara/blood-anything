"""Owned finite vectors produced by slice::repeat in mutable zips."""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from test_typed import TOOLCHAIN

ROOT = Path(__file__).resolve().parents[1]

PROBE = r'''
fn hash_bytes(v: &[u8]) -> u64 {
    let mut h = 17u64;
    for x in v {
        h = h.wrapping_mul(131).wrapping_add(*x as u64);
    }
    h
}

fn zip_repeat_core(data: &mut [u8], key: &[u8], count: usize) {
    data.iter_mut()
        .zip(key.repeat(count))
        .for_each(|(slot, key_byte)| *slot ^= key_byte);
}

fn count_with_effect(count: usize, log: &mut Vec<u8>) -> usize {
    log.push(2);
    count
}

fn zip_repeat_effect_order(data: &mut [u8], key: &[u8], count: usize, log: &mut Vec<u8>) {
    data.iter_mut()
        .zip(({ log.push(1); key }).repeat(count_with_effect(count, log)))
        .for_each(|(slot, key_byte)| *slot = (*slot).wrapping_add(key_byte));
}

fn zip_owned_vec_core(data: &mut [u8], values: Vec<u8>) {
    data.iter_mut()
        .zip(values)
        .for_each(|(slot, value)| *slot = (*slot).wrapping_add(value));
}

pub fn owned_vec(seed: u8) -> u64 {
    let mut data = [seed, 1, 2, 3, 4];
    let values = vec![7u8, seed, 11];
    zip_owned_vec_core(&mut data, values);
    hash_bytes(&data)
}

pub struct CopyCustom(pub u8);
impl Copy for CopyCustom {}
impl Clone for CopyCustom {
    fn clone(&self) -> Self {
        Self(self.0.wrapping_add(100))
    }
}

fn zip_owned_vec_generic<T: Copy>(data: &mut [T], values: Vec<T>) {
    data.iter_mut()
        .zip(values)
        .for_each(|(slot, value)| *slot = value);
}

fn zip_owned_vec_custom_caller(data: &mut [CopyCustom], value: u8) {
    zip_owned_vec_generic(data, vec![CopyCustom(value)]);
}

pub fn custom_clone_bitwise(seed: u8) -> u64 {
    let mut data = [CopyCustom(seed), CopyCustom(2)];
    zip_owned_vec_custom_caller(&mut data, seed.wrapping_add(1));
    data[0].0 as u64 * 257 + data[1].0 as u64
}

pub fn repeat_shorter(seed: u8) -> u64 {
    let mut data = [3u8, 9, 27, 81, 5, 11, 13];
    let key = [seed.wrapping_add(1), seed.wrapping_add(7)];
    zip_repeat_core(&mut data, &key, 2 + (seed as usize % 3));
    hash_bytes(&data)
}

pub fn repeat_longer(seed: u8) -> u64 {
    let mut data = [4u8, 8, 15, 16, 23, 42];
    let key = [seed, seed.wrapping_mul(3), seed.wrapping_add(5)];
    zip_repeat_core(&mut data, &key, 3 + (seed as usize % 2));
    hash_bytes(&data)
}

pub fn repeat_empty(seed: u8) -> u64 {
    let mut data = [seed, 6, 7];
    let key: [u8; 0] = [];
    zip_repeat_core(&mut data, &key, 9);
    hash_bytes(&data)
}

pub fn repeat_zero(seed: u8) -> u64 {
    let mut data = [seed, 8, 9];
    let key = [1u8, 2, 3];
    zip_repeat_core(&mut data, &key, 0);
    hash_bytes(&data)
}

pub fn repeat_order(seed: u8) -> u64 {
    let mut data = [seed, 2, 4];
    let key = [5u8, seed];
    let mut log = Vec::new();
    zip_repeat_effect_order(&mut data, &key, 1 + seed as usize % 2, &mut log);
    hash_bytes(&data).wrapping_mul(257).wrapping_add(hash_bytes(&log))
}

pub fn repeat_empty_max(seed: u8) -> u64 {
    let mut data = [seed, 6, 7];
    let key: &[u8] = &[];
    zip_repeat_core(&mut data, key, usize::MAX);
    hash_bytes(&data)
}

pub fn count_reassigns_source(seed: u8) -> u64 {
    let mut data = [seed, 2, 3];
    let mut key = vec![seed.wrapping_add(1), 7];
    data.iter_mut()
        .zip((key.clone()).repeat({ key = vec![9, 9]; 2 }))
        .for_each(|(slot, byte)| *slot ^= byte);
    hash_bytes(&data).wrapping_mul(257).wrapping_add(hash_bytes(&key))
}

pub fn moved_vec_reassigned_in_closure(seed: u8) -> u64 {
    let mut data = [seed, 2, 3];
    let mut values = vec![seed.wrapping_add(1), 7];
    data.iter_mut()
        .zip(std::mem::take(&mut values))
        .for_each(|(slot, byte)| {
            *slot ^= byte;
            values = vec![9, 8];
        });
    hash_bytes(&data).wrapping_mul(257).wrapping_add(hash_bytes(&values))
}
'''



TRAPS = r'''
pub fn repeat_mul_overflow() {
    let mut data = [0u8; 1];
    let key = [1u8; 16];
    data.iter_mut()
        .zip(key.repeat(usize::MAX))
        .for_each(|(slot, byte)| *slot ^= byte);
}

pub fn repeat_byte_overflow() {
    let mut data = [0u8; 1];
    let key = [1u8; 16];
    let count = (isize::MAX as usize) / 16 + 1;
    data.iter_mut()
        .zip(key.repeat(count))
        .for_each(|(slot, byte)| *slot ^= byte);
}
'''

TRAP_MAIN = r'''
fn main() {
    println!("mul {}", std::panic::catch_unwind(repeat_mul_overflow).is_err());
    println!("byte {}", std::panic::catch_unwind(repeat_byte_overflow).is_err());
}
'''

NEGATIVE = r'''
pub fn wide_repeat(data: &mut [u128], key: &[u128], count: usize) {
    data.iter_mut()
        .zip(key.repeat(count))
        .for_each(|(slot, key_value)| *slot ^= key_value);
}

pub fn noncopy_owned(data: &mut [u8], values: Vec<String>) {
    data.iter_mut()
        .zip(values)
        .for_each(|(slot, value)| *slot = value.len() as u8);
}
'''


class MutableZipRepeat(unittest.TestCase):
    def test_owned_repeat_zip_matches_rust(self):
        with tempfile.TemporaryDirectory() as root:
            source = Path(root, "probe.rs")
            out = Path(root, "out")
            source.write_text(PROBE)
            run = subprocess.run(
                [sys.executable, "skills/blood-anything/scripts/ba.py", "translate",
                 "--rustc", str(source), str(out), "--verify", "--edges", "--count", "40"],
                cwd=ROOT, capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            report = json.loads((out / "translation.json").read_text())
            self.assertEqual([f["name"] for f in report["functions"] if f["todo"]], [])
            self.assertEqual(len(report["verified_symbols"]), PROBE.count("pub fn "))
            instance = next(
                item for item in report["instances"]
                if item["name"] == "zip_owned_vec_generic__CopyCustom"
            )
            self.assertIsNone(instance["todo"], instance["todo"])

            (out / "zip_repeat_generic_test.blood").write_text('''namespace baport

impl BaTrait_std_marker_Copy for CopyCustom {
    fn copy_value(value: CopyCustom) -> CopyCustom { value }
}

test "owned vector zip generic copy" {
    let data: Vec<CopyCustom> = [CopyCustom { field0: 1u8 }, CopyCustom { field0: 2u8 }]
    zip_owned_vec_generic<CopyCustom>(mut data[..], move [CopyCustom { field0: 7u8 }])
    assert data[0].field0 == 7u8
    assert data[1].field0 == 2u8
    let direct: Vec<CopyCustom> = [CopyCustom { field0: 3u8 }]
    zip_owned_vec_generic__CopyCustom(mut direct[..], move [CopyCustom { field0: 8u8 }])
    assert direct[0].field0 == 8u8
    let called: Vec<CopyCustom> = [CopyCustom { field0: 4u8 }]
    zip_owned_vec_custom_caller(mut called[..], 9u8)
    assert called[0].field0 == 9u8
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "zip_repeat_generic_test.blood", "--engine", "native", "--db", Path(root, "generic.db")],
                cwd=out, env=env, capture_output=True, text=True)
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)


    def test_repeat_capacity_overflow_traps_match_rust(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            source = root / "traps.rs"
            source.write_text(TRAPS)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(TRAPS + TRAP_MAIN)
            binary = root / "oracle-bin"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle_source, "-O", "-o", binary],
                capture_output=True, text=True,
            )
            self.assertEqual(built.returncode, 0, built.stderr)
            oracle = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            self.assertEqual(oracle.stdout.splitlines(), ["mul true", "byte true"])

            out = root / "out"
            run = subprocess.run(
                [sys.executable, "skills/blood-anything/scripts/ba.py", "translate",
                 "--rustc", str(source), str(out)],
                cwd=ROOT, capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            report = json.loads((out / "translation.json").read_text())
            self.assertEqual([f["name"] for f in report["functions"] if f["todo"]], [])
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            for name in ("repeat_mul_overflow", "repeat_byte_overflow"):
                test_file = out / f"{name}_test.blood"
                test_file.write_text(f'namespace baport\ntest "{name} trap" {{ {name}() }}\n')
                native = subprocess.run(
                    ["blood", "test", test_file.name, "--engine", "native", "--db", root / f"{name}.db"],
                    cwd=out, env=env, capture_output=True, text=True)
                output = native.stdout + native.stderr
                self.assertNotEqual(native.returncode, 0, output)
                self.assertIn("blood trap: assertion_failed", output)
                self.assertIn("executed=1 passed=0 failed=1", output)

    def test_wide_elements_stay_conservative(self):
        with tempfile.TemporaryDirectory() as root:
            source = Path(root, "negative.rs")
            out = Path(root, "out")
            source.write_text(NEGATIVE)
            run = subprocess.run(
                [sys.executable, "skills/blood-anything/scripts/ba.py", "translate",
                 "--rustc", str(source), str(out)],
                cwd=ROOT, capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            report = json.loads((out / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["wide_repeat"]["todo"], "repeat slice element", items["wide_repeat"]["todo"])
            self.assertEqual(
                items["noncopy_owned"]["todo"],
                "mutable zip requires Copy elements and captures",
                items["noncopy_owned"]["todo"],
            )


if __name__ == "__main__":
    unittest.main()
