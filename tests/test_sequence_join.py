import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

SOURCE = r'''
pub fn arrays(parts: &[[u8; 4]]) -> Vec<u8> {
    parts.concat()
}

pub fn joined(parts: &[[u8; 2]], sep: &[u8]) -> Vec<u8> {
    parts.join(sep)
}

pub fn vectors(parts: &[Vec<u16>], sep: &[u16]) -> Vec<u16> {
    parts.join(sep)
}

pub fn scalar_separator(parts: &[Vec<u8>], sep: u8) -> Vec<u8> {
    parts.join(&sep)
}

pub fn slices(parts: &[&[u16]], sep: &[u16]) -> Vec<u16> {
    parts.join(sep)
}

pub fn effects(parts: &[[u8; 1]], count: &mut u64) -> (Vec<u8>, u64) {
    let out = ({ *count += 1; parts }).join({ *count += 1; &[7u8][..] });
    (out, *count)
}

pub fn generic_scalar<T: Copy>(parts: &[[u8; 1]], sep: &[u8], _marker: T) -> Vec<u8> {
    parts.join(sep)
}

pub fn generic_caller(parts: &[[u8; 1]], sep: &[u8]) -> Vec<u8> {
    generic_scalar(parts, sep, 0u8)
}
'''

NEGATIVE = r'''
#[derive(Clone)]
pub struct Probe(pub u8);

pub fn structs(parts: &[[Probe; 1]]) -> Vec<Probe> {
    parts.concat()
}

pub fn generic_parts<T: Clone>(parts: &[Vec<T>]) -> Vec<T> {
    parts.concat()
}

pub fn custom_allocator(parts: &[Vec<u8, std::alloc::System>]) -> Vec<u8> {
    parts.concat()
}
'''

ORACLE_MAIN = r'''
fn print_u8(label: &str, values: &[u8]) {
    println!("{} {}", label, values.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","));
}
fn print_u16(label: &str, values: &[u16]) {
    println!("{} {}", label, values.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","));
}
fn main() {
    let empty_arrays: &[[u8; 4]] = &[];
    print_u8("arrays_empty", &arrays(empty_arrays));
    print_u8("arrays", &arrays(&[[1, 2, 3, 4], [5, 6, 7, 8]]));
    let empty_joined: &[[u8; 2]] = &[];
    print_u8("joined_empty", &joined(empty_joined, &[9, 8]));
    print_u8("joined_one", &joined(&[[1, 2]], &[9, 8]));
    print_u8("joined_two", &joined(&[[1, 2], [3, 4]], &[9, 8]));
    let vec_parts = [vec![], vec![300u16, 400], vec![500u16]];
    print_u16("vectors", &vectors(&vec_parts, &[9, 8]));
    let first = [11u16, 12];
    let second = [13u16];
    let slice_parts = [&first[..], &[][..], &second[..]];
    print_u16("slices", &slices(&slice_parts, &[7]));
    let mut count = 3u64;
    let effect = effects(&[[4], [5]], &mut count);
    print_u8("effect", &effect.0);
    println!("effectcount {}", effect.1);
    let empty_effect_parts: &[[u8; 1]] = &[];
    let mut empty_count = 5u64;
    let empty_effect = effects(empty_effect_parts, &mut empty_count);
    print_u8("emptyeffect", &empty_effect.0);
    println!("emptyeffectcount {}", empty_effect.1);
    print_u8("generic", &generic_caller(&[[1], [2]], &[9]));
    print_u8("scalar", &scalar_separator(&[vec![1, 2], vec![], vec![3]], 9));
}
'''


def installed():
    return shutil.which("rustup") and shutil.which("blood") and shutil.which("cargo") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


def vector(csv, suffix):
    if not csv:
        return "[]"
    return "[" + ",".join(f"{part}{suffix}" for part in csv.split(",")) + "]"


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class SequenceJoin(unittest.TestCase):
    def translate(self, source_text, root, name="input.rs", target="port"):
        source = root / name
        source.write_text(source_text)
        port = root / target
        result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return source, port

    def test_scalar_join_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            _, port = self.translate(SOURCE, root)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in (
                "arrays", "joined", "vectors", "slices", "effects", "scalar_separator", "generic_scalar", "generic_caller",
            ):
                self.assertIsNone(items[name]["todo"], name)

            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle-bin"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = subprocess.check_output([binary], text=True).splitlines()
            values = {}
            for row in rows:
                label, value = row.split(" ", 1)
                values[label] = value

            lines = ["namespace baport", "", 'test "sequence join" {']
            lines.append("    assert arrays([]) == []")
            lines.append(f"    assert arrays([[1u8,2u8,3u8,4u8],[5u8,6u8,7u8,8u8]]) == {vector(values['arrays'], 'u8')}")
            lines.append("    assert joined([], [9u8,8u8]) == []")
            lines.append(f"    assert joined([[1u8,2u8]], [9u8,8u8]) == {vector(values['joined_one'], 'u8')}")
            lines.append(f"    assert joined([[1u8,2u8],[3u8,4u8]], [9u8,8u8]) == {vector(values['joined_two'], 'u8')}")
            lines.append(f"    assert vectors([[],[300u16,400u16],[500u16]], [9u16,8u16]) == {vector(values['vectors'], 'u16')}")
            lines.append(f"    assert scalar_separator([[1u8,2u8],[],[3u8]], 9u8) == {vector(values['scalar'], 'u8')}")
            lines.append(f"    assert slices([[11u16,12u16],[],[13u16]], [7u16]) == {vector(values['slices'], 'u16')}")
            lines.append("    let effect_count = 3u64")
            lines.append("    let effect_result = effects([[4u8],[5u8]], mut effect_count)")
            lines.append(f"    assert effect_result.0 == {vector(values['effect'], 'u8')}")
            lines.append(f"    assert effect_result.1 == {values['effectcount']}u64")
            lines.append(f"    assert effect_count == {values['effectcount']}u64")
            lines.append("    let empty_effect_count = 5u64")
            lines.append("    let empty_effect_result = effects([], mut empty_effect_count)")
            lines.append("    assert empty_effect_result.0 == []")
            lines.append(f"    assert empty_effect_result.1 == {values['emptyeffectcount']}u64")
            lines.append(f"    assert empty_effect_count == {values['emptyeffectcount']}u64")
            lines.append(f"    assert generic_scalar<u8>([[1u8],[2u8]], [9u8], 0u8) == {vector(values['generic'], 'u8')}")
            lines.append(f"    assert generic_caller([[1u8],[2u8]], [9u8]) == {vector(values['generic'], 'u8')}")
            lines.append("}")
            test_file = port / "sequence_join_test.blood"
            test_file.write_text("\n".join(lines) + "\n")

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
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", test_file.name],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)

    def test_non_scalar_and_generic_parts_stay_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            _, port = self.translate(NEGATIVE, root, "negative.rs", "negative-port")
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(items["structs"]["todo"], "join element")
            self.assertEqual(items["generic_parts"]["todo"], "join element")
            self.assertEqual(items["custom_allocator"]["todo"], "join element")
