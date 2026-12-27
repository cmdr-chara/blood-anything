import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

SOURCE = r'''
pub fn search(xs: &[u64], x: u64) -> Result<usize, usize> { xs.binary_search(&x) }
pub fn generic_search<T: Ord + Copy>(xs: &[T], x: T) -> Result<usize, usize> { xs.binary_search(&x) }
pub fn caller(xs: &[u8], x: u8) -> Result<usize, usize> { generic_search(xs, x) }
pub fn vec_search(xs: &Vec<u8>, x: u8) -> Result<usize, usize> { xs.binary_search(&x) }
pub fn unwrap_plus(xs: &[u8], x: u8) -> usize { xs.binary_search(&x).unwrap() + 1 }
pub fn effect_search(xs: &[u64], x: u64, log: &mut u64) -> (Result<usize, usize>, u64) {
    *log += 1;
    let out = ({ *log = *log * 10 + 2; &xs[..] }).binary_search(&{ *log = *log * 10 + 4; x });
    *log += 10;
    (out, *log)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key(pub u8);
pub fn struct_search(xs: &[Key], x: Key) -> Result<usize, usize> { xs.binary_search(&x) }
'''

ORACLE_MAIN = r'''
fn emit(name: String, value: Result<usize, usize>) {
    match value {
        Ok(index) => println!("{name} ok {index}"),
        Err(index) => println!("{name} err {index}"),
    }
}
fn main() {
    let xs = [0u64, 1, 1, 1, 1, 2, 3, 5, 8, 13, 21, 34, 55];
    for x in [0u64, 1, 2, 4, 13, 55, 56] {
        emit(format!("u64-{x}"), search(&xs, x));
    }
    for len in 0..12u8 {
        let v: Vec<u8> = (0..len).map(|_| 1).collect();
        emit(format!("dup{len}"), vec_search(&v, 1));
    }
    emit("caller-hit".into(), caller(&[1, 3, 5], 3));
    emit("caller-miss".into(), caller(&[1, 3, 5], 4));
    emit("generic-hit".into(), generic_search(&[1u8, 3, 5], 3));
    println!("unwrap {}", unwrap_plus(&[1], 1));
    let mut log = 0;
    let (out, count) = effect_search(&[2, 4], 4, &mut log);
    emit("effect".into(), out);
    println!("effect-count {count}");
}
'''


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class BinarySearch(unittest.TestCase):
    def test_binary_search_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "binary_search.rs"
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
            for name in ["search", "generic_search", "caller", "vec_search", "unwrap_plus", "effect_search"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["struct_search"]["todo"], "binary search element")

            xs = "[0u64, 1u64, 1u64, 1u64, 1u64, 2u64, 3u64, 5u64, 8u64, 13u64, 21u64, 34u64, 55u64]"
            assertions = []
            def result_assert(call, row):
                kind, index = row
                if kind == "ok":
                    assertions.append(f"assert {call}? == {index}u64")
                else:
                    assertions.append(
                        "match (try " + call + ") {\n"
                        "        .Ok(_) => assert false,\n"
                        f"        .Err(e) => assert e.value == {index}u64,\n"
                        "    }"
                    )
            for x in [0, 1, 2, 4, 13, 55, 56]:
                result_assert(f"search({xs}, {x}u64)", rows[f"u64-{x}"])
            for length in range(12):
                values = "[" + ", ".join(["1u8"] * length) + "]"
                result_assert(f"vec_search({values}, 1u8)", rows[f"dup{length}"])
            result_assert("caller([1u8, 3u8, 5u8], 3u8)", rows["caller-hit"])
            result_assert("caller([1u8, 3u8, 5u8], 4u8)", rows["caller-miss"])
            result_assert("generic_search<u8>([1u8, 3u8, 5u8], 3u8)", rows["generic-hit"])
            result_assert("generic_search__u8([1u8, 3u8, 5u8], 3u8)", rows["generic-hit"])
            effect_kind, effect_index = rows["effect"]
            if effect_kind == "ok":
                assertions.append(
                    "match effect_search([2u64, 4u64], 4u64, mut 0u64).0 {\n"
                    f"        .Ok(index) => assert index == {effect_index}u64,\n"
                    "        .Err(_) => assert false,\n"
                    "    }"
                )
            else:
                assertions.append(
                    "match effect_search([2u64, 4u64], 4u64, mut 0u64).0 {\n"
                    "        .Ok(_) => assert false,\n"
                    f"        .Err(index) => assert index == {effect_index}u64,\n"
                    "    }"
                )
            assertions.append(f"assert effect_search([2u64, 4u64], 4u64, mut 0u64).1 == {rows['effect-count'][0]}u64")
            assertions.append(f"assert unwrap_plus([1u8], 1u8) == {rows['unwrap'][0]}u64")

            test = port / "binary_search_test.blood"
            test.write_text(
                "namespace baport\n\ntest \"binary search\" {\n    "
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
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)
            self.assertIn("refused=0", native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()
