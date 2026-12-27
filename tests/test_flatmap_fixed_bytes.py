import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

SOURCE = r'''
pub fn le64(h: [u64; 8], nn: usize) -> Vec<u8> {
    h.iter().flat_map(|n| n.to_le_bytes()).take(nn).collect()
}

pub fn be32(h: [u32; 4], nn: usize) -> Vec<u8> {
    h.iter().flat_map(|n| n.to_be_bytes()).take(nn).collect()
}

pub fn ne16(h: [u16; 3]) -> Vec<u8> {
    h.iter().flat_map(|n| n.to_ne_bytes()).collect()
}

pub fn effectful_take(h: [u16; 2], counter: &mut u8) -> (Vec<u8>, u8) {
    let out = h
        .iter()
        .flat_map(|n| n.to_le_bytes())
        .take({ *counter += 1; 3 })
        .collect();
    (out, *counter)
}

pub fn caller(h: [u64; 8], nn: usize) -> Vec<u8> {
    le64(h, nn)
}
'''

ORACLE_MAIN = r'''
fn join(data: &[u8]) -> String {
    if data.is_empty() { "-".into() } else { data.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",") }
}
fn main() {
    let h64 = [1u64, 0x0102030405060708, u64::MAX, 0, 17, 33, 65, 129];
    for nn in [0usize, 1, 7, 8, 9, 63, 64, 65] {
        println!("le64 {} {}", nn, join(&le64(h64, nn)));
        println!("caller {} {}", nn, join(&caller(h64, nn)));
    }
    let h32 = [1u32, 0xa0b0c0d0, u32::MAX, 0];
    for nn in [0usize, 1, 4, 5, 16, 17] {
        println!("be32 {} {}", nn, join(&be32(h32, nn)));
    }
    println!("ne16 {}", join(&ne16([1u16, 0xabcd, u16::MAX])));
    for x in [0u8, 4, 250] {
        let mut counter = x;
        let (out, seen) = effectful_take([0x0201u16, 0xff00], &mut counter);
        println!("effect {} {} {}", x, join(&out), seen);
    }
}
'''

NEGATIVE_SOURCE = r'''
pub fn effectful_callback(h: [u64; 2], counter: &mut u64) -> Vec<u8> {
    h.iter().flat_map(|n| { *counter += 1; n.to_le_bytes() }).collect()
}

pub fn array_identity(h: [u8; 2]) -> Vec<u8> {
    h.iter().flat_map(|n| [*n]).collect()
}

pub fn vec_source(h: Vec<u64>) -> Vec<u8> {
    h.iter().flat_map(|n| n.to_le_bytes()).collect()
}

pub fn too_long(h: [u64; 9]) -> Vec<u8> {
    h.iter().flat_map(|n| n.to_le_bytes()).collect()
}

pub fn filtered(h: [u64; 2]) -> Vec<u8> {
    h.iter().filter(|n| **n != 0).flat_map(|n| n.to_le_bytes()).collect()
}

struct Byteish(u8);
impl Byteish { fn to_le_bytes(&self) -> [u8; 1] { [self.0] } }
pub fn custom_method(h: [Byteish; 2]) -> Vec<u8> {
    h.iter().flat_map(|n| n.to_le_bytes()).collect()
}
'''


def u8s(text):
    if text.strip() in ("", "-"):
        return "[]"
    return "[" + ",".join(f"{part}u8" for part in text.strip().split(",")) + "]"


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class FlatMapFixedBytes(unittest.TestCase):
    def test_fixed_primitive_byte_flatmap_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "flat.rs"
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
            self.assertEqual(len(rows), 26)

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            for name in ["le64", "be32", "ne16", "effectful_take", "caller"]:
                self.assertIsNone(todos[name], (name, todos[name]))

            h64 = "[1u64, 72623859790382856u64, 18446744073709551615u64, 0u64, 17u64, 33u64, 65u64, 129u64]"
            h32 = "[1u32, 2695938256u32, 4294967295u32, 0u32]"
            lines = ["namespace baport", "", 'test "fixed byte flatmap" {']
            for index, row in enumerate(rows):
                parts = row.split()
                tag = parts[0]
                if tag in ("le64", "caller"):
                    lines.append(f"    assert {tag}({h64}, {parts[1]}u64) == {u8s(parts[2])}")
                elif tag == "be32":
                    lines.append(f"    assert be32({h32}, {parts[1]}u64) == {u8s(parts[2])}")
                elif tag == "ne16":
                    lines.append(f"    assert ne16([1u16, 43981u16, 65535u16]) == {u8s(parts[1])}")
                elif tag == "effect":
                    lines.append(f"    let counter{index} = {parts[1]}u8")
                    lines.append(f"    let effect{index} = effectful_take([513u16, 65280u16], mut counter{index})")
                    lines.append(f"    assert effect{index}.0 == {u8s(parts[2])}")
                    lines.append(f"    assert effect{index}.1 == {parts[3]}u8")
                    lines.append(f"    assert counter{index} == {parts[3]}u8")
            lines.append("}")
            (port / "flat_test.blood").write_text("\n".join(lines) + "\n")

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
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "fixed byte flatmap"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1", native.stdout + native.stderr)

    def test_unproven_flatmaps_stay_todo(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "negative.rs"
            source.write_text(NEGATIVE_SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            self.assertEqual(todos["effectful_callback"], "flat_map callback")
            self.assertEqual(todos["array_identity"], "flat_map callback")
            self.assertEqual(todos["vec_source"], "flat_map source")
            self.assertEqual(todos["too_long"], "flat_map length")
            self.assertEqual(todos["filtered"], "flat_map source")
            self.assertEqual(todos["custom_method"], "flat_map callback")


if __name__ == "__main__":
    unittest.main()
