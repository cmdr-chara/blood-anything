import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import installed

ROOT = Path(__file__).resolve().parents[1]

LIB_RS = r'''
use std::collections::TryReserveError;

pub fn make_u8(capacity: usize) -> Result<Vec<u8>, TryReserveError> {
    let mut vec = Vec::new();
    vec.try_reserve_exact(capacity)?;
    Ok(vec)
}

pub fn filled_u8(fill: usize, additional: usize) -> Result<Vec<u8>, TryReserveError> {
    let mut vec = Vec::new();
    for _ in 0..fill {
        vec.push(7u8);
    }
    vec.try_reserve_exact(additional)?;
    Ok(vec)
}

pub fn zst_units(additional: usize) -> Result<Vec<()>, TryReserveError> {
    let mut vec = Vec::new();
    vec.try_reserve_exact(additional)?;
    Ok(vec)
}

pub fn make_copy<T: Copy>(capacity: usize, value: T) -> Result<Vec<T>, TryReserveError> {
    let mut vec = Vec::new();
    vec.try_reserve_exact(capacity)?;
    vec.push(value);
    Ok(vec)
}

pub fn copy_u8(capacity: usize, value: u8) -> Result<Vec<u8>, TryReserveError> {
    make_copy(capacity, value)
}

pub fn copy_u16(capacity: usize, value: u16) -> Result<Vec<u16>, TryReserveError> {
    make_copy(capacity, value)
}

pub fn effect_exact(counter: &mut u64, amount: usize) -> u64 {
    let mut vec: Vec<u8> = Vec::new();
    let result = vec.try_reserve_exact({
        *counter += 1;
        amount
    });
    *counter += if result.is_ok() { 10 } else { 100 };
    *counter
}

pub enum ReserveError {
    Capacity,
}

pub fn mapped(capacity: usize) -> Result<Vec<u8>, ReserveError> {
    let mut vec = Vec::new();
    vec.try_reserve_exact(capacity).map_err(|_| ReserveError::Capacity)?;
    Ok(vec)
}

pub fn mapped_effect(counter: &mut u64, capacity: usize) -> u64 {
    let mut vec: Vec<u8> = Vec::new();
    let result = vec.try_reserve_exact(capacity).map_err(|_| {
        *counter += 1;
        ReserveError::Capacity
    });
    *counter += if result.is_ok() { 10 } else { 100 };
    *counter
}

pub fn non_exact(counter: &mut u64, amount: usize) -> u64 {
    let mut vec: Vec<u8> = Vec::new();
    let result = vec.try_reserve({
        *counter += 1;
        amount
    });
    *counter += if result.is_ok() { 10 } else { 100 };
    *counter
}
'''

MAIN_RS = r'''
use tryreserve::{copy_u16, copy_u8, effect_exact, filled_u8, make_u8, mapped, zst_units};

fn main() {
    println!("test \"fallible exact vector reserve\" {{");
    for capacity in [0usize, 1, 3] {
        let direct = make_u8(capacity).unwrap();
        println!("    assert match (try make_u8({capacity}u64)) {{ .Ok(v) => v.len() == {}u64, .Err(_) => false }}", direct.len());
    }
    println!("    assert match (try make_u8({}u64)) {{ .Ok(_) => false, .Err(_) => true }}", usize::MAX);

    let filled = filled_u8(2, 1).unwrap();
    println!("    assert match (try filled_u8(2u64, 1u64)) {{ .Ok(v) => v.len() == {}u64 && v[0] == {}u8 && v[1] == {}u8, .Err(_) => false }}", filled.len(), filled[0], filled[1]);
    let len_overflow = (isize::MAX as usize) - 1;
    assert!(filled_u8(2, len_overflow).is_err());
    println!("    assert match (try filled_u8(2u64, {len_overflow}u64)) {{ .Ok(_) => false, .Err(_) => true }}");

    assert!(zst_units(usize::MAX).is_ok());
    println!("    assert match (try zst_units({}u64)) {{ .Ok(v) => v.len() == 0u64, .Err(_) => false }}", usize::MAX);

    let copied8 = copy_u8(2, 41).unwrap();
    println!("    assert match (try copy_u8(2u64, 41u8)) {{ .Ok(v) => v.len() == {}u64 && v[0] == {}u8, .Err(_) => false }}", copied8.len(), copied8[0]);
    println!("    assert match (try copy_u8({}u64, 41u8)) {{ .Ok(_) => false, .Err(_) => true }}", usize::MAX);
    println!("    assert match (try make_copy__u8(2u64, 41u8)) {{ .Ok(v) => v.len() == {}u64 && v[0] == {}u8, .Err(_) => false }}", copied8.len(), copied8[0]);

    let copied16 = copy_u16(2, 1041).unwrap();
    println!("    assert match (try copy_u16(2u64, 1041u16)) {{ .Ok(v) => v.len() == {}u64 && v[0] == {}u16, .Err(_) => false }}", copied16.len(), copied16[0]);
    println!("    assert match (try make_copy__u16(2u64, 1041u16)) {{ .Ok(v) => v.len() == {}u64 && v[0] == {}u16, .Err(_) => false }}", copied16.len(), copied16[0]);
    let overflow16 = (isize::MAX as usize) / 2 + 1;
    assert!(copy_u16(overflow16, 1).is_err());
    println!("    assert match (try copy_u16({overflow16}u64, 1u16)) {{ .Ok(_) => false, .Err(_) => true }}");

    assert_eq!(effect_exact(&mut 0, 3), 11);
    println!("    assert effect_exact(mut 0u64, 3u64) == 11u64");
    assert!(mapped(3).is_ok());
    println!("    assert match (try mapped(3u64)) {{ .Ok(v) => v.len() == 0u64, .Err(_) => false }}");
    assert!(mapped(usize::MAX).is_err());
    println!("    assert match (try mapped({}u64)) {{ .Ok(_) => false, .Err(_) => true }}", usize::MAX);

    assert_eq!(effect_exact(&mut 0, usize::MAX), 101);
    println!("    assert effect_exact(mut 0u64, {}u64) == 101u64", usize::MAX);
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class VecTryReserveExact(unittest.TestCase):
    def test_exact_reserve_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text("""[package]
name = "tryreserve"
version = "0.1.0"
edition = "2021"
[workspace]
""")
            (crate / "src/lib.rs").write_text(LIB_RS)
            (crate / "src/main.rs").write_text(MAIN_RS)
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"],
                cwd=crate, capture_output=True, text=True, timeout=300,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            translated = subprocess.run(
                ["python3", "skills/blood-anything/scripts/ba.py", "translate",
                 str(crate / "Cargo.toml"), str(port), "--rustc"],
                cwd=ROOT, capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in [
                "make_u8", "filled_u8", "zst_units", "copy_u8", "copy_u16", "effect_exact", "mapped"
            ]:
                self.assertIsNone(functions[name]["todo"], (name, functions[name]["todo"]))
            self.assertEqual(functions["make_copy"]["todo"], "vector element layout")
            self.assertIsNotNone(functions["non_exact"]["todo"])
            self.assertIsNotNone(functions["mapped_effect"]["todo"])
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIsNone(instances["make_copy__u8"]["todo"])
            self.assertIsNone(instances["make_copy__u16"]["todo"])
            (port / "try_reserve_test.blood").write_text("namespace baport\n\n" + oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            verdict = json.loads(check.stdout)
            self.assertTrue(verdict["ok"])
            self.assertEqual(verdict["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "try_reserve_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
