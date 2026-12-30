import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "/tmp/ba-clones/Rust"))

BORROWED = r'''
pub fn borrowed<T: Eq>(left: Option<&T>, right: Option<&T>) -> bool {
    left == right
}
pub fn caller(x: &u8, y: &u8) -> bool { borrowed(Some(x), Some(y)) }
#[derive(Copy, Clone)]
pub struct Key(pub u8);
impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool { self.0 % 2 == other.0 % 2 }
}
impl Eq for Key {}
pub fn key_caller(x: &Key, y: &Key) -> bool { borrowed(Some(x), Some(y)) }
pub fn same_option_mut<T: Eq>(left: Option<&mut T>, right: Option<&mut T>) -> bool {
    left == right
}
'''

BORROWED_ORACLE = r'''
fn main() {
    let one = 1u8;
    let another_one = 1u8;
    let two = 2u8;
    assert!(borrowed(Some(&one), Some(&another_one)));
    assert!(!borrowed(Some(&one), Some(&two)));
    assert!(borrowed::<u8>(None, None));
    assert!(!borrowed::<u8>(None, Some(&one)));
    assert!(caller(&one, &another_one));
    assert!(!caller(&one, &two));
    assert!(key_caller(&Key(2), &Key(4)));
    assert!(!key_caller(&Key(2), &Key(3)));
}
'''

CASES = [
    [],
    [1],
    [6, 5, 4, 3, 2, 1],
    [3, 1, 2, 1, 3],
    [-1, 5, -10, 0],
    [2, 2, 1, 1, 3, 3],
]


def blood_i32_list(values):
    if not values:
        return "[]"
    return "[" + ", ".join(f"{value}i32" for value in values) + "]"


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class TournamentSort(unittest.TestCase):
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

    def test_option_reference_equality_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(BORROWED + BORROWED_ORACLE)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            ran = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)

            source = root / "input.rs"
            source.write_text(BORROWED)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["borrowed", "caller", "key_caller"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["same_option_mut"]["todo"], "overloaded binary operation")

            test = port / "borrowed_option_test.blood"
            test.write_text('''namespace baport

test "borrowed option equality" {
    assert borrowed<u8>(Option<u8>.Some(1u8), Option<u8>.Some(1u8))
    assert !borrowed<u8>(Option<u8>.Some(1u8), Option<u8>.Some(2u8))
    assert borrowed<u8>(Option<u8>.None, Option<u8>.None)
    assert !borrowed<u8>(Option<u8>.None, Option<u8>.Some(1u8))
    assert borrowed__u8(Option<u8>.Some(1u8), Option<u8>.Some(1u8))
    assert caller(1u8, 1u8)
    assert !caller(1u8, 2u8)
    assert borrowed<Key>(Option<Key>.Some(Key { field0: 2u8 }), Option<Key>.Some(Key { field0: 4u8 }))
    assert !borrowed<Key>(Option<Key>.Some(Key { field0: 2u8 }), Option<Key>.Some(Key { field0: 3u8 }))
    assert key_caller(Key { field0: 2u8 }, Key { field0: 4u8 })
    assert !key_caller(Key { field0: 2u8 }, Key { field0: 3u8 })
}
''')
            self.check_and_native(root, port, test)

    def test_real_tournament_sort_matches_rust(self):
        real = CHECKOUT / "src/sorting/tournament_sort.rs"
        if not real.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rust_source = real.read_text()
            emitter = r'''
fn emit(name: &str, input: &[i32]) {
    let out = tournament_sort(input);
    print!("{name}");
    for x in out.iter() { print!(" {x}"); }
    println!();
}
fn main() {
'''
            for index, case in enumerate(CASES):
                emitter += f"    emit(\"case{index}\", &{case!r});\n".replace("'", "")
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

            source = root / "tournament_sort.rs"
            source.write_text(rust_source)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["tournament_sort"]["todo"])
            self.assertIsNone(items["min_opt"]["todo"])

            assertions = []
            for index, case in enumerate(CASES):
                assertions.append(
                    f"assert tournament_sort<i32>({blood_i32_list(case)}) == {blood_i32_list(rows[f'case{index}'])}"
                )
            assertions.append("assert tournament_sort<u8>([2u8, 1u8, 255u8, 0u8]) == [0u8, 1u8, 2u8, 255u8]")
            test = port / "tournament_test.blood"
            test.write_text("namespace baport\n\ntest \"real tournament sort\" {\n    " + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)


if __name__ == "__main__":
    unittest.main()
