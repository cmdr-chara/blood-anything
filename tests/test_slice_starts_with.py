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

PROBE = r'''
pub fn starts(input: &[u8], prefix: &[u8]) -> bool { input.starts_with(prefix) }
pub fn starts_vec(input: Vec<u8>, prefix: &[u8]) -> bool { input.starts_with(prefix) }
pub fn starts_array(input: &[u16; 4], prefix: &[u16]) -> bool { input.starts_with(prefix) }
pub fn starts_float(input: &[f32], prefix: &[f32]) -> bool { input.starts_with(prefix) }
pub fn string_negative(input: &[String], prefix: &[String]) -> bool { input.starts_with(prefix) }
pub fn tuple_negative(input: &[(u8, u8)], prefix: &[(u8, u8)]) -> bool { input.starts_with(prefix) }
pub fn wide_negative(input: &[u128], prefix: &[u128]) -> bool { input.starts_with(prefix) }
'''


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class SliceStartsWith(unittest.TestCase):
    def test_scalar_prefixes_match_rust_and_nontrivial_elements_stay_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "probe.rs"
            probe.write_text(PROBE)
            runner = root / "runner.rs"
            runner.write_text(
                '''include!("probe.rs");
fn main() {
    println!("a={}", starts(&[1, 2, 3], &[1, 2]));
    println!("b={}", starts(&[1, 2, 3], &[1, 3]));
    println!("c={}", starts(&[1], &[1, 2]));
    println!("d={}", starts(&[], &[]));
    println!("e={}", starts_vec(vec![7, 8, 9], &[7, 8]));
    println!("f={}", starts_array(&[300u16, 2, 3, 4], &[300]));
    println!("g={}", starts_float(&[f32::NAN], &[f32::NAN]));
    println!("h={}", starts_float(&[0.0], &[-0.0]));
}
'''
            )
            compile_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", str(runner), "-o", str(root / "runner")],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compile_run.returncode, 0, compile_run.stdout + compile_run.stderr)
            run = subprocess.run([str(root / "runner")], capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            rust = dict(line.split("=", 1) for line in run.stdout.splitlines())

            port = root / "port"
            result = subprocess.run([*CLI, probe, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["starts", "starts_vec", "starts_array", "starts_float"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            for name in ["string_negative", "tuple_negative", "wide_negative"]:
                self.assertIsNotNone(items[name]["todo"], (name, items[name]["todo"]))

            (port / "starts_test.blood").write_text(
                f'''namespace baport

test "starts_with scalar prefixes match Rust" {{
    assert starts([1u8, 2u8, 3u8], [1u8, 2u8]) == {rust['a']}
    assert starts([1u8, 2u8, 3u8], [1u8, 3u8]) == {rust['b']}
    assert starts([1u8], [1u8, 2u8]) == {rust['c']}
    assert starts([], []) == {rust['d']}
    assert starts_vec([7u8, 8u8, 9u8], [7u8, 8u8]) == {rust['e']}
    assert starts_array([300u16, 2u16, 3u16, 4u16], [300u16]) == {rust['f']}
    assert starts_float([0f32/0f32], [0f32/0f32]) == {rust['g']}
    assert starts_float([0f32], [-0f32]) == {rust['h']}
}}
'''
            )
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
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "starts_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()
