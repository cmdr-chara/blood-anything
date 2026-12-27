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
MASK = (1 << 64) - 1


def installed():
    return shutil.which("rustup") and shutil.which("blood") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


def pair(value):
    value %= 1 << 128
    return f"({value & MASK}u64, {(value >> 64) & MASK}u64)"


SOURCE = r'''
pub fn xor_zip_fold(xs: &[u128], ys: &[u128]) -> u128 {
    xs.iter().zip(ys.iter()).fold(0, |acc, x| acc + (x.0 ^ x.1))
}
pub fn xor_zip_copied(xs: &[u128], ys: &[u128]) -> u128 {
    xs.iter().copied().zip(ys.iter().copied()).fold(0, |acc, x| acc + (x.0 ^ x.1))
}
pub fn xor_refs(a: &u128, b: &u128) -> u128 { a ^ b }
pub fn xor_mixed(a: u128, b: &u128) -> u128 { a ^ b }
pub fn count_u128(x: u128) -> u32 { x.count_ones() }
pub fn count_i128(x: i128) -> u32 { x.count_ones() }
pub fn negative_ref_add(a: &u128, b: &u128) -> u128 { a + b }
'''

ORACLE_MAIN = r'''
fn main() {
    let cases = [
        (0u128, 0u128),
        (1, 0),
        (u128::MAX, 0),
        (u128::MAX, u128::MAX),
        (1u128 << 127, (1u128 << 64) + 3),
        (0x8123456789abcdefedcba98765432110u128, 0x9e3779b97f4a7c15f39cc0605cedc835u128),
    ];
    for (a, b) in cases {
        println!("xor {a} {b} {}", a ^ b);
        println!("counta {a} {}", a.count_ones());
        println!("countb {b} {}", b.count_ones());
    }
    let xs = [0u128, 1, 1u128 << 64, 1u128 << 127];
    let ys = [0u128, 3, 1u128 << 65, 7];
    println!("fold {} {}", xor_zip_fold(&xs, &ys), xor_zip_copied(&xs, &ys));
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class WideReferenceFold(unittest.TestCase):
    def test_reference_xor_fold_and_count_ones_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "wide.rs"
            source.write_text(SOURCE)
            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle, "-O", "-C", "overflow-checks=on", "-o", binary],
                check=True,
                capture_output=True,
                text=True,
            )
            rows = subprocess.check_output([binary], text=True).splitlines()
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["xor_zip_fold", "xor_zip_copied", "xor_refs", "xor_mixed", "count_u128", "count_i128"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["negative_ref_add"]["todo"], "unsupported 128-bit expression")

            lines = ["namespace baport", "", 'test "wide reference xor fold count" {']
            counts = {}
            fold = None
            for row in rows:
                parts = row.split()
                if parts[0] == "xor":
                    a, b, expected = map(int, parts[1:])
                    lines.append(f"    assert xor_refs({pair(a)}, {pair(b)}) == {pair(expected)}")
                    lines.append(f"    assert xor_mixed({pair(a)}, {pair(b)}) == {pair(expected)}")
                elif parts[0] == "counta":
                    counts[int(parts[1])] = int(parts[2])
                elif parts[0] == "countb":
                    counts[int(parts[1])] = int(parts[2])
                else:
                    fold = (int(parts[1]), int(parts[2]))
            for value, expected in counts.items():
                lines.append(f"    assert count_u128({pair(value)}) == {expected}u32")
                lines.append(f"    assert count_i128({pair(value)}) == {expected}u32")
            xs = [0, 1, 1 << 64, 1 << 127]
            ys = [0, 3, 1 << 65, 7]
            xs_blood = "[" + ", ".join(pair(x) for x in xs) + "]"
            ys_blood = "[" + ", ".join(pair(y) for y in ys) + "]"
            self.assertIsNotNone(fold)
            self.assertEqual(fold[0], fold[1])
            lines.append(f"    assert xor_zip_fold({xs_blood}, {ys_blood}) == {pair(fold[0])}")
            lines.append(f"    assert xor_zip_copied({xs_blood}, {ys_blood}) == {pair(fold[0])}")
            lines.append("}")
            test = port / "wide_reference_test.blood"
            test.write_text("\n".join(lines) + "\n")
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
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "wide_reference_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)

    @unittest.skipUnless(
        os.environ.get("BA_IMAGEPROC_CHECKOUT") and Path(os.environ["BA_IMAGEPROC_CHECKOUT"]).exists(),
        "requires BA_IMAGEPROC_CHECKOUT",
    )
    def test_real_brief_hamming_distance(self):
        imageproc = Path(os.environ["BA_IMAGEPROC_CHECKOUT"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, imageproc / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            item = next(
                item for item in report["functions"]
                if item["rust"] == "<binary_descriptors::brief::BriefDescriptor as binary_descriptors::BinaryDescriptor>::hamming_distance"
            )
            self.assertIsNone(item["todo"])
            blood = f'''
namespace baport

test "brief hamming distance" {{
    let corner = Corner {{ x: 0u32, y: 0u32, score: 0f32 }}
    let left = BriefDescriptor {{
        bits: [{pair(0)}, {pair((1 << 128) - 1)}, {pair(1 << 64)}],
        corner,
    }}
    let right = BriefDescriptor {{
        bits: [{pair(0)}, {pair(1)}, {pair(3 << 65)}],
        corner,
    }}
    assert binary_descriptors__brief__BriefDescriptor_hamming_distance(left, right) == 130u32
}}
'''
            (port / "brief_hamming_test.blood").write_text(blood)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "brief_hamming_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)
