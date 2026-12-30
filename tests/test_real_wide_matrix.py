import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", Path(__file__).resolve().parents[2] / "clones" / "Rust"))
MATRIX_SOURCE = CHECKOUT / "src/math/matrix_ops.rs"
MASK = (1 << 64) - 1

REAL_SOURCE = r'''
#[path=''' + json.dumps(str(MATRIX_SOURCE)) + r''']
mod matrix_ops_impl;
pub use matrix_ops_impl::Matrix;
use std::ops::{Add, AddAssign, Mul, Sub};

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct Local(pub u8);
impl From<u8> for Local { fn from(x: u8) -> Self { Local(x) } }
impl Add for Local { type Output = Local; fn add(self, rhs: Local) -> Local { Local(self.0.wrapping_add(rhs.0)) } }
impl Sub for Local { type Output = Local; fn sub(self, rhs: Local) -> Local { Local(self.0.wrapping_sub(rhs.0)) } }
impl Mul for Local { type Output = Local; fn mul(self, rhs: Local) -> Local { Local(self.0.wrapping_mul(rhs.0)) } }
impl AddAssign for Local { fn add_assign(&mut self, rhs: Local) { self.0 = self.0.wrapping_add(rhs.0) } }
impl matrix_ops_impl::MatrixElement for Local {}
impl Mul<&Matrix<Local>> for Local {
    type Output = Matrix<Local>;
    fn mul(self, rhs: &Matrix<Local>) -> Matrix<Local> { rhs * self }
}

pub fn scalar_i128(x: i128, m: &Matrix<i128>) -> Matrix<i128> { x * m }
pub fn scalar_u128(x: u128, m: &Matrix<u128>) -> Matrix<u128> { x * m }
pub fn scalar_u8(x: u8, m: &Matrix<u8>) -> Matrix<u8> { x * m }
pub fn scalar_local(x: Local, m: &Matrix<Local>) -> Matrix<Local> { x * m }
'''


def pair(value):
    value %= 1 << 128
    return f"({value & MASK}u64, {value >> 64}u64)"


