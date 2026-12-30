import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

SOURCE = r'''
use std::convert::TryFrom;

pub fn vec_exact(input: Vec<u64>) -> [u64; 8] {
    input.try_into().unwrap()
}

pub fn vec_short() -> [u64; 2] {
    vec![1u64].try_into().unwrap()
}

pub fn vec_long() -> [u64; 2] {
    vec![1u64, 2, 3].try_into().unwrap()
}

pub fn vec_effect(counter: &mut u8) -> ([u8; 2], u8) {
    let converted: [u8; 2] = ({ *counter += 1; vec![*counter, *counter + 10] }).try_into().unwrap();
    (converted, *counter)
}

pub fn slice_u8(bytes: &[u8]) -> u64 {
    if let Ok(arr) = <[u8; 8]>::try_from(bytes) {
        u64::from_le_bytes(arr)
    } else {
        0
    }
}

pub fn method_u16(bytes: &[u16]) -> u32 {
    if let Ok(arr) = bytes.try_into() as Result<[u16; 3], _> {
        u32::from(arr[0]) + u32::from(arr[1]) * 65536 + u32::from(arr[2])
    } else {
        9
    }
}

pub fn array_source(data: &[u16; 3]) -> u32 {
    match <[u16; 3]>::try_from(&data[..]) {
        Ok(arr) => u32::from(arr[0]) + u32::from(arr[1]),
        Err(_) => 0,
    }
}

pub fn caller(bytes: &[u8]) -> u64 {
    slice_u8(bytes)
}
'''

ORACLE_MAIN = r'''
fn join_u8(data: &[u8]) -> String {
    if data.is_empty() { "-".into() } else { data.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",") }
}
fn join_u16(data: &[u16]) -> String {
    if data.is_empty() { "-".into() } else { data.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",") }
}
fn bytes_u8(len: usize) -> Vec<u8> { (0..len).map(|i| (1 + i * 17) as u8).collect() }
fn bytes_u16(len: usize) -> Vec<u16> { (0..len).map(|i| (1000 + i * 257) as u16).collect() }
fn main() {
    for len in [0usize, 1, 7, 8, 9] {
        let data = bytes_u8(len);
        println!("u8 {} {}", join_u8(&data), slice_u8(&data));
        println!("caller {} {}", join_u8(&data), caller(&data));
    }
    for len in [0usize, 2, 3, 4] {
        let data = bytes_u16(len);
        println!("u16 {} {}", join_u16(&data), method_u16(&data));
        if len == 3 {
            let arr: [u16; 3] = data.try_into().unwrap();
            println!("array {} {}", join_u16(&arr), array_source(&arr));
        }
    }
    let exact = vec![1u64, 2, 3, 4, 5, 6, 7, 0x8000000000000000];
    println!("vec {} {}", exact.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","), vec_exact(exact).iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","));
    for x in [0u8, 4, 100] {
        let mut counter = x;
        let (out, seen) = vec_effect(&mut counter);
        println!("effect {} {} {} {}", x, out[0], out[1], seen);
    }
}
'''

NEGATIVE_SOURCE = r'''
#[derive(Clone, Copy)]
pub struct Plain(pub u8);

pub fn generic_copy<T: Copy>(data: &[T]) -> Option<[T; 2]> {
    <[T; 2]>::try_from(data).ok()
}

pub fn struct_copy(data: &[Plain]) -> Option<[Plain; 2]> {
    <[Plain; 2]>::try_from(data).ok()
}

pub fn wide(data: &[u128]) -> Option<[u128; 2]> {
    <[u128; 2]>::try_from(data).ok()
}

pub fn large(data: &[u8]) -> Option<[u8; 65]> {
    <[u8; 65]>::try_from(data).ok()
}

pub fn vec_result(input: Vec<u8>) -> Result<[u8; 2], Vec<u8>> {
    input.try_into()
}
'''


