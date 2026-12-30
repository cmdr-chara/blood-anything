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
CHECKOUT = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", ROOT.parent / "clones" / "itertools"))

STANDALONE = r'''
pub enum E<T> { A([T; 2]), B }
pub fn wildcard<T>(x: E<T>) -> u64 {
    match x {
        E::A([_, _]) => 1,
        E::B => 0,
    }
}
pub fn wildcard_noncopy(x: E<Vec<u8>>) -> u64 { wildcard(x) }
pub fn wildcard_caller() -> u64 { wildcard(E::A([3u64, 4])) + wildcard(E::<u64>::B) }
pub fn bound<T>(x: E<T>) -> u64 {
    match x {
        E::A([a, _]) => 1,
        E::B => 0,
    }
}
pub fn bound_vec(x: E<Vec<u8>>) -> u64 { bound(x) }
'''

STANDALONE_MAIN = r'''
fn main() {
    println!("gva:{}", wildcard(E::A([vec![1u8], vec![]])) );
    println!("gvb:{}", wildcard(E::<Vec<u8>>::B));
    println!("noncopy:{}", wildcard_noncopy(E::A([vec![2u8], vec![3]])) );
    println!("gena:{}", wildcard(E::A([3u64, 4])));
    println!("genb:{}", wildcard(E::<u64>::B));
    println!("caller:{}", wildcard_caller());
}
'''

ZERO = "got zero elements when all elements were expected to be equal"
DIFFERENT = "got different elements when all elements were expected to be equal"


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ArrayWildcardPatterns(unittest.TestCase):
    def test_wildcard_array_pattern_generic_noncopy_and_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "wildcards.rs"
            source.write_text(STANDALONE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(STANDALONE + STANDALONE_MAIN)
            oracle_bin = root / "oracle-bin"
            compiled = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle_source, "-o", oracle_bin],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            oracle = subprocess.run([oracle_bin], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            expected = dict(line.split(":", 1) for line in oracle.stdout.splitlines())
            self.assertEqual(expected, {
                "gva": "1", "gvb": "0", "noncopy": "1",
                "gena": "1", "genb": "0", "caller": "1",
            })

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in ["wildcard", "wildcard_noncopy", "wildcard_caller"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIsNone(items["bound"]["todo"])
            self.assertEqual(items["bound_vec"]["todo"], "blocked by bound__std__vec__Vec_u8_")

            test = port / "array_wildcard_test.blood"
            test.write_text(
                "namespace baport\n\n"
                'test "fixed array wildcard patterns" {\n'
                f"    assert wildcard<Vec<u8>>(move E<Vec<u8>>.A {{ field0: [[1], []] }}) == {expected['gva']}\n"
                f"    assert wildcard<Vec<u8>>(move E<Vec<u8>>.B) == {expected['gvb']}\n"
                f"    assert wildcard__std__vec__Vec_u8_(move E<Vec<u8>>.A {{ field0: [[1], []] }}) == {expected['noncopy']}\n"
                f"    assert wildcard_noncopy(move E<Vec<u8>>.A {{ field0: [[2], [3]] }}) == {expected['noncopy']}\n"
                f"    assert wildcard<u64>(move E<u64>.A {{ field0: [3, 4] }}) == {expected['gena']}\n"
                f"    assert wildcard<u64>(move E<u64>.B) == {expected['genb']}\n"
                f"    assert wildcard_caller() == {expected['caller']}\n"
                "    assert bound<u64>(move E<u64>.A { field0: [8, 9] }) == 1\n"
                "    assert bound<u64>(move E<u64>.B) == 0\n"
                "}\n"
            )
            env = blood_env()
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_all_equal_value_display(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="wildcard-oracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            (root / "oracle/src/main.rs").write_text(
                'use itertools::AllEqualValueError;\n'
                'fn main() {\n'
                '    println!("zero:{}", AllEqualValueError::<u64>(None));\n'
                '    println!("some:{}", AllEqualValueError(Some([1u64, 2])));\n'
                '}\n'
            )
            oracle_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root / "oracle",
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            expected = dict(line.split(":", 1) for line in oracle_run.stdout.splitlines())
            self.assertEqual(expected["zero"], ZERO)
            self.assertEqual(expected["some"], DIFFERENT)

            port = root / "port"
            translated = subprocess.run([*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(
                items["<all_equal_value_err::AllEqualValueError<Item> as std::fmt::Display>::fmt"]["todo"]
            )

            test = port / "all_equal_value_test.blood"
            test.write_text(
                "namespace baport\n\n"
                'test "all equal value display wildcard array" {\n'
                "    let none: AllEqualValueError<u64> = AllEqualValueError<u64> { field0: Option<[u64; 2]>.None }\n"
                f"    assert all_equal_value_err__AllEqualValueError_Item__fmt<u64>(none) == {json.dumps(expected['zero'])}\n"
                "    let some: AllEqualValueError<u64> = AllEqualValueError<u64> { field0: Option<[u64; 2]>.Some([1, 2]) }\n"
                f"    assert all_equal_value_err__AllEqualValueError_Item__fmt<u64>(some) == {json.dumps(expected['some'])}\n"
                "}\n"
            )
            env = blood_env()
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
