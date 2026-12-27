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

UNARY_SOURCE = r'''
use std::ops::{Neg, Not};

#[derive(Clone, Copy)]
pub struct Masked<const MASK: u8> { pub flags: u8 }

impl<const MASK: u8> Not for Masked<MASK> {
    type Output = u8;
    fn not(self) -> Self::Output { (!self.flags) & MASK }
}

impl<const MASK: u8> Neg for Masked<MASK> {
    type Output = i16;
    fn neg(self) -> Self::Output { -(self.flags as i16) }
}

fn next_masked(order: &mut u64, flags: u8) -> Masked<15> {
    *order += 1;
    Masked { flags }
}

fn next_masked_signed(order: &mut i64, flags: u8) -> Masked<15> {
    *order += 1;
    Masked { flags }
}

pub fn once_not(flags: u8) -> u64 {
    let mut order = 0u64;
    let value = !next_masked(&mut order, flags);
    order * 256 + value as u64
}

pub fn once_neg(flags: u8) -> i64 {
    let mut order = 0i64;
    let value = -next_masked_signed(&mut order, flags);
    order * 256 + value as i64
}

pub fn flip_masked<const MASK: u8>(x: Masked<MASK>) -> u8 { !x }
pub fn negate_masked<const MASK: u8>(x: Masked<MASK>) -> i16 { -x }

pub fn caller(flags: u8) -> i32 {
    let x = Masked::<15> { flags };
    flip_masked::<15>(x) as i32 + negate_masked::<15>(x) as i32
}

pub struct Typed<T> { pub value: T }
impl<T> Not for Typed<T> {
    type Output = bool;
    fn not(self) -> Self::Output { false }
}
pub fn typed_probe<T>(x: Typed<T>) -> bool { !x }
'''


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
        and (CHECKOUT / "Cargo.toml").is_file()
    )


def write_package(root, name, source, main):
    (root / "src").mkdir(parents=True)
    (root / "Cargo.toml").write_text(
        f'[package]\nname={json.dumps(name)}\nversion="0.1.0"\nedition="2021"\n'
    )
    (root / "src/lib.rs").write_text(source)
    (root / "src/main.rs").write_text(main)


def run_oracle(root):
    run = subprocess.run(
        ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
        cwd=root,
        capture_output=True,
        text=True,
    )
    return run


def translate(manifest, port):
    return subprocess.run(
        [*CLI, manifest, port],
        capture_output=True,
        text=True,
    )


