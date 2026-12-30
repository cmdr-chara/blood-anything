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
CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", ROOT.parent / "clones" / "Rust"))
ALGORITHM = CHECKOUT / "src/math/karatsuba_multiplication.rs"
MASK = (1 << 64) - 1

PROBES = r'''
pub fn u128_text(x: u128) -> String { x.to_string() }
pub fn i128_text(x: i128) -> String { x.to_string() }
pub fn parse_unwrap_u(text: &str) -> u128 { text.parse().unwrap() }
pub fn parse_unwrap_i(text: &str) -> i128 { text.parse().unwrap() }
pub fn direct_multiply_probe(a: i128, b: i128) -> i128 { _multiply(a, b) }
pub fn normalize_probe(a: String, n: usize) -> String { normalize(a, n) }
'''


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


def pair(value):
    value %= 1 << 128
    return f"({value & MASK}u64, {value >> 64}u64)"


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class WideIntegerText(unittest.TestCase):
    @unittest.skipUnless(ALGORITHM.is_file(), "requires the pinned TheAlgorithms/Rust checkout")
    def test_wide_display_parse_unwrap_and_karatsuba(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rust_source = ALGORITHM.read_text().split("#[cfg(test)]", 1)[0] + PROBES
            source = root / "input.rs"
            source.write_text(rust_source)
            unsigned = [
                0, 1, 9, 10, (1 << 64) - 1, 1 << 64, (1 << 64) + 15,
                (1 << 96) + 123456789, (1 << 127), (1 << 128) - 1,
                0x123456789ABCDEF0123456789ABCDEF0,
            ]
            signed = [
                0, 1, -1, 9, -10, (1 << 63) - 1, -(1 << 63),
                (1 << 64), -(1 << 64), (1 << 127) - 1, -(1 << 127),
                -98432123456789012345678901234,
            ]
            parse_cases = [
                ("u", "0"), ("u", "+00042"), ("u", "340282366920938463463374607431768211455"),
                ("i", "-170141183460469231731687303715884105728"),
                ("i", "170141183460469231731687303715884105727"),
                ("i", "+1"), ("i", "-0"),
            ]
            products = [
                (0, 0), (2, 3), (9, 9), (10, 10), (12, 34), (99, 99),
                (314159265, 314159265), (123456789, 101112131415),
                (3141592653589793232, 2718281828459045233),
                (99999999, 99999999), (123456789012345, 98765432109876),
            ]
            main = ["fn main() {"]
            for value in unsigned:
                main.append(f' println!("U{{}}", u128_text({value}u128));')
            for value in signed:
                main.append(f' println!("I{{}}", i128_text({value}i128));')
            for kind, text in parse_cases:
                function = "parse_unwrap_u" if kind == "u" else "parse_unwrap_i"
                main.append(f' println!("P{{}}", {function}({json.dumps(text)}));')
            for a, b in products:
                main.append(f' println!("M{{}}", multiply({a}i128, {b}i128));')
            for a, b in products:
                main.append(f' println!("D{{}}", direct_multiply_probe({a}i128, {b}i128));')
            for text, width in [("", 0), ("12", 5), ("123", 2), ("", 3), ("00012", 5)]:
                main.append(f' println!("N{{}}", normalize_probe({json.dumps(text)}.to_string(), {width}));')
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
                "multiply", "_multiply", "normalize", "u128_text", "i128_text",
                "parse_unwrap_u", "parse_unwrap_i", "direct_multiply_probe", "normalize_probe",
            ):
                self.assertIsNone(items[name]["todo"], name)

            lines = ['test "wide integer display parse and karatsuba" {']
            cursor = 0
            for value in unsigned:
                expected = oracle[cursor][1:]
                self.assertEqual(expected, str(value))
                lines.append(f"    assert baport.u128_text({pair(value)}) == {json.dumps(expected)}")
                cursor += 1
            for value in signed:
                expected = oracle[cursor][1:]
                self.assertEqual(expected, str(value))
                lines.append(f"    assert baport.i128_text({pair(value)}) == {json.dumps(expected)}")
                cursor += 1
            for kind, text in parse_cases:
                expected = int(oracle[cursor][1:])
                function = "parse_unwrap_u" if kind == "u" else "parse_unwrap_i"
                lines.append(f"    assert baport.{function}({json.dumps(text)}) == {pair(expected)}")
                cursor += 1
            direct_lines = ["namespace baport", 'test "direct private karatsuba bodies" {']
            for a, b in products:
                expected = int(oracle[cursor][1:])
                self.assertEqual(expected, a * b)
                lines.append(f"    assert baport.multiply({pair(a)}, {pair(b)}) == {pair(expected)}")
                cursor += 1
            for a, b in products:
                expected = int(oracle[cursor][1:])
                self.assertEqual(expected, a * b)
                direct_lines.append(f"    assert _multiply({pair(a)}, {pair(b)}) == {pair(expected)}")
                cursor += 1
            for text, width in [("", 0), ("12", 5), ("123", 2), ("", 3), ("00012", 5)]:
                expected = oracle[cursor][1:]
                self.assertEqual(expected, text.rjust(width, "0"))
                direct_lines.append(f"    assert normalize(move {json.dumps(text)}, {width}) == {json.dumps(expected)}")
                cursor += 1
            lines.append("}")
            direct_lines.append("}")
            test = port / "wide_text_test.blood"
            test.write_text("\n".join(lines) + "\n")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", result.stdout)
            direct_test = port / "wide_text_direct_test.blood"
            direct_test.write_text("\n".join(direct_lines) + "\n")
            direct_result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "direct-db", direct_test],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(direct_result.returncode, 0, direct_result.stdout + direct_result.stderr)
            self.assertIn(
                "listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                direct_result.stdout,
            )
            self.assertEqual(cursor, len(oracle))

            panic_source = root / "panic_oracle.rs"
            panic_source.write_text(
                rust_source
                + '\nfn main() { println!("{}", parse_unwrap_u("12x")); }\n'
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
            self.assertIn("unwrap", panic_run.stderr)
            panic_test = port / "wide_text_panic_test.blood"
            panic_test.write_text(
                'test "invalid wide parse unwrap panics like Rust" {\n'
                '    let x: (u64, u64) = baport.parse_unwrap_u("12x")\n'
                '    assert x == (0u64, 0u64)\n'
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
            panic_output = panic_result.stdout + panic_result.stderr
            self.assertNotEqual(panic_result.returncode, 0)
            self.assertIn("executed=1 passed=0 failed=1", panic_output)
            self.assertIn("assertion_failed", panic_output)
