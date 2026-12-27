import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
pub fn byte_view(xs: &[u8]) -> &[u8] { bytemuck::cast_slice(xs) }
pub fn byte_copy(xs: &[u8]) -> Vec<u8> { bytemuck::cast_slice(xs).to_owned() }
pub fn byte_len_plus(xs: &[u8], extra: usize) -> usize {
    bytemuck::cast_slice::<u8, u8>(xs).len() + extra
}
"""

NEGATIVE = r"""
pub fn wide_view(xs: &[u16]) -> &[u8] { bytemuck::cast_slice(xs) }
pub fn signed_view(xs: &[i8]) -> &[u8] { bytemuck::cast_slice(xs) }
"""

ORACLE = r"""
use podbytes::*;

fn print_assertions(call: &str, values: &[u8]) {
    println!("    let result = {call}");
    println!("    assert result.len() == {}u64", values.len());
    for (index, value) in values.iter().enumerate() {
        println!("    assert result[{index}u64] == {value}u8");
    }
}

fn main() {
    let input = [0u8, 1, 127, 128, 255];
    println!("namespace baport");
    println!("test \"pod byte identity cast\" {{");
    print_assertions("byte_view([0u8, 1u8, 127u8, 128u8, 255u8])", byte_view(&input));
    println!("}}");
    println!("test \"pod byte identity copy\" {{");
    print_assertions("byte_copy([0u8, 1u8, 127u8, 128u8, 255u8])", &byte_copy(&input));
    println!("}}");
    println!("test \"pod byte identity length\" {{");
    println!("    assert byte_len_plus([0u8, 1u8, 127u8, 128u8, 255u8], 2u64) == {}u64", byte_len_plus(&input, 2));
    println!("}}");
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class BytemuckIdentityCast(unittest.TestCase):
    def translate(self, source):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        port = root / "port"
        (root / "Cargo.toml").write_text("""[package]
name = "podbytes"
version = "0.1.0"
edition = "2024"

[dependencies]
bytemuck = "=1.25.2"
""")
        (root / "src").mkdir()
        (root / "src/lib.rs").write_text(source)
        subprocess.run([*CLI, root / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
        return root, port, json.loads((port / "translation.json").read_text())

    def test_identity_byte_cast_matches_rust(self):
        root, port, report = self.translate(SOURCE)
        self.assertEqual(report["blocked"], 0, [f for f in report["functions"] if f["todo"]])
        (root / "src/main.rs").write_text(ORACLE)
        oracle = subprocess.run(
            ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
            cwd=root, capture_output=True, text=True,
        )
        self.assertEqual(oracle.returncode, 0, oracle.stderr)
        (port / "pod_test.blood").write_text(oracle.stdout)
        env = dict(os.environ)
        env["BLOOD_NO_VERDICT_CACHE"] = "1"
        check = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
            cwd=port, env=env, capture_output=True, text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
        native = subprocess.run(
            ["blood", "test", "pod_test.blood", "--engine", "native", "--db", root / "native.db"],
            cwd=port, env=env, capture_output=True, text=True,
        )
        output = native.stdout + native.stderr
        self.assertEqual(native.returncode, 0, output[-2500:])
        self.assertIn("passed=3 failed=0 skipped=0 refused=0", output)

    def test_wider_and_signed_elements_stay_conservative(self):
        _, _, report = self.translate(NEGATIVE)
        items = {item["name"]: item for item in report["functions"]}
        self.assertEqual(items["wide_view"]["todo"], "unsupported pod byte cast")
        self.assertEqual(items["signed_view"]["todo"], "unsupported pod byte cast")


if __name__ == "__main__":
    unittest.main()
