import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", Path(__file__).resolve().parents[2] / "clones" / "Rust"))

SOURCE = r'''
use std::cell::Cell;

pub struct Payload(pub Vec<u8>);
pub struct CellPayload(pub Cell<u8>);
pub struct DropPayload(pub Vec<u8>);
impl Drop for DropPayload {
    fn drop(&mut self) {}
}

pub fn flatten(rows: Vec<Vec<u8>>) -> Vec<u8> {
    rows.into_iter().flat_map(|row| row.into_iter()).collect()
}
pub fn flatten_generic<T: Copy>(rows: Vec<Vec<T>>) -> Vec<T> {
    rows.into_iter().flat_map(|row| row.into_iter()).collect()
}
pub fn flatten_u8(rows: Vec<Vec<u8>>) -> Vec<u8> { flatten_generic(rows) }
pub fn flatten_payload(rows: Vec<Vec<Payload>>) -> Vec<Payload> {
    rows.into_iter().flat_map(|row| row.into_iter()).collect()
}
pub fn flatten_take(rows: Vec<Vec<u8>>) -> Vec<u8> {
    rows.into_iter().flat_map(|row| row.into_iter()).take(2).collect()
}
pub fn flatten_effect(log: &mut u64, x: u8) -> (Vec<u8>, u64) {
    *log += 1;
    let out = ({ *log += 2; vec![vec![x], vec![], vec![x + 1]] })
        .into_iter()
        .flat_map(|row| row.into_iter())
        .collect::<Vec<_>>();
    *log += 4;
    (out, *log)
}
pub fn flatten_filter(rows: Vec<Vec<u8>>) -> Vec<u8> {
    rows.into_iter().filter(|row| !row.is_empty()).flat_map(|row| row.into_iter()).collect()
}
pub fn flatten_cell(rows: Vec<Vec<CellPayload>>) -> Vec<CellPayload> {
    rows.into_iter().flat_map(|row| row.into_iter()).collect()
}
pub fn flatten_drop(rows: Vec<Vec<DropPayload>>) -> Vec<DropPayload> {
    rows.into_iter().flat_map(|row| row.into_iter()).collect()
}
pub fn flatten_shared<'a>(rows: &'a [Vec<u8>]) -> Vec<u8> {
    rows.iter().flat_map(|row| row.into_iter()).copied().collect()
}
pub fn flatten_capture(rows: Vec<Vec<u8>>, extra: u8) -> Vec<u8> {
    rows.into_iter().flat_map(|row| { let _ = extra; row.into_iter() }).collect()
}
'''

