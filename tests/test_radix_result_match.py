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
ALGORITHM = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", ROOT.parent / "clones" / "Rust")) / "src/conversions/hexadecimal_to_decimal.rs"
BASE16 = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", ROOT.parent / "clones" / "Rust")) / "src/ciphers/base16.rs"

PROBES = r'''
pub fn radix_named_unused(text: &str) -> Result<u64, &'static str> {
    match u64::from_str_radix(text, 16) {
        Ok(value) => Ok(value),
        Err(error) => Err("bad"),
    }
}
pub fn radix_error_debug(text: &str) -> String {
    match u64::from_str_radix(text, 16) {
        Ok(value) => value.to_string(),
        Err(error) => format!("{error:?}"),
    }
}
'''


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


def quoted(text):
    return json.dumps(text, ensure_ascii=False)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class RadixResultMatch(unittest.TestCase):
    def test_hexadecimal_to_decimal_and_unused_error_binding(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rust_source = BASE16.read_text().split("#[cfg(test)]", 1)[0]
            rust_source += ALGORITHM.read_text().split("#[cfg(test)]", 1)[0]
            rust_source += PROBES
            source = root / "input.rs"
            source.write_text(rust_source)
            hex_cases = [
                "", "0", "f", "F", "deadBEEF", "ffffffffffffffff",
                "10000000000000000", "000000000000000010", "+1", "-1",
                "g", "é", " ", "f" * 64, "0123456789abcdefABCDEF",
            ]
            radix_cases = [
                "", "0", "+1", "-1", "ff", "FF", "ffffffffffffffff",
                "10000000000000000", "g", " 1", "1 ", "000000000000000001",
            ]
            base16_cases = [
                "", "00", "0001FF", "48656C6C6F20576F726C6421",
                "48454C4C4F20574F524C4421", "486", "ff", "0G", "é0",
                "0123456789ABCDEF", "0123456789abcdef", "0",
            ]
            main = ["fn main() {"]
            for text in hex_cases:
                main.append(
                    f' match hexadecimal_to_decimal({quoted(text)}) {{ Ok(v) => println!("O{{}}", v), Err(e) => println!("E{{:?}}", e) }}'
                )
            for text in radix_cases:
                main.append(
                    f' match radix_named_unused({quoted(text)}) {{ Ok(v) => println!("O{{}}", v), Err(e) => println!("E{{:?}}", e) }}'
                )
            for text in base16_cases:
                main.append(
                    f' match base16_decode({quoted(text)}) {{ Ok(v) => println!("V{{:?}}", v), Err(e) => println!("E{{:?}}", e) }}'
                )
            main.append("}")
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(rust_source + "\n" + "\n".join(main) + "\n")
            oracle_bin = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle_source, "-o", oracle_bin],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stderr)
            run = subprocess.run([oracle_bin], capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr)
            oracle = run.stdout.splitlines()

            port = root / "port"
            translated = subprocess.run(
                [*CLI, source, port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in ("hexadecimal_to_decimal", "radix_named_unused", "base16_decode"):
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(
                items["radix_error_debug"]["todo"],
                "non-primitive integer receiver or overloaded dereference",
            )

            lines = ['test "radix result match with unobserved errors" {']
            cursor = 0
            boundary = len(hex_cases) + len(radix_cases)
            for text in hex_cases + radix_cases + base16_cases:
                if cursor < len(hex_cases):
                    function = "hexadecimal_to_decimal"
                elif cursor < boundary:
                    function = "radix_named_unused"
                else:
                    function = "base16_decode"
                expected = oracle[cursor]
                call = f"baport.{function}({quoted(text)})"
                if expected.startswith("O"):
                    value = int(expected[1:])
                    lines.append(
                        f"    assert match (try {call}) {{ .Ok(v) => v == {value}u64, .Err(_) => false }}"
                    )
                elif expected.startswith("V"):
                    values = eval(expected[1:])
                    vector = "[" + ", ".join(f"{byte}u8" for byte in values) + "]"
                    lines.append(
                        f"    assert match (try {call}) {{ .Ok(v) => v == {vector}, .Err(_) => false }}"
                    )
                else:
                    message = json.loads(expected[1:])
                    lines.append(
                        f"    assert match (try {call}) {{ .Ok(_) => false, .Err(e) => e.value == {quoted(message)} }}"
                    )
                cursor += 1
            lines.append("}")
            test = port / "radix_match_test.blood"
            test.write_text("\n".join(lines) + "\n")
            env = {
                **os.environ,
                "BLOOD_CC": os.environ.get("BLOOD_CC", "clang"),
                "BLOOD_NO_VERDICT_CACHE": "1",
            }
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)
            self.assertEqual(cursor, len(oracle))
