import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

SOURCE = r'''
pub fn tuple_search<T: Ord + Copy>(xs: &[(T, u64)], x: T) -> Result<usize, usize> {
    xs.binary_search(&(x, 0))
}
pub fn nested_tuple_search(xs: &[(u8, (u64, u8))], x: u8, y: u64) -> Result<usize, usize> {
    xs.binary_search(&(x, (y, 0)))
}
pub fn tuple_caller(xs: &[(u8, u64)], x: u8) -> Result<usize, usize> { tuple_search(xs, x) }

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key(pub u8);
pub fn struct_tuple_search(xs: &[(Key, u64)], x: Key) -> Result<usize, usize> {
    xs.binary_search(&(x, 0))
}
'''

ORACLE_MAIN = r'''
fn emit(name: &str, value: Result<usize, usize>) {
    match value {
        Ok(index) => println!("{name} ok {index}"),
        Err(index) => println!("{name} err {index}"),
    }
}
fn main() {
    let tuples = [(1u8, 0u64), (1, 2), (2, 0), (3, 0)];
    for x in [0u8, 1, 2, 4] { emit(&format!("tuple{x}"), tuple_search(&tuples, x)); }
    let nested = [(1u8, (0u64, 0u8)), (1, (2, 0)), (2, (0, 0))];
    for (x, y) in [(1u8, 0u64), (1, 1), (1, 2), (2, 0)] {
        emit(&format!("nested{x}-{y}"), nested_tuple_search(&nested, x, y));
    }
}
'''


def result_assert(call, row):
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
class TupleOrder(unittest.TestCase):
    def test_tuple_binary_search_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "tuple_order.rs"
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
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["tuple_search", "nested_tuple_search", "tuple_caller"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["struct_tuple_search"]["todo"], "binary search element")

            tuples = "[(1u8, 0u64), (1u8, 2u64), (2u8, 0u64), (3u8, 0u64)]"
            assertions = []
            for x in [0, 1, 2, 4]:
                row = rows[f"tuple{x}"]
                assertions.append(result_assert(f"tuple_search<u8>({tuples}, {x}u8)", row))
                assertions.append(result_assert(f"tuple_search__u8({tuples}, {x}u8)", row))
                assertions.append(result_assert(f"tuple_caller({tuples}, {x}u8)", row))
            nested = "[(1u8, (0u64, 0u8)), (1u8, (2u64, 0u8)), (2u8, (0u64, 0u8))]"
            for x, y in [(1, 0), (1, 1), (1, 2), (2, 0)]:
                assertions.append(result_assert(
                    f"nested_tuple_search({nested}, {x}u8, {y}u64)",
                    rows[f"nested{x}-{y}"],
                ))

            test = port / "tuple_order_test.blood"
            test.write_text(
                "namespace baport\n\ntest \"tuple order\" {\n    "
                + "\n    ".join(assertions)
                + "\n}\n"
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", test.name],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            output = native.stdout + native.stderr
            self.assertIn("executed=1 passed=1 failed=0", output)
            self.assertIn("refused=0", output)


if __name__ == "__main__":
    unittest.main()
