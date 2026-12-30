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
ALGORITHM = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", ROOT.parent / "clones" / "Rust")) / "src/conversions/binary_to_hexadecimal.rs"

PROBES = r'''
pub fn zero_flag_text(s: &str) -> String { format!("{:>06}|{:<06}|{:^06}|{:06}", s, s, s, s) }
pub fn zero_flag_bool(v: bool) -> String { format!("{:>06}|{:<06}|{:06}", v, v, v) }
pub fn zero_flag_char(c: char) -> String { format!("{:>06}|{:<06}|{:06}", c, c, c) }
pub fn choose_trimmed(s: &str, strip: bool) -> String {
    let s = s.trim();
    let s = if strip { &s[1..] } else { s };
    String::from(s)
}
'''


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


def quoted(text):
    return json.dumps(text, ensure_ascii=False)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ConversionFormatConstants(unittest.TestCase):
    def test_binary_to_hexadecimal_and_text_zero_flag(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rust_source = ALGORITHM.read_text()
            rust_source = rust_source.split("#[cfg(test)]", 1)[0]
            rust_source += PROBES
            source = root / "input.rs"
            source.write_text(rust_source)

            hex_cases = [
                "", "1111", "1010", "0000", "0001", "-1010", "-0001",
                " 1010 ", "\t1111\n", "2", "10x01", "é", "-", "-2",
                "1" * 32, "0" * 35 + "1", "10 10", "--1",
            ]
            probe_cases = [
                ("zero_flag_text", "ab"), ("zero_flag_text", "abcdefg"),
                ("zero_flag_text", "é"), ("zero_flag_bool", True),
                ("zero_flag_bool", False), ("zero_flag_char", "x"),
                ("zero_flag_char", "é"), ("choose_trimmed", "  abc  ", True),
                ("choose_trimmed", "  abc  ", False), ("choose_trimmed", "\txy\n", True),
            ]
            main = ["fn main() {"]
            for text in hex_cases:
                main.append(f" println!(\"{{}}\", binary_to_hexadecimal({quoted(text)}));")
            for case in probe_cases:
                if case[0] == "zero_flag_text":
                    main.append(f" println!(\"{{}}\", zero_flag_text({quoted(case[1])}));")
                elif case[0] == "zero_flag_bool":
                    main.append(f" println!(\"{{}}\", zero_flag_bool({str(case[1]).lower()}));")
                elif case[0] == "zero_flag_char":
                    main.append(f" println!(\"{{}}\", zero_flag_char('{case[1]}'));")
                else:
                    main.append(f" println!(\"{{}}\", choose_trimmed({quoted(case[1])}, {str(case[2]).lower()}));")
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
            for name in (
                "binary_to_hexadecimal",
                "zero_flag_text",
                "zero_flag_bool",
                "zero_flag_char",
                "choose_trimmed",
            ):
                self.assertIsNone(items[name]["todo"], name)

            lines = ['test "conversion formatting and structural constants" {']
            cursor = 0
            for text in hex_cases:
                lines.append(
                    f"    assert baport.binary_to_hexadecimal({quoted(text)}) == {quoted(oracle[cursor])}"
                )
                cursor += 1
            for case in probe_cases:
                if case[0] == "zero_flag_text":
                    call = f"baport.zero_flag_text({quoted(case[1])})"
                elif case[0] == "zero_flag_bool":
                    call = f"baport.zero_flag_bool({str(case[1]).lower()})"
                elif case[0] == "zero_flag_char":
                    call = f"baport.zero_flag_char({ord(case[1])}u32)"
                else:
                    call = f"baport.choose_trimmed({quoted(case[1])}, {str(case[2]).lower()})"
                lines.append(f"    assert {call} == {quoted(oracle[cursor])}")
                cursor += 1
            lines.append("}")
            test = port / "conversion_test.blood"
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

            panic_source = root / "panic_oracle.rs"
            panic_source.write_text(
                rust_source
                + '\nfn main() { println!("{}", binary_to_hexadecimal("1")); }\n'
            )
            panic_bin = root / "panic_oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", panic_source, "-o", panic_bin],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stderr)
            panic_run = subprocess.run([panic_bin], capture_output=True, text=True)
            self.assertNotEqual(panic_run.returncode, 0)
            self.assertIn("attempt to subtract with overflow", panic_run.stderr)
            panic_test = port / "conversion_panic_test.blood"
            panic_test.write_text(
                'test "short unpadded input overflows like Rust" {\n'
                '    let x: str = baport.binary_to_hexadecimal("1")\n'
                '    assert x == "unreachable"\n'
                '}\n'
            )
            panic_result = subprocess.run(
                [
                    "blood", "test", "--engine", "native", "--db", root / "panic-db",
                    panic_test,
                ],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertNotEqual(panic_result.returncode, 0)
            panic_output = panic_result.stdout + panic_result.stderr
            self.assertIn("executed=1 passed=0 failed=1", panic_output)
            self.assertIn("integer_overflow", panic_output)

    def test_non_copy_constant_slice_remains_todo(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "bad.rs"
            port = root / "port"
            source.write_text(
                'static BAD: &[String] = &[String::new()];\n'
                'pub fn bad_len() -> usize { BAD.len() }\n'
            )
            translated = subprocess.run(
                [*CLI, source, port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            item = {item["rust"]: item for item in report["functions"]}["bad_len"]
            self.assertIsNotNone(item["todo"])
            self.assertIn("constant type", item["todo"])