def run_blood_test(port, test, db):
    env = {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}
    result = subprocess.run(
        ["blood", "test", "--engine", "native", "--db", db, test],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    return result


def check_port(port, db):
    env = {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}
    result = subprocess.run(
        ["blood", "check", "--json", "--all-errors", "--db", db],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    return result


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
                f'the_algorithms_rust={{ path = {json.dumps(str(CHECKOUT))} }}\n'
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
            oracle_run = run_oracle(root / "oracle")
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            oracle = [int(line) for line in oracle_run.stdout.splitlines()]
            self.assertEqual(len(oracle), len(cases))

            port = root / "port"
            translated = translate(CHECKOUT / "Cargo.toml", port)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["math__field__PrimeField_P__integer_mul"]["todo"])
            self.assertEqual(
                items["math__elliptic_curve__EllipticCurve_F__A__B__sub"]["todo"],
                "overloaded unary operation",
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
            result = run_blood_test(port, test, root / "test-db")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)

            check = check_port(port, root / "check-db")
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            payload = json.loads(check.stdout)
            self.assertTrue(payload["ok"])
            self.assertEqual(payload["diagnostics"], [])

    def test_const_generic_neg_not_once_instances_and_type_param_todo(self):
        flags_cases = [0, 1, 5, 15, 16, 127, 255]
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle_root = root / "fixture"
            oracle_root.mkdir()
            main_lines = ["fn main() {"]
            oracle_kinds = []
            for flags in flags_cases:
                for kind in ("once_not", "once_neg", "caller"):
                    oracle_kinds.append((kind, flags))
                    main_lines.append(f'    println!("{{}}", unaryfixture::{kind}({flags}u8));')
                for mask in (15, 3):
                    oracle_kinds.append((f"flip{mask}", flags))
                    main_lines.append(
                        f'    println!("{{}}", unaryfixture::flip_masked::<{mask}>(unaryfixture::Masked::<{mask}> {{ flags: {flags}u8 }}));'
                    )
                    oracle_kinds.append((f"negate{mask}", flags))
                    main_lines.append(
                        f'    println!("{{}}", unaryfixture::negate_masked::<{mask}>(unaryfixture::Masked::<{mask}> {{ flags: {flags}u8 }}));'
                    )
            main_lines.append("}")
            write_package(oracle_root, "unaryfixture", UNARY_SOURCE, "\n".join(main_lines) + "\n")
            oracle_run = run_oracle(oracle_root)
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            oracle = [int(line) for line in oracle_run.stdout.splitlines()]
            self.assertEqual(len(oracle), len(oracle_kinds))

            port = root / "port"
            translated = translate(oracle_root / "Cargo.toml", port)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"] + report["instances"]}
            for name in (
                "Masked_MASK__not", "Masked_MASK__neg", "once_not", "once_neg",
                "flip_masked", "negate_masked", "caller", "flip_masked__15",
                "negate_masked__15", "Masked_MASK__not__15", "Masked_MASK__neg__15",
            ):
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["typed_probe"]["todo"], "overloaded unary operation")

            blood = [
                "namespace baport",
                "struct Const3 {}",
                "impl BaConst_u8 for Const3 { fn value() -> u8 { 3 } }",
                'test "const generic unary impl dispatch" {',
            ]
            cursor = 0
            for flags in flags_cases:
                expectations = {}
                for kind in ("once_not", "once_neg", "caller"):
                    expectations[kind] = oracle[cursor]
                    cursor += 1
                for mask in (15, 3):
                    expectations[f"flip{mask}"] = oracle[cursor]
                    cursor += 1
                    expectations[f"negate{mask}"] = oracle[cursor]
                    cursor += 1
                blood.extend([
                    f"    assert once_not({flags}u8) == {expectations['once_not']}u64",
                    f"    assert once_neg({flags}u8) == {expectations['once_neg']}i64",
                    f"    assert caller({flags}u8) == {expectations['caller']}i32",
                    f"    assert flip_masked__15(Masked<BaConst_u8_15> {{ flags: {flags}u8 }}) == {expectations['flip15']}u8",
                    f"    assert negate_masked__15(Masked<BaConst_u8_15> {{ flags: {flags}u8 }}) == {expectations['negate15']}i16",
                    f"    {{ let x15{flags}: Masked<BaConst_u8_15> = Masked<BaConst_u8_15> {{ flags: {flags}u8 }}",
                    f"      assert flip_masked<BaConst_u8_15>(move x15{flags}) == {expectations['flip15']}u8 }}",
                    f"    {{ let y15{flags}: Masked<BaConst_u8_15> = Masked<BaConst_u8_15> {{ flags: {flags}u8 }}",
                    f"      assert negate_masked<BaConst_u8_15>(move y15{flags}) == {expectations['negate15']}i16 }}",
                    f"    {{ let x3{flags}: Masked<Const3> = Masked<Const3> {{ flags: {flags}u8 }}",
                    f"      assert flip_masked<Const3>(move x3{flags}) == {expectations['flip3']}u8 }}",
                    f"    {{ let y3{flags}: Masked<Const3> = Masked<Const3> {{ flags: {flags}u8 }}",
                    f"      assert negate_masked<Const3>(move y3{flags}) == {expectations['negate3']}i16 }}",
                ])
            self.assertEqual(cursor, len(oracle))
            blood.append("}")
            test = port / "unary_impl_test.blood"
            test.write_text("\n".join(blood) + "\n")
            result = run_blood_test(port, test, root / "unary-test-db")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout)

            check = check_port(port, root / "unary-check-db")
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            payload = json.loads(check.stdout)
            self.assertTrue(payload["ok"])
            self.assertEqual(payload["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
