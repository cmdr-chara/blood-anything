import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", Path(__file__).resolve().parents[2] / "clones" / "Rust"))

SOURCE = r'''
pub struct V(pub u8);

pub fn consume_reverse<T>(v: Vec<T>) -> Vec<T> { v.into_iter().rev().collect() }
pub fn consume_reverse_local<T>(x: T) -> Vec<T> {
    let mut out = Vec::new();
    out.push(x);
    out.into_iter().rev().collect()
}
pub fn reverse_u8(v: Vec<u8>) -> Vec<u8> { consume_reverse(v) }
pub fn reverse_effect(log: &mut u64, x: u8) -> (Vec<u8>, u64) {
    *log += 1;
    let out = ({ *log += 2; vec![x, x + 1] }).into_iter().rev().collect::<Vec<_>>();
    *log += 4;
    (out, *log)
}

pub fn tuple_search<T: Ord + Copy>(xs: &[(T, u64)], x: T) -> Result<usize, usize> {
    xs.binary_search(&(x, 0))
}
pub fn tuple_caller(xs: &[(u8, u64)], x: u8) -> Result<usize, usize> { tuple_search(xs, x) }

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key(pub u8);
pub fn struct_tuple_search(xs: &[(Key, u64)], x: Key) -> Result<usize, usize> {
    xs.binary_search(&(x, 0))
}
'''

ORACLE_MAIN = r'''
fn emit_result(name: &str, value: Result<usize, usize>) {
    match value {
        Ok(index) => println!("{name} ok {index}"),
        Err(index) => println!("{name} err {index}"),
    }
}
fn main() {
    let tuples = [(1u8, 0u64), (1, 2), (2, 0), (3, 0)];
    for x in [0u8, 1, 2, 4] {
        emit_result(&format!("tuple{x}"), tuple_search(&tuples, x));
    }
    println!("reverse {} {} {}", reverse_u8(vec![1, 2, 3])[0], reverse_u8(vec![1, 2, 3])[1], reverse_u8(vec![1, 2, 3])[2]);
    let mut log = 0;
    let (out, count) = reverse_effect(&mut log, 7);
    println!("effect {} {} {}", out[0], out[1], count);
}
'''


def blood_result_assert(call, row):
    kind, index = row
    if kind == "ok":
        return f"assert {call}? == {index}u64"
    return (
        "match (try " + call + ") {\n"
        "        .Ok(_) => assert false,\n"
        f"        .Err(e) => assert e.value == {index}u64,\n"
        "    }"
    )


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class OwnedReverseTupleOrder(unittest.TestCase):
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

    def test_owned_reverse_and_tuple_order_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "owned_reverse.rs"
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
            for name in [
                "consume_reverse",
                "consume_reverse_local",
                "reverse_u8",
                "reverse_effect",
                "tuple_search",
                "tuple_caller",
            ]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["struct_tuple_search"]["todo"], "binary search element")

            tuples = "[(1u8, 0u64), (1u8, 2u64), (2u8, 0u64), (3u8, 0u64)]"
            assertions = []
            for x in [0, 1, 2, 4]:
                row = rows[f"tuple{x}"]
                assertions.append(blood_result_assert(f"tuple_search<u8>({tuples}, {x}u8)", row))
                assertions.append(blood_result_assert(f"tuple_search__u8({tuples}, {x}u8)", row))
                assertions.append(blood_result_assert(f"tuple_caller({tuples}, {x}u8)", row))

            expected_reverse = rows["reverse"]
            assertions.extend([
                "let reversed: Vec<u8> = consume_reverse<u8>([1u8, 2u8, 3u8])",
                f"assert reversed[0] == {expected_reverse[0]}u8",
                f"assert reversed[1] == {expected_reverse[1]}u8",
                f"assert reversed[2] == {expected_reverse[2]}u8",
                "let specialized: Vec<u8> = consume_reverse__u8([1u8, 2u8, 3u8])",
                "assert specialized == reversed",
                "assert reverse_u8([1u8, 2u8, 3u8]) == reversed",
                "let affine: Vec<V> = consume_reverse<V>([V { field0: 1u8 }, V { field0: 2u8 }, V { field0: 3u8 }])",
                "assert affine[0].field0 == 3u8",
                "assert affine[1].field0 == 2u8",
                "assert affine[2].field0 == 1u8",
                "assert consume_reverse_local<V>(V { field0: 9u8 })[0].field0 == 9u8",
            ])
            effect = rows["effect"]
            assertions.extend([
                "let effected: (Vec<u8>, u64) = reverse_effect(mut 0u64, 7u8)",
                f"assert effected.0[0] == {effect[0]}u8",
                f"assert effected.0[1] == {effect[1]}u8",
                f"assert effected.1 == {effect[2]}u64",
            ])

            test = port / "owned_reverse_test.blood"
            test.write_text("namespace baport\n\ntest \"owned reverse and tuple order\" {\n    " + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)

    def test_real_longest_increasing_subsequence_matches_rust(self):
        real = CHECKOUT / "src/dynamic_programming/longest_increasing_subsequence.rs"
        if not real.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rust_source = real.read_text()
            cases = [
                [],
                [7],
                [10, 9, 2, 5, 3, 7, 101, 18],
                [0, 1, 0, 3, 2, 3],
                [7, 7, 7, 7, 7],
                [255, 0, 2, 1, 3, 3, 4],
            ]
            main = """
fn main() {
    let cases: Vec<Vec<u8>> = vec![
""" + "".join(f"        vec!{case!r},\n".replace("'", "") for case in cases) + """    ];
    for (index, case) in cases.iter().enumerate() {
        let out = longest_increasing_subsequence(case);
        print!("case{index}");
        for value in out { print!(" {value}"); }
        println!();
    }
}
"""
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

            source = root / "lis.rs"
            source.write_text(rust_source)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            item = report["functions"][0]
            self.assertIsNone(item["todo"])

            assertions = []
            for index, case in enumerate(cases):
                values = "[" + ", ".join(f"{v}u8" for v in case) + "]"
                assertions.append(f"let out{index}: Vec<u8> = longest_increasing_subsequence<u8>({values})")
                expected = rows[f"case{index}"]
                assertions.append(f"assert out{index}.len() == {len(expected)}u64")
                for at, value in enumerate(expected):
                    assertions.append(f"assert out{index}[{at}] == {value}u8")
            test = port / "lis_test.blood"
            test.write_text("namespace baport\n\ntest \"real longest increasing subsequence\" {\n    " + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)


if __name__ == "__main__":
    unittest.main()
