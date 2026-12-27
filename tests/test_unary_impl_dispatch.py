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


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
        and (CHECKOUT / "Cargo.toml").is_file()
    )


@unittest.skipUnless(installed(), "requires Blood, pinned rustc-dev and the TheAlgorithms checkout")
class UnaryImplDispatch(unittest.TestCase):
    def test_prime_field_integer_mul_real_crate(self):
        cases = [
            (0, 0), (0, 5), (1, 0), (1, 1), (2, 3), (3, 5), (6, 7),
            (5, -1), (4, -2), (3, -7), (2, 31), (6, -31),
            (3, 3037000493), (4, -3037000493),
        ]
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="intmuloracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'the_algorithms_rust={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            lines = [
                "use the_algorithms_rust::math::{Field, PrimeField};",
                "fn main() {",
            ]
            for a, n in cases:
                lines.append(
                    f'    println!("{{}}", PrimeField::<7>::from({a}i64).integer_mul({n}i64).to_integer());'
                )
            lines.append("}")
            (root / "oracle/src/main.rs").write_text("\n".join(lines) + "\n")
            oracle_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root / "oracle",
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            oracle = [int(line) for line in oracle_run.stdout.splitlines()]
            self.assertEqual(len(oracle), len(cases))

            port = root / "port"
            translated = subprocess.run(
                [*CLI, CHECKOUT / "Cargo.toml", port],
                capture_output=True,
                text=True,
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["math__field__PrimeField_P__integer_mul"]["todo"])
            self.assertEqual(
                items["math__elliptic_curve__EllipticCurve_F__A__B__sub"]["todo"],
                "generic unary operation",
            )

            blood = [
                "namespace baport",
                "struct Const7 {}",
                "impl BaConst_u64 for Const7 { fn value() -> u64 { 7 } }",
                'test "prime field integer mul direct generic" {',
            ]
            for index, ((a, n), expected) in enumerate(zip(cases, oracle)):
                blood.extend([
                    f"    {{ let x{index}: PrimeField<Const7> = PrimeField<Const7> {{ a: {a}i64 }}",
                    f"      let r{index}: PrimeField<Const7> = math__field__PrimeField_P__integer_mul<Const7>(move x{index}, {n}i64)",
                    f"      assert math__field__PrimeField_P__to_integer<Const7>(r{index}) == {expected}u64 }}",
                ])
            blood.append("}")
            test = port / "integer_mul_test.blood"
            test.write_text("\n".join(blood) + "\n")
            env = {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", result.stdout)

            check_db = root / "check-db"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", check_db],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