def wide_matrix(values, rows, cols):
    data = ", ".join(pair(value) for value in values)
    return f"Matrix<(u64, u64)> {{ data: [{data}], rows: {rows}, cols: {cols} }}"


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
@unittest.skipUnless(MATRIX_SOURCE.is_file(), "requires the Rust checkout")
class RealWideMatrix(unittest.TestCase):
    def test_wide_scalar_multiplication_instances_and_generic_caller(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "matrix_fixture.rs"
            fixture.write_text(REAL_SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, fixture, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for name in [
                "matrix_ops_impl::<impl std::ops::Mul<&matrix_ops_impl::Matrix<i128>> for i128>::mul",
                "matrix_ops_impl::<impl std::ops::Mul<&matrix_ops_impl::Matrix<u128>> for u128>::mul",
                "<&matrix_ops_impl::Matrix<T> as std::ops::Mul<T>>::mul",
                "scalar_i128",
                "scalar_u128",
                "scalar_local",
            ]:
                self.assertIsNone(functions[name]["todo"], name)
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIsNone(instances["_matrix_ops_impl__Matrix_T__mul_2__i128"]["todo"])
            self.assertIsNone(instances["_matrix_ops_impl__Matrix_T__mul_2__u128"]["todo"])
            self.assertIsNone(instances["_matrix_ops_impl__Matrix_T__mul_2__Local"]["todo"])

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check.db"), "check", "--json", "--all-errors"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

            oracle = root / "oracle.rs"
            oracle.write_text(REAL_SOURCE + r'''
fn main() {
    let mi = Matrix::new(vec![0i128, 1, -1, (1i128 << 70) + 12345], 2, 2);
    println!("{}", 3i128 * &mi == Matrix::new(vec![0i128, 3, -3, 3541774862152233947307i128], 2, 2));
    println!("{}", -3i128 * &mi == Matrix::new(vec![0i128, -3, 3, -3541774862152233947307i128], 2, 2));
    let smalli = Matrix::new(vec![2i128, -2, 5, -7], 2, 2);
    println!("{}", ((1i128 << 60) + 7) * &smalli == Matrix::new(vec![
        2305843009213693966i128,
        -2305843009213693966i128,
        5764607523034234915i128,
        -8070450532247928881i128,
    ], 2, 2));
    let mu = Matrix::new(vec![0u128, 1, 9, (1u128 << 70) + 12345], 2, 2);
    println!("{}", 3u128 * &mu == Matrix::new(vec![0u128, 3, 27, 3541774862152233947307u128], 2, 2));
    let edge = Matrix::new(vec![u64::MAX as u128], 1, 1);
    println!("{}", (u64::MAX as u128) * &edge == Matrix::new(vec![1u128 + ((u128::from(u64::MAX) - 1) << 64)], 1, 1));
    let local = Matrix::new(vec![Local(2), Local(3)], 1, 2);
    println!("{}", scalar_local(Local(3), &local) == Matrix::new(vec![Local(6), Local(9)], 1, 2));
}
''')
            binary = root / "oracle-bin"
            build = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-C", "overflow-checks=on", "-o", binary],
                capture_output=True, text=True,
            )
            self.assertEqual(build.returncode, 0, build.stderr)
            rust = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(rust.returncode, 0, rust.stderr)
            self.assertEqual(rust.stdout.splitlines(), ["true"] * 6)

            mi = wide_matrix([0, 1, -1, (1 << 70) + 12345], 2, 2)
            smalli = wide_matrix([2, -2, 5, -7], 2, 2)
            mu = wide_matrix([0, 1, 9, (1 << 70) + 12345], 2, 2)
            smallu = wide_matrix([2, 3, 5, 7], 2, 2)
            cases = [
                ("i3", f"i128_mul((3u64, 0u64), {mi})", [0, 3, -3, 3541774862152233947307]),
                ("in3", f"i128_mul({pair(-3)}, {mi})", [0, -3, 3, -3541774862152233947307]),
                ("ibig", f"i128_mul({pair((1 << 60) + 7)}, {smalli})", [
                    2305843009213693966,
                    -2305843009213693966,
                    5764607523034234915,
                    -8070450532247928881,
                ]),
                ("u3", f"u128_mul((3u64, 0u64), {mu})", [0, 3, 27, 3541774862152233947307]),
                ("ubig", f"u128_mul({pair((1 << 60) + 7)}, {smallu})", [
                    2305843009213693966,
                    3458764513820540949,
                    5764607523034234915,
                    8070450532247928881,
                ]),
            ]
            lines = [
                "namespace baport",
                "",
                "impl BaTrait_std_marker_Copy for Local {",
                "    fn copy_value(value: Self) -> Self { value }",
                "}",
                "impl BaTrait_std_clone_Clone for Local {",
                "    fn clone_op(arg0: Self) -> Self { arg0 }",
                "}",
                "impl BaTrait_std_convert_From<u8> for Local {",
                "    fn from_T(move arg0: u8) -> Self { Local { field0: arg0 } }",
                "}",
                "impl BaTrait_std_ops_Mul<Local> for Local {",
                "    fn mul(move arg0: Self, move arg1: Self) -> Self { Local { field0: arg0.field0.wrapping_mul(arg1.field0) } }",
                "}",
                "",
                'test "real wide matrix scalar multiplication" {',
            ]
            for name, call, values in cases:
                lines.append(f"    let {name} = {call}")
                for index, value in enumerate(values):
                    lines.append(f"    assert {name}.data[{index}] == {pair(value)}")
            lines.extend([
                "    let edge: Matrix<(u64, u64)> = Matrix<(u64, u64)> { data: [(18446744073709551615u64, 0u64)], rows: 1, cols: 1 }",
                "    let edge_out = u128_mul((18446744073709551615u64, 0u64), edge)",
                "    assert edge_out.data[0] == (1u64, 18446744073709551614u64)",
                "    let inst_in: Matrix<(u64, u64)> = Matrix<(u64, u64)> { data: [(2u64, 0u64), (3u64, 0u64)], rows: 1, cols: 2 }",
                "    let inst = _matrix_ops_impl__Matrix_T__mul_2__i128(inst_in, (5u64, 0u64))",
                "    assert inst.data[0] == (10u64, 0u64)",
                "    assert inst.data[1] == (15u64, 0u64)",
                "    let caller_in: Matrix<(u64, u64)> = Matrix<(u64, u64)> { data: [(2u64, 0u64), (3u64, 0u64)], rows: 1, cols: 2 }",
                "    let caller = scalar_i128((5u64, 0u64), caller_in)",
                "    assert caller.data[0] == (10u64, 0u64)",
                "    assert caller.data[1] == (15u64, 0u64)",
                "    let gm: Matrix<Local> = Matrix<Local> { data: [Local { field0: 2u8 }, Local { field0: 3u8 }], rows: 1, cols: 2 }",
                "    let generic = _matrix_ops_impl__Matrix_T__mul_2<Local>(gm, Local { field0: 3u8 })",
                "    assert generic.data[0].field0 == 6u8",
                "    assert generic.data[1].field0 == 9u8",
                "    let sm: Matrix<Local> = Matrix<Local> { data: [Local { field0: 2u8 }, Local { field0: 3u8 }], rows: 1, cols: 2 }",
                "    let specialized = _matrix_ops_impl__Matrix_T__mul_2__Local(sm, Local { field0: 3u8 })",
                "    assert specialized.data[0].field0 == 6u8",
                "    let cm: Matrix<Local> = Matrix<Local> { data: [Local { field0: 2u8 }, Local { field0: 3u8 }], rows: 1, cols: 2 }",
                "    let local_caller = scalar_local(Local { field0: 3u8 }, cm)",
                "    assert local_caller.data[1].field0 == 9u8",
                "}",
            ])
            test = port / "wide_matrix_test.blood"
            test.write_text("\n".join(lines) + "\n")
            native = subprocess.run(
                ["blood", "--db", str(root / "test.db"), "test", "--engine", "native", test.name],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1", native.stdout)
            self.assertIn("refused=0", native.stdout)

    def test_non_primitive_wide_output_operator_stays_conservative(self):
        source = """
use std::ops::Mul;
#[derive(Copy, Clone)]
pub struct WideOut;
impl Mul<WideOut> for WideOut {
    type Output = i128;
    fn mul(self, _rhs: WideOut) -> i128 { 1 }
}
pub fn custom_wide_output(x: WideOut) -> i128 { x * x }
"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "negative.rs"
            fixture.write_text(source)
            port = root / "port"
            translated = subprocess.run([*CLI, fixture, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(functions["custom_wide_output"]["todo"], "unsupported 128-bit expression")


if __name__ == "__main__":
    unittest.main()