def unsigned_array(text, suffix):
    if text.strip() in ("", "-"):
        return "[]"
    return "[" + ",".join(f"{part}{suffix}" for part in text.strip().split(",")) + "]"


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class ArrayTryConversion(unittest.TestCase):
    def translate(self, source: Path, port: Path):
        translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
        self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
        return json.loads((port / "translation.json").read_text())

    def test_slice_and_vec_array_conversions_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "arrays.rs"
            source.write_text(SOURCE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertEqual(len(rows), 19)

            port = root / "port"
            report = self.translate(source, port)
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            for name in ["vec_exact", "vec_short", "vec_long", "vec_effect", "slice_u8", "method_u16", "array_source", "caller"]:
                self.assertIsNone(todos[name], name)

            lines = ["namespace baport", "", 'test "array try conversion" {']
            for index, row in enumerate(rows):
                parts = row.split()
                tag = parts[0]
                if tag in ("u8", "caller"):
                    data = unsigned_array(parts[1], "u8")
                    expected = parts[2]
                    lines.append(f"    assert {tag if tag != 'u8' else 'slice_u8'}({data}) == {expected}u64")
                elif tag == "u16":
                    data = unsigned_array(parts[1], "u16")
                    lines.append(f"    assert method_u16({data}) == {parts[2]}u32")
                elif tag == "array":
                    data = unsigned_array(parts[1], "u16")
                    lines.append(f"    assert array_source({data}) == {parts[2]}u32")
                elif tag == "vec":
                    data = unsigned_array(parts[1], "u64")
                    expected = unsigned_array(parts[2], "u64")
                    lines.append(f"    assert vec_exact({data}) == {expected}")
                elif tag == "effect":
                    lines.append(f"    let counter{index} = {parts[1]}u8")
                    lines.append(f"    let effect{index} = vec_effect(mut counter{index})")
                    lines.append(f"    assert effect{index}.0 == [{parts[2]}u8, {parts[3]}u8]")
                    lines.append(f"    assert effect{index}.1 == {parts[4]}u8")
                    lines.append(f"    assert counter{index} == {parts[4]}u8")
            lines.append("}")
            lines.append("")
            lines.append('test "short vec conversion traps" {')
            lines.append("    assert vec_short()[0] == 1u64")
            lines.append("}")
            lines.append("")
            lines.append('test "long vec conversion traps" {')
            lines.append("    assert vec_long()[0] == 1u64")
            lines.append("}")
            (port / "arrays_test.blood").write_text("\n".join(lines) + "\n")

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "array try conversion"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1", native.stdout + native.stderr)

            for test_name, rust_call in [
                ("short vec conversion traps", "vec_short()"),
                ("long vec conversion traps", "vec_long()"),
            ]:
                blood = subprocess.run(
                    ["blood", "--db", str(root / ("db-" + test_name.replace(' ', '-'))), "test", "--engine", "native", test_name],
                    cwd=port,
                    env=env,
                    capture_output=True,
                    text=True,
                )
                self.assertNotEqual(blood.returncode, 0, test_name)
                self.assertIn("blood trap:", blood.stdout + blood.stderr)
                runner = root / "panic.rs"
                runner.write_text(SOURCE + f'\nfn main() {{ assert!(std::panic::catch_unwind(|| {rust_call}).is_err()); }}\n')
                panic_binary = root / "panic-oracle"
                built = subprocess.run(
                    ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", runner, "-O", "-o", panic_binary],
                    capture_output=True,
                    text=True,
                )
                self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
                rust = subprocess.run([panic_binary], capture_output=True, text=True)
                self.assertEqual(rust.returncode, 0, rust.stdout + rust.stderr)

    def test_unproven_elements_lengths_and_vec_results_stay_todo(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "negative.rs"
            source.write_text(NEGATIVE_SOURCE)
            port = root / "port"
            report = self.translate(source, port)
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            self.assertEqual(todos["generic_copy"], "try array conversion element")
            self.assertEqual(todos["struct_copy"], "try array conversion element")
            self.assertEqual(todos["wide"], "try array conversion element")
            self.assertEqual(todos["large"], "try array conversion length")
            self.assertEqual(todos["vec_result"], "try array conversion source")


if __name__ == "__main__":
    unittest.main()
