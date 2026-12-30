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
        subtractions = [
            ((0, 0), (0, 0)),
            ((0, 0), None),
            ((0, 0), (1, 3)),
            ((1, 3), (0, 0)),
            ((1, 3), (3, 4)),
            ((3, 4), (1, 3)),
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
                "use the_algorithms_rust::math::{EllipticCurve, Field, PrimeField};",
                "type E = EllipticCurve<PrimeField<7>, 1, 0>;",
                "fn pt(x: i64, y: i64) -> E { E::new(x, y).unwrap() }",
                "fn show(p: E) {",
                '    if p.is_infinity() { println!("inf") } else { println!("{} {}", p.x().to_integer(), p.y().to_integer()) }',
                "}",
                "fn main() {",
            ]
            for a, n in cases:
                lines.append(
                    f'    println!("{{}}", PrimeField::<7>::from({a}i64).integer_mul({n}i64).to_integer());'
                )
            for left, right in subtractions:
                lx, ly = left
                lhs = f"pt({lx}, {ly})"
                rhs = "E::infinity()" if right is None else f"pt({right[0]}, {right[1]})"
                lines.append(f"    show({lhs} - {rhs});")
            lines.append('    println!("{}", E::cardinality_counted_legendre());')
            lines.append('    println!("{}", E::cardinality());')
            lines.append("}")
            (root / "oracle/src/main.rs").write_text("\n".join(lines) + "\n")
            oracle_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root / "oracle",
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            oracle_lines = oracle_run.stdout.splitlines()
            self.assertEqual(len(oracle_lines), len(cases) + len(subtractions) + 2)
            oracle = [int(line) for line in oracle_lines[:len(cases)]]
            cardinality_oracle = [int(line) for line in oracle_lines[-2:]]
            subtraction_oracle = []
            for line in oracle_lines[len(cases):len(cases) + len(subtractions)]:
                if line == "inf":
                    subtraction_oracle.append(None)
                else:
                    x, y = line.split()
                    subtraction_oracle.append((int(x), int(y)))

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
            self.assertIsNone(items["math__elliptic_curve__EllipticCurve_F__A__B__sub"]["todo"])
            self.assertIsNone(items["math__elliptic_curve__EllipticCurve_math__field__PrimeField_P___A__B__cardinality_counted_legendre"]["todo"])
            self.assertIsNone(items["math__elliptic_curve__EllipticCurve_math__field__PrimeField_P___A__B__cardinality"]["todo"])
            self.assertEqual(
                items["math__elliptic_curve__EllipticCurve_math__field__PrimeField_P___A__B__cardinality_counted_table"]["todo"],
                "iterator source math::field::PrimeFieldElementsIter<P>",
            )
            self.assertEqual(
                items["math__elliptic_curve__EllipticCurve_F__A__B__hash"]["todo"],
                "generic trait operation",
            )

            blood = [
                "namespace baport",
                """
impl<P: BaConst_u64> BaTrait_std_ops_Add<PrimeField<P>> for PrimeField<P> {
    fn add(move arg0: PrimeField<P>, move arg1: PrimeField<P>) -> PrimeField<P> { math__field__PrimeField_P__add<P>(move arg0, move arg1) }
}
impl<P: BaConst_u64> BaTrait_std_ops_Sub<PrimeField<P>> for PrimeField<P> {
    fn sub(move arg0: PrimeField<P>, move arg1: PrimeField<P>) -> PrimeField<P> { math__field__PrimeField_P__sub<P>(move arg0, move arg1) }
}
impl<P: BaConst_u64> BaTrait_std_ops_Mul<PrimeField<P>> for PrimeField<P> {
    fn mul(move arg0: PrimeField<P>, move arg1: PrimeField<P>) -> PrimeField<P> { math__field__PrimeField_P__mul<P>(move arg0, move arg1) }
}
impl<P: BaConst_u64> BaTrait_std_ops_Div<PrimeField<P>> for PrimeField<P> {
    fn div(move arg0: PrimeField<P>, move arg1: PrimeField<P>) -> PrimeField<P> { math__field__PrimeField_P__div<P>(move arg0, move arg1) }
}
impl<P: BaConst_u64> BaTrait_std_ops_Neg<PrimeField<P>> for PrimeField<P> {
    fn neg(move arg0: PrimeField<P>) -> PrimeField<P> { math__field__PrimeField_P__neg<P>(move arg0) }
}
impl<P: BaConst_u64> BaTrait_std_cmp_PartialEq for PrimeField<P> {
    fn eq(arg0: PrimeField<P>, arg1: PrimeField<P>) -> bool { math__field__PrimeField_P__eq<P>(arg0, arg1) }
    fn ne(arg0: PrimeField<P>, arg1: PrimeField<P>) -> bool { !math__field__PrimeField_P__eq<P>(arg0, arg1) }
}
impl<P: BaConst_u64> BaTrait_std_cmp_Eq for PrimeField<P> {
}
impl<P: BaConst_u64> BaTrait_std_convert_Into<PrimeField<P>> for PrimeField<P> {
    fn into_T(move arg0: PrimeField<P>) -> PrimeField<P> { arg0 }
}
""",
                "struct Const7 {}",
                "impl BaConst_u64 for Const7 { fn value() -> u64 { 7 } }",
                "struct ConstA1 {}",
                "impl BaConst_i64 for ConstA1 { fn value() -> i64 { 1 } }",
                "struct ConstB0 {}",
                "impl BaConst_i64 for ConstB0 { fn value() -> i64 { 0 } }",
                """
fn point(x: i64, y: i64) -> EllipticCurve<PrimeField<Const7>, ConstA1, ConstB0> {
    EllipticCurve<PrimeField<Const7>, ConstA1, ConstB0> {
        infinity: false,
        x: PrimeField<Const7> { a: x },
        y: PrimeField<Const7> { a: y },
    }
}
fn infinity() -> EllipticCurve<PrimeField<Const7>, ConstA1, ConstB0> {
    EllipticCurve<PrimeField<Const7>, ConstA1, ConstB0> {
        infinity: true,
        x: PrimeField<Const7> { a: 0 },
        y: PrimeField<Const7> { a: 0 },
    }
}
fn coord(p: EllipticCurve<PrimeField<Const7>, ConstA1, ConstB0>) -> (bool, u64, u64) {
    (p.infinity, math__field__PrimeField_P__to_integer<Const7>(p.x), math__field__PrimeField_P__to_integer<Const7>(p.y))
}
""",
                'test "prime field integer mul direct generic" {',
            ]
            for index, ((a, n), expected) in enumerate(zip(cases, oracle)):
                blood.extend([
                    f"    {{ let x{index}: PrimeField<Const7> = PrimeField<Const7> {{ a: {a}i64 }}",
                    f"      let r{index}: PrimeField<Const7> = math__field__PrimeField_P__integer_mul<Const7>(move x{index}, {n}i64)",
                    f"      assert math__field__PrimeField_P__to_integer<Const7>(r{index}) == {expected}u64 }}",
                ])
            blood.extend([
                "}",
                'test "elliptic curve subtraction direct generic" {',
            ])
            for index, ((left, right), expected) in enumerate(zip(subtractions, subtraction_oracle)):
                lx, ly = left
                lhs = f"point({lx}, {ly})"
                rhs = "infinity()" if right is None else f"point({right[0]}, {right[1]})"
                if expected is None:
                    rendered = "(true, 0, 0)"
                else:
                    rendered = f"(false, {expected[0]}, {expected[1]})"
                blood.extend([
                    f"    let r{index} = math__elliptic_curve__EllipticCurve_F__A__B__sub({lhs}, {rhs})",
                    f"    assert coord(r{index}) == {rendered}",
                ])
            blood.extend([
                "}",
                'test "elliptic curve cardinality machine iterator" {',
                f"    assert math__elliptic_curve__EllipticCurve_math__field__PrimeField_P___A__B__cardinality_counted_legendre<Const7, ConstA1, ConstB0>() == {cardinality_oracle[0]}u64",
                f"    assert math__elliptic_curve__EllipticCurve_math__field__PrimeField_P___A__B__cardinality<Const7, ConstA1, ConstB0>() == {cardinality_oracle[1]}u64",
                "}",
            ])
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
            self.assertIn("picked=3 executed=3 passed=3 failed=0 skipped=0 refused=0", result.stdout)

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
