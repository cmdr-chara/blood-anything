"""Cross-crate MIR inlining of dependency helpers that return unit."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN


MANIFEST = '[package]\nname = "{}"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n'

DEP = r'''
#[derive(Copy, Clone)]
pub struct Reader<T>(pub T);

fn checked_len(slice: &[u8], expected: usize) {
    assert_eq!(slice.len(), expected);
}

impl<T: Copy> Reader<T> {
    pub fn first(&self, slice: &[u8]) -> u8 {
        checked_len(slice, 1);
        slice[0]
    }

    pub fn pair_sum(&self, slice: &[u8]) -> u8 {
        checked_len(slice, 2);
        slice[0] + slice[1]
    }
}
'''

APP = r'''
use dep::Reader;

pub fn dep_generic<T: Copy>(reader: &Reader<T>, data: &[u8]) -> u8 {
    reader.first(data)
}

pub fn dep_first(data: &[u8]) -> u8 {
    let reader = Reader(3u8);
    dep_generic(&reader, data)
}

pub fn dep_pair(data: &[u8]) -> u8 {
    let reader = Reader(5u16);
    reader.pair_sum(data)
}

pub fn caller(data: &[u8]) -> u8 {
    if data.len() == 1 {
        dep_first(data)
    } else {
        dep_pair(data)
    }
}
'''

ORACLE = r'''
use app::{caller, dep_first, dep_generic, dep_pair};
use dep::Reader;

fn main() {
    let one = [9u8];
    let two = [7u8, 11];
    println!("{}", dep_generic(&Reader(4u8), &one));
    println!("{}", dep_generic(&Reader(6u32), &one));
    println!("{}", dep_first(&one));
    println!("{}", dep_pair(&two));
    println!("{}", caller(&two));
}
'''


class MirUnitDependencies(unittest.TestCase):
    def test_unit_dependency_helpers_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for name in ("dep", "app"):
                (root / name / "src").mkdir(parents=True)
                (root / name / "Cargo.toml").write_text(MANIFEST.format(name))
            with (root / "app/Cargo.toml").open("a") as manifest:
                manifest.write('[dependencies]\ndep = { path = "../dep" }\n')
            (root / "dep/src/lib.rs").write_text(DEP)
            (root / "app/src/lib.rs").write_text(APP)

            port = root / "port"
            translated = subprocess.run(
                [*CLI, root / "app/Cargo.toml", port],
                capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(translated.returncode, 0, translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in ["dep_generic", "dep_first", "dep_pair", "caller"]:
                self.assertIsNone(functions[name]["todo"], functions[name])

            (root / "app/src/main.rs").write_text(ORACLE)
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=root / "app", capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            values = [int(line) for line in oracle.stdout.splitlines()]
            self.assertEqual(len(values), 5)

            test = "\n".join([
                "namespace baport",
                "",
                'test "cross crate unit dependency helpers" {',
                "    let one = [9u8]",
                "    let two = [7u8, 11u8]",
                "    let reader8 = Ext_dep__Reader<u8> { field0: 4u8 }",
                "    let reader32 = Ext_dep__Reader<u32> { field0: 6u32 }",
                f"    assert dep_generic<u8>(reader8, one) == {values[0]}u8",
                f"    assert dep_generic<u32>(reader32, one) == {values[1]}u8",
                f"    assert dep_generic__u8(reader8, one) == {values[0]}u8",
                f"    assert dep_first(one) == {values[2]}u8",
                f"    assert dep_pair(two) == {values[3]}u8",
                f"    assert caller(two) == {values[4]}u8",
                "}",
                "",
            ])
            (port / "unit_dependencies_test.blood").write_text(test)
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "unit_dependencies_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                native.stdout,
            )


if __name__ == "__main__":
    unittest.main()
