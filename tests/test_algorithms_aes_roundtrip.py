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
AES = Path("/home/ubuntu/repos/clones/Rust/src/ciphers/aes.rs")


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


def bytes_expr(values):
    return "[" + ", ".join(f"{v}u8" for v in values) + "]"


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class AlgorithmsAesRoundtrip(unittest.TestCase):
    def test_real_aes_encrypt_decrypt_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "aes.rs"
            aes_source = AES.read_text().split("#[cfg(test)]", 1)[0]
            source.write_text(aes_source)

            cases = [
                (
                    "k128",
                    "AesKey::AesKey128",
                    [
                        0x2B, 0x7E, 0x15, 0x16, 0x28, 0xAE, 0xD2, 0xA6,
                        0xAB, 0xF7, 0x15, 0x88, 0x09, 0xCF, 0x4F, 0x3C,
                    ],
                    [
                        0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77,
                        0x88, 0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF,
                    ],
                ),
                (
                    "k192",
                    "AesKey::AesKey192",
                    [
                        0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07,
                        0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F,
                        0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17,
                    ],
                    [
                        0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77,
                        0x88, 0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF,
                    ],
                ),
                (
                    "k256",
                    "AesKey::AesKey256",
                    [
                        0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07,
                        0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F,
                        0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17,
                        0x18, 0x19, 0x1A, 0x1B, 0x1C, 0x1D, 0x1E, 0x1F,
                    ],
                    [
                        0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77,
                        0x88, 0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF,
                    ],
                ),
                (
                    "multi",
                    "AesKey::AesKey128",
                    [
                        0x2B, 0x7E, 0x15, 0x16, 0x28, 0xAE, 0xD2, 0xA6,
                        0xAB, 0xF7, 0x15, 0x88, 0x09, 0xCF, 0x4F, 0x3C,
                    ],
                    [
                        0x48, 0x65, 0x6C, 0x6C, 0x6F, 0x2C, 0x20, 0x63,
                        0x69, 0x70, 0x68, 0x65, 0x72, 0x20, 0x77, 0x6F,
                        0x72, 0x6C, 0x64, 0x21,
                    ],
                ),
            ]

            main = [
                "fn print_hex(v: &[u8]) {",
                '    for x in v { print!("{:02x}", x); }',
                "    println!();",
                "}",
                "fn main() {",
            ]
            for name, variant, key, plain in cases:
                main.extend([
                    f"    let key_{name} = {variant}({bytes_expr(key)});",
                    f"    let plain_{name}: [u8; {len(plain)}] = {bytes_expr(plain)};",
                    f"    let encrypted_{name} = aes_encrypt(&plain_{name}, key_{name});",
                    f"    print_hex(&encrypted_{name});",
                    f"    let decrypted_{name} = aes_decrypt(&encrypted_{name}, {variant}({bytes_expr(key)}));",
                    f"    print_hex(&decrypted_{name});",
                ])
            main.append("}")
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(aes_source + "\n" + "\n".join(main) + "\n")
            oracle_bin = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle_source, "-o", oracle_bin],
                capture_output=True, text=True,
            )
            self.assertEqual(built.returncode, 0, built.stderr)
            run = subprocess.run([oracle_bin], capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr)
            oracle = run.stdout.splitlines()
            self.assertEqual(len(oracle), len(cases) * 2)

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in ("aes_encrypt", "aes_decrypt", "add_round_key"):
                self.assertIsNone(items[name]["todo"], items[name]["todo"])

            def blood_vec(hex_text):
                return "[" + ", ".join(f"0x{hex_text[i:i+2]}u8" for i in range(0, len(hex_text), 2)) + "]"

            lines = ['namespace baport', '', 'test "real aes roundtrip" {']
            for index, (name, variant, key, plain) in enumerate(cases):
                encrypted = oracle[index * 2]
                decrypted = oracle[index * 2 + 1]
                blood_variant = variant.replace("AesKey::", "AesKey.")
                lines.extend([
                    f"    let plain_{name}: Vec<u8> = {bytes_expr(plain)}",
                    f"    let encrypted_{name} = aes_encrypt(plain_{name}[..], move {blood_variant} {{ field0: {bytes_expr(key)} }})",
                    f"    assert encrypted_{name} == {blood_vec(encrypted)}",
                    f"    let decrypted_{name} = aes_decrypt(encrypted_{name}[..], move {blood_variant} {{ field0: {bytes_expr(key)} }})",
                    f"    assert decrypted_{name} == {blood_vec(decrypted)}",
                ])
            lines.append("}")
            test = port / "aes_roundtrip_test.blood"
            test.write_text("\n".join(lines) + "\n")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "aes_roundtrip_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-3000:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
