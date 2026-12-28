import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "/tmp/ba-clones/Rust"))
REAL_SOURCE = CHECKOUT / "src/machine_learning/principal_component_analysis.rs"

GENERIC = r'''
pub fn clone_grow(mut dest: Vec<f64>, source: Vec<f64>) -> Vec<f64> {
    dest.clone_from(&source);
    dest
}
pub fn clone_shrink(mut dest: Vec<u64>, source: Vec<u64>) -> Vec<u64> {
    dest.clone_from(&source);
    dest
}
pub fn clone_empty(mut dest: Vec<f64>) -> Vec<f64> {
    let source = Vec::new();
    dest.clone_from(&source);
    dest
}
pub struct Rows { pub rows: Vec<Vec<u64>>, pub log: Vec<u8> }
pub fn clone_row_effect(mut rows: Rows, source: Vec<u64>) -> Rows {
    rows.rows[{
        rows.log.push(1);
        0usize
    }].clone_from(&{
        rows.log.push(2);
        source
    });
    rows.log.push(3);
    rows
}
#[derive(Copy)]
pub struct Custom(pub u64);
impl Clone for Custom {
    fn clone(&self) -> Self { Custom(self.0 + 1) }
}
pub fn clone_custom(mut dest: Vec<Custom>, source: Vec<Custom>) -> Vec<Custom> {
    dest.clone_from(&source);
    dest
}
'''

GENERIC_ORACLE = GENERIC + r'''
fn main() {
    for value in clone_grow(vec![1.5], vec![2.5, -0.0, 64.125]) {
        println!("grow:{}", value.to_bits());
    }
    println!("shrink:{:?}", clone_shrink(vec![9, 8, 7], vec![4, 5]));
    println!("empty:{}", clone_empty(vec![1.0, 2.0]).len());
    let rows = Rows { rows: vec![vec![9, 8], vec![7]], log: vec![0] };
    let out = clone_row_effect(rows, vec![4, 5, 6]);
    println!("effect:{:?}:{:?}:{:?}", out.rows[0], out.rows[1], out.log);
}
'''