ORACLE_MAIN = r'''
fn main() {
    let flat = flatten(vec![vec![], vec![1, 2], vec![], vec![3]]);
    print!("flat"); for value in flat { print!(" {value}"); } println!();
    let generic = flatten_generic(vec![vec![4u8], vec![], vec![5, 6]]);
    print!("generic"); for value in generic { print!(" {value}"); } println!();
    let payload = flatten_payload(vec![
        vec![Payload(vec![7])],
        vec![],
        vec![Payload(vec![8]), Payload(vec![9])],
    ]);
    print!("payload"); for value in payload { print!(" {}", value.0[0]); } println!();
    let taken = flatten_take(vec![vec![1, 2, 3], vec![4]]);
    print!("take"); for value in taken { print!(" {value}"); } println!();
    let mut log = 0;
    let (effected, count) = flatten_effect(&mut log, 9);
    print!("effect"); for value in effected { print!(" {value}"); } println!(" {count}");
}
'''


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class VecRowFlatMap(unittest.TestCase):
    def translate(self, source, target):
        result = subprocess.run([*CLI, source, target], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def check_and_native(self, root, port, test):
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            ["blood", "--db", str(root / (test.stem + "-check-db")), "check", "--json", "--all-errors"],
            cwd=port,
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
        native = subprocess.run(
            ["blood", "--db", str(root / (test.stem + "-test-db")), "test", "--engine", "native", test.name],
            cwd=port,
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        output = native.stdout + native.stderr
        self.assertIn("executed=1 passed=1 failed=0", output)
        self.assertIn("refused=0", output)

    def test_owned_row_flattening_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "flat_rows.rs"
            source.write_text(SOURCE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = {}
            for row in subprocess.check_output([binary], text=True).splitlines():
                parts = row.split()
                rows[parts[0]] = parts[1:]

            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["flatten", "flatten_generic", "flatten_u8", "flatten_payload", "flatten_take", "flatten_effect"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["flatten_filter"]["todo"], "flat_map source")
            self.assertEqual(items["flatten_cell"]["todo"], "owned Vec iteration element")
            self.assertEqual(items["flatten_drop"]["todo"], "unsupported item DropPayload")
            self.assertEqual(items["flatten_shared"]["todo"], "flat_map source")
            self.assertEqual(items["flatten_capture"]["todo"], "flat_map source")

            def vec_assertions(binding, call, expected, suffix="u8"):
                lines = [f"let {binding}: Vec<{suffix}> = {call}", f"assert {binding}.len() == {len(expected)}u64"]
                lines.extend(f"assert {binding}[{at}] == {value}{suffix}" for at, value in enumerate(expected))
                return lines

            assertions = vec_assertions("plain", "flatten([[], [1u8, 2u8], [], [3u8]])", rows["flat"])
            assertions += vec_assertions("generic", "flatten_generic<u8>([[4u8], [], [5u8, 6u8]])", rows["generic"])
            assertions += vec_assertions("specialized", "flatten_generic__u8([[4u8], [], [5u8, 6u8]])", rows["generic"])
            assertions += vec_assertions("caller", "flatten_u8([[4u8], [], [5u8, 6u8]])", rows["generic"])
            payload = rows["payload"]
            assertions.extend([
                "let payloads: Vec<Payload> = flatten_payload([[Payload { field0: [7u8] }], [], [Payload { field0: [8u8] }, Payload { field0: [9u8] }]])",
                f"assert payloads.len() == {len(payload)}u64",
            ])
            assertions.extend(f"assert payloads[{at}].field0 == [{value}u8]" for at, value in enumerate(payload))
            assertions += vec_assertions("taken", "flatten_take([[1u8, 2u8, 3u8], [4u8]])", rows["take"])
            effect = rows["effect"]
            assertions.extend([
                "let effected: (Vec<u8>, u64) = flatten_effect(mut 0u64, 9u8)",
                f"assert effected.0.len() == {len(effect) - 1}u64",
            ])
            assertions.extend(f"assert effected.0[{at}] == {value}u8" for at, value in enumerate(effect[:-1]))
            assertions.append(f"assert effected.1 == {effect[-1]}u64")

            test = port / "flat_rows_test.blood"
            test.write_text("namespace baport\n\ntest \"owned row flattening\" {\n    " + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)

    def test_real_matrix_from_rows_matches_rust(self):
        real = CHECKOUT / "src/math/matrix_ops.rs"
        if not real.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rust_source = real.read_text()
            wrapper = "pub fn matrix_from_u8(v: Vec<Vec<u8>>) -> Matrix<u8> { Matrix::from(v) }\n"
            cases = [
                ("empty", []),
                ("rect", [[1, 2, 3], [4, 5, 6]]),
                ("col", [[7], [8], [9]]),
                ("single", [[42]]),
            ]
            main = wrapper + """
fn emit(name: &str, m: Matrix<u8>) {
    print!("{} {} {}", name, m.rows, m.cols);
    for value in m.data { print!(" {}", value); }
    println!();
}
fn main() {
"""
            for name, rows in cases:
                literal = "vec![" + ",".join("vec![" + ",".join(map(str, row)) + "]" for row in rows) + "]"
                main += f'    emit("{name}", matrix_from_u8({literal}));\n'
            main += "}\n"
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(rust_source + main)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = {}
            for row in subprocess.check_output([binary], text=True).splitlines():
                parts = row.split()
                rows[parts[0]] = parts[1:]

            port = root / "port"
            self.translate(CHECKOUT / "Cargo.toml", port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["math__matrix_ops__Matrix_T__from"]["todo"])

            assertions = []
            for name, matrix_rows in cases:
                literal = "[" + ", ".join("[" + ", ".join(f"{v}u8" for v in row) + "]" for row in matrix_rows) + "]"
                expected = rows[name]
                binding = f"{name}_generic"
                call = f"math__matrix_ops__Matrix_T__from<u8>({literal})"
                if not matrix_rows:
                    input_name = binding + "_input"
                    assertions.append(f"let {input_name}: Vec<Vec<u8>> = []")
                    call = f"math__matrix_ops__Matrix_T__from<u8>({input_name})"
                assertions.append(f"let {binding}: Matrix<u8> = {call}")
                assertions.append(f"assert {binding}.rows == {expected[0]}u64")
                assertions.append(f"assert {binding}.cols == {expected[1]}u64")
                values = expected[2:]
                assertions.append(f"assert {binding}.data.len() == {len(values)}u64")
                assertions.extend(f"assert {binding}.data[{at}] == {value}u8" for at, value in enumerate(values))

            test = port / "matrix_from_test.blood"
            test.write_text("namespace baport\n\ntest \"real matrix from rows\" {\n    " + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)

            # In isolation the trait's T and the caller's T can occupy the
            # same binder index. From<T> must still take T, not Self.
            isolated = root / "matrix.rs"
            isolated.write_text(rust_source + """
pub fn via<T: MatrixElement>(v: Vec<Vec<T>>) -> Matrix<T> { Matrix::from(v) }
pub fn via_u8(v: Vec<Vec<u8>>) -> Matrix<u8> { via(v) }
""" + wrapper)
            module = root / "module"
            self.translate(isolated, module)
            checks = []
            for index, function in enumerate([
                "Matrix_T__from<u8>", "Matrix_T__from__u8", "via<u8>",
                "via__u8", "via_u8", "matrix_from_u8",
            ]):
                binding = f"result{index}"
                checks.append(f"let {binding}: Matrix<u8> = {function}([[7u8], [8u8], [9u8]])")
                checks.append(f"assert {binding}.rows == {rows['col'][0]}u64")
                checks.append(f"assert {binding}.cols == {rows['col'][1]}u64")
                data = ", ".join(f"{value}u8" for value in rows["col"][2:])
                checks.append(f"assert {binding}.data == [{data}]")
            isolated_test = module / "isolated_test.blood"
            isolated_test.write_text(
                'namespace baport\n\ntest "isolated matrix conversion" {\n    '
                + "\n    ".join(checks) + "\n}\n"
            )
            self.check_and_native(root, module, isolated_test)


if __name__ == "__main__":
    unittest.main()
