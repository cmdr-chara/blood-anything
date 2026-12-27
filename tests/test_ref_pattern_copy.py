import json
import os
from pathlib import Path
import subprocess
import unittest

from test_typed import CLI, TOOLCHAIN, installed
import tempfile

SOURCE = r'''
#[derive(Copy, PartialEq, Debug)]
struct Key(u8);
impl Clone for Key {
    fn clone(&self) -> Self { Key(self.0 + 100) }
}

pub fn copy_refs(keys: &[Key]) -> Vec<Key> {
    let mut out = Vec::new();
    for &k in keys {
        out.push(k);
    }
    out
}

pub fn copy_generic<T: Copy>(keys: &[T]) -> Vec<T> {
    let mut out = Vec::new();
    for &k in keys {
        out.push(k);
    }
    out
}

pub fn copy_u8(keys: &[u8]) -> Vec<u8> {
    copy_generic(keys)
}
'''

MAIN = r'''
fn main() {
    let keys = [Key(1), Key(2)];
    let copied = copy_refs(&keys);
    println!("custom {} {}", copied[0].0, copied[1].0);
    println!("generic {:?}", copy_generic(&[3u8, 5]));
    println!("caller {:?}", copy_u8(&[3u8, 5]));
}
'''


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class RefPatternCopy(unittest.TestCase):
    def test_explicit_reference_pattern_copies_bitwise(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        source = self.root / "input.rs"
        source.write_text(SOURCE)
        oracle = self.root / "oracle"
        # Add main only for the oracle so the translated input keeps library shape.
        oracle_source = self.root / "oracle.rs"
        oracle_source.write_text(SOURCE + MAIN)
        built = subprocess.run(
            ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", oracle],
            capture_output=True,
            text=True,
        )
        self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
        rows = subprocess.check_output([oracle], text=True).splitlines()
        self.assertEqual(rows, ["custom 1 2", "generic [3, 5]", "caller [3, 5]"])

        port = self.root / "port"
        result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        report = json.loads((port / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        for name in ["copy_refs", "copy_generic", "copy_u8"]:
            self.assertIsNone(items[name]["todo"], name)
        instances = {item["name"]: item for item in report.get("instances", [])}
        self.assertIsNone(instances["copy_generic__u8"]["todo"])

        test = port / "ref_pattern_copy_test.blood"
        test.write_text('''namespace baport

test "explicit reference pattern copies bitwise" {
    let custom: Vec<Key> = copy_refs([Key { field0: 1u8 }, Key { field0: 2u8 }])
    assert custom.len() == 2u64
    assert custom[0].field0 == 1u8
    assert custom[1].field0 == 2u8
    assert copy_generic<u8>([3u8, 5u8]) == [3u8, 5u8]
    assert copy_generic__u8([3u8, 5u8]) == [3u8, 5u8]
    assert copy_u8([3u8, 5u8]) == [3u8, 5u8]
}
''')
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            ["blood", "--db", str(self.root / "ref-copy-check-db"), "check", "--json", "--all-errors"],
            cwd=port,
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
        native = subprocess.run(
            ["blood", "--db", str(self.root / "ref-copy-test-db"), "test", "--engine", "native", test.name],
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
