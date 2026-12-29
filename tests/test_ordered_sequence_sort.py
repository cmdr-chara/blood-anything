import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "/tmp/ba-clones/Rust"))

SOURCE = r'''
pub fn sort_pairs(values: &mut [(u8, u64)]) { values.sort() }
pub fn sort_nested(values: &mut [(u8, (u8, u64))]) { values.sort() }
pub fn sort_wide_tuple(values: &mut [(u128, u8)]) { values.sort() }
pub struct Reverse(pub u8);
impl PartialEq for Reverse { fn eq(&self, other: &Self) -> bool { self.0 == other.0 } }
impl Eq for Reverse {}
impl PartialOrd for Reverse { fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> { Some(self.cmp(other)) } }
impl Ord for Reverse { fn cmp(&self, other: &Self) -> std::cmp::Ordering { other.0.cmp(&self.0) } }
pub fn sort_reverse_manual(values: &mut [Reverse]) { values.sort() }
'''

ORACLE_MAIN = r'''
fn main() {
    let mut pairs = [(2u8, 1u64), (1, 9), (2, 0), (0, 5), (1, 9)];
    sort_pairs(&mut pairs);
    print!("pairs");
    for (a, b) in pairs { print!(" {a}:{b}"); }
    println!();
    let mut nested = [(2u8, (1u8, 1u64)), (2, (0, 9)), (1, (9, 0)), (2, (1, 0))];
    sort_nested(&mut nested);
    print!("nested");
    for (a, (b, c)) in nested { print!(" {a}:{b}:{c}"); }
    println!();
}
'''

WAVE_CASES = [
    [3],
    [10, 90, 49, 2, 1, 5, 23],
    [1, 3, 4, 2, 7, 8],
    [3, 3, 3, 3],
    [9, 4, 6, 8, 14, 3],
    [5, 10, 15, 20, 25],
]


def i32_list(values):
    return "[" + ", ".join(f"{value}i32" for value in values) + "]"


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class OrderedSequenceSort(unittest.TestCase):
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

    def test_tuple_sequence_sort_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "ordered_sort.rs"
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
                rows[row.split()[0]] = row.split()[1:]

            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["sort_pairs"]["todo"])
            self.assertIsNone(items["sort_nested"]["todo"])
            self.assertEqual(items["sort_wide_tuple"]["todo"], "sort of a non-scalar element")
            self.assertEqual(items["sort_reverse_manual"]["todo"], "sort of a non-scalar element")

            pair_literal = "[(2u8, 1u64), (1u8, 9u64), (2u8, 0u64), (0u8, 5u64), (1u8, 9u64)]"
            expected_pairs = "[" + ", ".join(
                f"({a}u8, {b}u64)" for a, b in (part.split(":") for part in rows["pairs"])
            ) + "]"
            nested_literal = "[(2u8, (1u8, 1u64)), (2u8, (0u8, 9u64)), (1u8, (9u8, 0u64)), (2u8, (1u8, 0u64))]"
            expected_nested = "[" + ", ".join(
                f"({a}u8, ({b}u8, {c}u64))" for a, b, c in (part.split(":") for part in rows["nested"])
            ) + "]"
            test = port / "ordered_sort_test.blood"
            test.write_text(
                "namespace baport\n\ntest \"ordered sequence sort\" {\n"
                f"    let pairs = {pair_literal}\n"
                "    sort_pairs(mut pairs)\n"
                f"    assert pairs == {expected_pairs}\n"
                f"    let nested = {nested_literal}\n"
                "    sort_nested(mut nested)\n"
                f"    assert nested == {expected_nested}\n"
                "}\n"
            )
            self.check_and_native(root, port, test)

    def test_real_wave_sort_matches_rust(self):
        real = CHECKOUT / "src/sorting/wave_sort.rs"
        if not real.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rust_source = real.read_text()
            emitter = "\nfn main() {\n"
            for index, case in enumerate(WAVE_CASES):
                emitter += f"    let mut case{index}: [i32; {len(case)}] = {case!r};\n".replace("'", "")
                emitter += f"    wave_sort(&mut case{index});\n    print!(\"case{index}\");\n    for x in case{index} {{ print!(\" {{x}}\"); }}\n    println!();\n"
            emitter += "}\n"
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(rust_source + emitter)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = {}
            for row in subprocess.check_output([binary], text=True).splitlines():
                rows[row.split()[0]] = [int(x) for x in row.split()[1:]]

            source = root / "wave_sort.rs"
            source.write_text(rust_source)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(len(report["functions"]), 1)
            self.assertIsNone(report["functions"][0]["todo"])

            assertions = []
            for index, case in enumerate(WAVE_CASES):
                assertions.extend([
                    f"let case{index}: Vec<i32> = {i32_list(case)}",
                    f"wave_sort<i32>(mut case{index})",
                    f"assert case{index} == {i32_list(rows[f'case{index}'])}",
                ])
            test = port / "wave_test.blood"
            test.write_text("namespace baport\n\ntest \"real wave sort\" {\n    " + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)


    def test_real_tree_sort_matches_rust(self):
        real = CHECKOUT / "src/sorting/tree_sort.rs"
        if not real.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        cases = [
            [],
            [1],
            [5, 4, 3, 2, 1],
            [3, -7, 0, -2, 2, 3, -7],
            [9, 6, 10, 11, 2, 19],
            [2147483647, -2147483648, 0, -1, 1],
        ]
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rust_source = real.read_text().split("#[cfg(test)]", 1)[0]
            emitter = "\nfn main() {\n"
            for index, case in enumerate(cases):
                emitter += f"    let mut case{index}: Vec<i32> = vec!{case!r};\n".replace("'", "")
                emitter += f"    tree_sort(&mut case{index});\n    print!(\"case{index}\");\n    for x in case{index} {{ print!(\" {{x}}\"); }}\n    println!();\n"
            emitter += "}\n"
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(rust_source + emitter)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = {}
            for row in subprocess.check_output([binary], text=True).splitlines():
                rows[row.split()[0]] = [int(x) for x in row.split()[1:]]

            source = root / "tree_sort.rs"
            source.write_text(rust_source)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["tree_sort"]["todo"])
            self.assertIsNone(items["BinarySearchTree::<T>::insert_recursive"]["todo"])

            assertions = []
            for index, case in enumerate(cases):
                assertions.extend([
                    f"let case{index}: Vec<i32> = {i32_list(case)}",
                    f"tree_sort<i32>(mut case{index})",
                    f"assert case{index} == {i32_list(rows[f'case{index}'])}",
                ])
            test = port / "tree_sort_test.blood"
            test.write_text("namespace baport\n\ntest \"real tree sort rows\" {\n    " + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)


if __name__ == "__main__":
    unittest.main()