def compile_rows(root, source, name="oracle"):
    oracle = root / f"{name}.rs"
    oracle.write_text(source)
    binary = root / name
    built = subprocess.run(
        ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle, "-O", "-o", binary],
        capture_output=True,
        text=True,
    )
    assert built.returncode == 0, built.stdout + built.stderr
    rows = {}
    for line in subprocess.check_output([binary], text=True).splitlines():
        key, value = line.split(":", 1)
        rows.setdefault(key, []).append(value)
    return rows


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class VecCloneFrom(unittest.TestCase):
    def translate(self, source, port):
        result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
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

    def test_trivial_vec_clone_from_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = compile_rows(root, GENERIC_ORACLE)
            source = root / "input.rs"
            source.write_text(GENERIC)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["clone_grow", "clone_shrink", "clone_empty", "clone_row_effect"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["clone_custom"]["todo"], "vector clone_from requires trivial data")

            grow = rows["grow"]
            shrink = [int(value) for value in rows["shrink"][0].strip("[]").split(", ")]
            effect_parts = rows["effect"][0].split(":")
            effect_first = [int(value) for value in effect_parts[0].strip("[]").split(", ")]
            effect_second = [int(effect_parts[1].strip("[]"))]
            effect_log = [int(value) for value in effect_parts[2].strip("[]").split(", ")]
            def u64s(values):
                return "[" + ", ".join(f"{value}u64" for value in values) + "]"
            assertions = [
                "let grown = clone_grow([1.5f64], [2.5f64, -0.0f64, 64.125f64])",
                f"assert grown.len() == {len(grow)}u64",
                *[f"assert grown[{index}].to_bits() == {bits}u64" for index, bits in enumerate(grow)],
                f"assert clone_shrink([9u64, 8u64, 7u64], [4u64, 5u64]) == {u64s(shrink)}",
                f"assert clone_empty([1.0f64, 2.0f64]).len() == {rows['empty'][0]}u64",
                "let edited = clone_row_effect(Rows { rows: [[9u64, 8u64], [7u64]], log: [0u8] }, [4u64, 5u64, 6u64])",
                f"assert edited.rows[0] == {u64s(effect_first)}",
                f"assert edited.rows[1] == {u64s(effect_second)}",
                "assert edited.log == [" + ", ".join(f"{value}u8" for value in effect_log) + "]",
            ]
            test = port / "clone_from_test.blood"
            test.write_text("namespace baport\n\ntest \"vec clone from\" {\n    " + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)

    @unittest.skipUnless(REAL_SOURCE.is_file(), "requires the TheAlgorithms checkout")
    def test_real_pca_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            real = REAL_SOURCE.read_text()
            oracle = real + r'''
fn print_power(name: &str, matrix: &[f64], n: usize) {
    let (value, vector) = power_iteration(matrix, n, 1000, 1e-10);
    print!("{name}:v{}", value.to_bits());
    for x in vector { print!(":x{}", x.to_bits()); }
    println!();
}
fn print_pca(name: &str, data: Vec<Vec<f64>>, components: usize) {
    print!("{name}");
    match principal_component_analysis(data, components) {
        None => println!(":none"),
        Some(rows) => {
            print!(":r{}", rows.len());
            for row in rows {
                print!(":c{}", row.len());
                for x in row { print!(":x{}", x.to_bits()); }
            }
            println!();
        }
    }
}
fn main() {
    print_power("power4", &[4.0, 1.0, 1.0, 3.0], 2);
    print_power("powerdiag", &[2.0, 0.0, 0.0, 1.0], 2);
    print_pca("simple", vec![vec![1.0,2.0],vec![2.0,3.0],vec![3.0,4.0],vec![4.0,5.0],vec![5.0,6.0]], 1);
    print_pca("variance", vec![vec![2.5,2.4],vec![0.5,0.7],vec![2.2,2.9],vec![1.9,2.2],vec![3.1,3.0],vec![2.3,2.7],vec![2.0,1.6],vec![1.0,1.1],vec![1.5,1.6],vec![1.1,0.9]], 1);
    print_pca("empty", vec![], 2);
    print_pca("zero", vec![vec![1.0,2.0],vec![2.0,3.0]], 0);
}
'''
            rows = compile_rows(root, oracle)
            port = root / "port"
            self.translate(REAL_SOURCE, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in [
                "compute_means",
                "center_data",
                "compute_covariance_matrix",
                "power_iteration",
                "deflate_matrix",
                "principal_component_analysis",
            ]:
                self.assertIsNone(items[name]["todo"], name)

            def power_input(matrix):
                return "[" + ", ".join(f"{value}.0f64" for value in matrix) + "]"
            assertions = []
            for name, matrix in [("power4", [4, 1, 1, 3]), ("powerdiag", [2, 0, 0, 1])]:
                pieces = rows[name][0].split(":")
                value = pieces[0][1:]
                vector = [piece[1:] for piece in pieces[1:]]
                assertions.append(f"let {name} = power_iteration({power_input(matrix)}, 2u64, 1000u64, 0.0000000001f64)")
                assertions.append(f"assert {name}.0.to_bits() == {value}u64")
                assertions.extend(f"assert {name}.1[{index}].to_bits() == {bits}u64" for index, bits in enumerate(vector))

            def blood_matrix(data):
                return "[" + ", ".join("[" + ", ".join(f"{value}f64" for value in row) + "]" for row in data) + "]"
            simple = [[1.0,2.0],[2.0,3.0],[3.0,4.0],[4.0,5.0],[5.0,6.0]]
            variance = [[2.5,2.4],[0.5,0.7],[2.2,2.9],[1.9,2.2],[3.1,3.0],[2.3,2.7],[2.0,1.6],[1.0,1.1],[1.5,1.6],[1.1,0.9]]
            for name, data in [("simple", simple), ("variance", variance)]:
                encoded = rows[name][0]
                self.assertNotEqual(encoded, "none")
                pieces = encoded.split(":")
                row_count = int(pieces[0][1:])
                bit_rows = []
                for piece in pieces[1:]:
                    if piece.startswith("c"):
                        bit_rows.append([])
                    else:
                        bit_rows[-1].append(piece[1:])
                assertions.append(f"match principal_component_analysis({blood_matrix(data)}, 1u64) {{ .Some(rows_{name}) => {{")
                assertions.append(f"    assert rows_{name}.len() == {row_count}u64")
                for row_index, bit_row in enumerate(bit_rows):
                    assertions.append(f"    assert rows_{name}[{row_index}].len() == {len(bit_row)}u64")
                    for column_index, bits in enumerate(bit_row):
                        assertions.append(f"    assert rows_{name}[{row_index}][{column_index}].to_bits() == {bits}u64")
                assertions.append("}, .None => assert false }")
            assertions.append("assert principal_component_analysis([], 2u64) == Option<Vec<Vec<f64>>>.None")
            assertions.append("assert principal_component_analysis([[1.0f64, 2.0f64], [2.0f64, 3.0f64]], 0u64) == Option<Vec<Vec<f64>>>.None")
            test = port / "pca_test.blood"
            test.write_text("namespace baport\n\ntest \"real pca\" {\n    " + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)


if __name__ == "__main__":
    unittest.main()
