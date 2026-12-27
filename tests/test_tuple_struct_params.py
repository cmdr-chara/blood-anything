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
IMAGEPROC_ENV = os.environ.get("BA_IMAGEPROC_CHECKOUT")
IMAGEPROC = Path(IMAGEPROC_ENV) if IMAGEPROC_ENV else None

SOURCE = r'''
pub struct Wrap<T>(pub T);
pub struct Pair(pub u8, pub u16);
pub struct Manual(pub u8);
impl Clone for Manual {
    fn clone(&self) -> Self { panic!("clone must not be invoked") }
}

pub fn unwrap_generic<T>(Wrap(x): Wrap<T>) -> T { x }
pub fn unwrap_u8(x: Wrap<u8>) -> u8 { unwrap_generic(x) }
pub fn second(Pair(_a, b): Pair) -> u16 { b }
pub fn manual_move(Manual(x): Manual) -> u8 { x }
pub fn partial(Pair(x, ..): Pair) -> u8 { x }
'''

ORACLE = SOURCE.replace('pub fn partial', 'fn unused_partial') + r'''
fn main() {
    println!("{} {} {} {}", unwrap_generic(Wrap(7u8)), unwrap_u8(Wrap(9u8)), second(Pair(3u8, 513u16)), manual_move(Manual(5u8)));
}
'''


def installed():
    return shutil.which("rustup") and shutil.which("blood") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class TupleStructParams(unittest.TestCase):
    def test_tuple_struct_parameter_destructuring_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            binary = root / "oracle"
            compile_oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle, "--edition=2024", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compile_oracle.returncode, 0, compile_oracle.stdout + compile_oracle.stderr)
            row = subprocess.check_output([binary], text=True).strip()
            self.assertEqual(row, "7 9 513 5")

            source = root / "params.rs"
            source.write_text(SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["unwrap_generic", "unwrap_u8", "second", "manual_move"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertIsNotNone(items["partial"]["todo"])

            (port / "tuple_struct_params.blood").write_text('''namespace baport

test "tuple struct parameter destructuring" {
    assert unwrap_generic<u8>(move Wrap { field0: 7u8 }) == 7u8
    assert unwrap_u8(move Wrap { field0: 9u8 }) == 9u8
    assert second(move Pair { field0: 3u8, field1: 513u16 }) == 513u16
    assert manual_move(move Manual { field0: 5u8 }) == 5u8
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "tuple_struct_params.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)

    @unittest.skipUnless(
        IMAGEPROC is not None and IMAGEPROC.exists(), "requires BA_IMAGEPROC_CHECKOUT"
    )
    def test_real_hash_distances_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oraclecrate"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(f'''
[package]
name = "hash-oracle"
version = "0.1.0"
edition = "2021"
[workspace]
[dependencies]
imageproc = {{ path = "{IMAGEPROC.as_posix()}" }}
image = "0.25.8"
''')
            (oracle / "src/main.rs").write_text(r'''
use image::{ImageBuffer, Luma};
use imageproc::image_hash::{average_hash, phash};
fn make(offset: u32) -> ImageBuffer<Luma<f32>, Vec<f32>> {
    ImageBuffer::from_fn(7, 5, |x, y| Luma([((x * 3 + y * 7 + offset) % 251) as f32]))
}
fn main() {
    let a1 = average_hash(&make(0));
    let a2 = average_hash(&make(13));
    let p1 = phash(&make(0));
    let p2 = phash(&make(13));
    println!("{:?} {:?}", a1, a2);
    println!("{:?} {:?}", p1, p2);
    println!("{} {}", a1.hamming_distance(a2), p1.hamming_distance(p2));
}
''')
            run = subprocess.run(
                ["cargo", "run", "--quiet", "--release"], cwd=oracle, capture_output=True, text=True
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            rows = run.stdout.splitlines()
            self.assertEqual(len(rows), 3)
            pattern = re.compile(r"\w+\(Bits64\((\d+)\)\)")
            bits = [[int(value) for value in pattern.findall(row)] for row in rows[:2]]
            self.assertTrue(all(len(row) == 2 for row in bits), rows)
            expected_average, expected_phash = map(int, rows[2].split())

            port = root / "port"
            translated = subprocess.run(
                [*CLI, IMAGEPROC / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "image_hash__average_hash__AverageHash_hamming_distance",
                "image_hash__phash__PHash_hamming_distance",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))

            def construct(name, value):
                return f"{name} {{ field0: Bits64 {{ field0: {value}u64 }} }}"

            average_left = construct("AverageHash", bits[0][0])
            average_right = construct("AverageHash", bits[0][1])
            phash_left = construct("PHash", bits[1][0])
            phash_right = construct("PHash", bits[1][1])
            (port / "hash_distances.blood").write_text(f'''namespace baport

test "hash tuple struct distances" {{
    assert image_hash__average_hash__AverageHash_hamming_distance({average_left}, {average_right}) == {expected_average}u32
    assert image_hash__phash__PHash_hamming_distance({phash_left}, {phash_right}) == {expected_phash}u32
}}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "hash_distances.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()
