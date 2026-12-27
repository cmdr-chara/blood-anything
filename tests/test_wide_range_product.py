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
CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", ROOT.parent / "clones" / "Rust"))

SOURCE = """
fn mark(log: &mut u64, mark: u64, value: i128) -> i128 {
    *log = *log * 10 + mark;
    value
}
pub fn product_i128(lo: i128, hi: i128) -> i128 { (lo..=hi).product() }
pub fn product_u128(lo: u128, hi: u128) -> u128 { (lo..=hi).product() }
pub fn ordered() -> u64 {
    let mut log = 0u64;
    let product: i128 = (mark(&mut log, 1, 2)..=mark(&mut log, 2, 3)).product();
    product as u64 * 100 + log
}
"""


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


def pair(value):
    value %= 1 << 128
    return f"({value & MASK}u64, {value >> 64}u64)"


def product(lo, hi, bits=128, signed=True):
    value = 1
    if lo <= hi:
        for item in range(lo, hi + 1):
            value *= item
    modulus = 1 << bits
    value %= modulus
    if signed and value >= 1 << (bits - 1):
        value -= modulus
    return value


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class WideRangeProduct(unittest.TestCase):
    def test_signed_unsigned_empty_endpoint_and_order(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "wide_range.rs"
            source.write_text(SOURCE)
            signed_cases = [
                (0, 0),
                (1, 1),
                (1, 5),
                (2, 3),
                (-5, -2),
                (-2, 2),
                (-1, 0),
                (5, 1),
                (5, -5),
                (-3, -1),
                (1, 0),
                (-(1 << 127), -(1 << 127)),
                (((1 << 127) - 1), ((1 << 127) - 1)),
            ]
            unsigned_cases = [
                (1, 1),
                (1, 6),
                (2, 4),
                (5, 1),
                (0, 2),
                ((1 << 128) - 1, (1 << 128) - 1),
            ]
            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + """
fn main() {
""" + "".join(
                f'    println!("s {{}}", product_i128({lo}i128, {hi}i128));\n'
                for lo, hi in signed_cases
            ) + "".join(
                f'    println!("u {{}}", product_u128({lo}u128, {hi}u128));\n'
                for lo, hi in unsigned_cases
            ) + '    println!("o {}", ordered());\n'
                '    let overflowed = std::panic::catch_unwind(|| product_i128(2, 1000)).is_err();\n'
                '    println!("overflowed {}", overflowed as u8);\n'
                "}\n")
            binary = root / "oracle"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle, "-C", "overflow-checks=on", "-o", binary],
                check=True,
                capture_output=True,
                text=True,
            )
            rows = subprocess.check_output([binary], text=True).splitlines()
            expected_signed = [int(row.split()[1]) for row in rows if row.startswith("s ")]
            expected_unsigned = [int(row.split()[1]) for row in rows if row.startswith("u ")]
            self.assertEqual([int(row.split()[1]) for row in rows if row.startswith("o ")], [612])
            self.assertEqual([row for row in rows if row.startswith("overflowed ")], ["overflowed 1"])

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            for item in report["functions"]:
                self.assertIsNone(item["todo"], item["name"])
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port,
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19"},
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertTrue(json.loads(check.stdout)["ok"])

            lines = ['test "wide inclusive range products" {']
            for (lo, hi), expected in zip(signed_cases, expected_signed):
                lines.append(f"    assert baport.product_i128({pair(lo)}, {pair(hi)}) == {pair(expected)}")
            for (lo, hi), expected in zip(unsigned_cases, expected_unsigned):
                lines.append(f"    assert baport.product_u128({pair(lo)}, {pair(hi)}) == {pair(expected)}")
            lines.append("    assert baport.ordered() == 612u64")
            lines.append("}")
            test = port / "wide_range_test.blood"
            test.write_text("\n".join(lines) + "\n")
            env = {
                **os.environ,
                "BLOOD_CC": "/usr/bin/clang-19",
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
            self.assertIn("picked=1 executed=1 passed=1 failed=0", result.stdout)

            overflow = port / "overflow_test.blood"
            overflow.write_text(
                'test "wide range product overflow" { let ignored = baport.product_i128((2u64, 0u64), (232u64, 0u64)) }\n'
            )
            negative = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "overflow-db", overflow],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertNotEqual(negative.returncode, 0)
            self.assertIn("assertion_failed", negative.stdout + negative.stderr)


    def test_trig_callers_real_crate(self):
        tol = 1e-10
        radian_cases = [0.0, 0.5, -1.5707963267948966, 20.0 * 3.141592653589793]
        degree_cases = [0, 45, -90, 180]
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="trigoracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'the_algorithms_rust={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            lines = [
                "use the_algorithms_rust::math::{cosine, cosine_no_radian_arg, cotan, cotan_no_radian_arg, sine, sine_no_radian_arg, tan, tan_no_radian_arg};",
                "fn main() {",
                f"    let tol = {tol}f64;",
            ]
            for x in radian_cases:
                lines.extend([
                    f'    println!("sinf{radian_cases.index(x)} {{}}", sine({x!r}f64, tol).to_bits());',
                    f'    println!("cosf{radian_cases.index(x)} {{}}", cosine({x!r}f64, tol).to_bits());',
                    f'    println!("tanf{radian_cases.index(x)} {{}}", tan({x!r}f64, tol).to_bits());',
                    f'    println!("cotf{radian_cases.index(x)} {{}}", cotan({x!r}f64, tol).to_bits());',
                ])
            for x in degree_cases:
                lines.extend([
                    f'    println!("sindeg{degree_cases.index(x)} {{}}", sine_no_radian_arg({x}i32, tol).to_bits());',
                    f'    println!("cosdeg{degree_cases.index(x)} {{}}", cosine_no_radian_arg({x}i32, tol).to_bits());',
                    f'    println!("tandeg{degree_cases.index(x)} {{}}", tan_no_radian_arg({x}i32, tol).to_bits());',
                    f'    println!("cotdeg{degree_cases.index(x)} {{}}", cotan_no_radian_arg({x}i32, tol).to_bits());',
                ])
            lines.extend([
                '    println!("sini {}", sine(1i32, tol).to_bits());',
                '    println!("cosi {}", cosine(1i32, tol).to_bits());',
                '    println!("badsin {}", sine(f64::INFINITY, tol).to_bits());',
                '    println!("badcos {}", cosine(f64::NAN, tol).to_bits());',
                "}",
            ])
            (root / "oracle/src/main.rs").write_text("\n".join(lines) + "\n")
            oracle_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root / "oracle",
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            rows = {}
            for line in oracle_run.stdout.splitlines():
                key, value = line.split()
                rows[key] = int(value)
            self.assertEqual(len(rows), 4 * len(radian_cases) + 4 * len(degree_cases) + 4)

            port = root / "port"
            translated = subprocess.run(
                [*CLI, CHECKOUT / "Cargo.toml", port],
                capture_output=True,
                text=True,
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in [
                "math::trig_functions::template",
                "math::trig_functions::template::factorial",
                "math::trig_functions::sine",
                "math::trig_functions::cosine",
                "math::trig_functions::tan",
                "math::trig_functions::cotan",
                "math::trig_functions::sine_no_radian_arg",
                "math::trig_functions::cosine_no_radian_arg",
                "math::trig_functions::tan_no_radian_arg",
                "math::trig_functions::cotan_no_radian_arg",
            ]:
                self.assertIsNone(items[name]["todo"], name)

            blood = [
                "namespace baport",
                "impl BaTrait_std_convert_Into<f64> for f64 { fn into_T(move x: f64) -> f64 { x } }",
                "impl BaTrait_std_convert_Into<f64> for i32 { fn into_T(move x: i32) -> f64 { x.to_f64() } }",
                "service InspectErr { fn verify(); }",
                "layer ErrLog: BaStderr, InspectErr {",
                "    let state: std.sync.Mutex<Vec<str>> = std.sync.Mutex.new<Vec<str>>([])",
                "    fn write(text: str) { state.with(|mut parts| parts.push(text.clone())) }",
                "    fn verify() {",
                "        state.with(|mut parts| {",
                "            let buf = \"\".clone()",
                "            for i in 0u64..parts.len() { buf.push(parts[i]) }",
                "            assert buf == \"This function does not accept invalid arguments.\\nThis function does not accept invalid arguments.\\n\"",
                "        })",
                "    }",
                "}",
                'test "wide range factorial powers trig callers" {',
                "    provide { ErrLog } {",
                f"        let tol: f64 = {tol}f64",
            ]
            for x in radian_cases:
                literal = f"{x!r}f64"
                blood.extend([
                    f"        assert sine<f64>({literal}, tol).to_bits() == {rows[f'sinf{radian_cases.index(x)}']}u64",
                    f"        assert cosine<f64>({literal}, tol).to_bits() == {rows[f'cosf{radian_cases.index(x)}']}u64",
                    f"        assert tan<f64>({literal}, tol).to_bits() == {rows[f'tanf{radian_cases.index(x)}']}u64",
                    f"        assert cotan<f64>({literal}, tol).to_bits() == {rows[f'cotf{radian_cases.index(x)}']}u64",
                    f"        assert sine__f64({literal}, tol).to_bits() == {rows[f'sinf{radian_cases.index(x)}']}u64",
                    f"        assert cosine__f64({literal}, tol).to_bits() == {rows[f'cosf{radian_cases.index(x)}']}u64",
                    f"        assert tan__f64({literal}, tol).to_bits() == {rows[f'tanf{radian_cases.index(x)}']}u64",
                    f"        assert cotan__f64({literal}, tol).to_bits() == {rows[f'cotf{radian_cases.index(x)}']}u64",
                ])
            # The same labels repeat in the oracle for every input. Use the first
            # input for these direct assertions and check input-specific callers below.
            blood.extend([
                f"        assert sine<i32>(1i32, tol).to_bits() == {rows['sini']}u64",
                f"        assert cosine<i32>(1i32, tol).to_bits() == {rows['cosi']}u64",
                f"        assert sine<f64>(f64.from_bits(9218868437227405312u64), tol).to_bits() == {rows['badsin']}u64",
                f"        assert cosine<f64>(f64.from_bits(9221120237041090560u64), tol).to_bits() == {rows['badcos']}u64",
            ])
            for x in degree_cases:
                blood.extend([
                    f"        assert sine_no_radian_arg<i32>({x}i32, tol).to_bits() == {rows[f'sindeg{degree_cases.index(x)}']}u64",
                    f"        assert cosine_no_radian_arg<i32>({x}i32, tol).to_bits() == {rows[f'cosdeg{degree_cases.index(x)}']}u64",
                    f"        assert tan_no_radian_arg<i32>({x}i32, tol).to_bits() == {rows[f'tandeg{degree_cases.index(x)}']}u64",
                    f"        assert cotan_no_radian_arg<i32>({x}i32, tol).to_bits() == {rows[f'cotdeg{degree_cases.index(x)}']}u64",
                ])
            blood.append("        InspectErr.verify()")
            blood.extend([
                "    }",
                "}",
            ])
            test = port / "trig_wide_range_test.blood"
            test.write_text("\n".join(blood) + "\n")
            env = {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "trig-test-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("picked=1 executed=1 passed=1 failed=0", result.stdout)


if __name__ == "__main__":
    unittest.main()
