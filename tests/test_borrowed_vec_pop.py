import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

SOURCE = r'''
pub fn pop_generic<'a, T: Copy>(values: &mut Vec<&'a T>, first: &'a T, second: &'a T) -> Option<T> {
    values.push(first);
    values.push(second);
    values.pop().copied()
}
pub fn pop_u8<'a>(values: &mut Vec<&'a u8>, first: &'a u8, second: &'a u8) -> Option<u8> {
    pop_generic(values, first, second)
}
use std::cell::Cell;
pub fn pop_cell<'a>(values: &mut Vec<&'a Cell<u8>>, first: &'a Cell<u8>) -> bool {
    values.push(first);
    values.pop().is_some()
}
pub struct Node<T> { pub next: Option<Box<Node<T>>>, pub value: T }
pub fn pop_node<'a, T: Copy>(values: &mut Vec<&'a Node<T>>, first: &'a Node<T>) -> bool {
    values.push(first);
    values.pop().is_some()
}
'''

ORACLE_MAIN = r'''
fn main() {
    let first = 2u8;
    let second = 3u8;
    let mut values = vec![&1u8];
    assert_eq!(pop_generic(&mut values, &first, &second), Some(3));
    assert_eq!(pop_u8(&mut values, &first, &second), Some(3));
    let mut empty = Vec::new();
    assert_eq!(pop_generic(&mut empty, &first, &second), Some(3));
}
'''

def check_output(root, port, test):
    import os
    env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
    check = subprocess.run(
        ["blood", "--db", str(root / "borrowed-pop-check.db"), "check", "--json", "--all-errors"],
        cwd=port,
        env=env,
        capture_output=True,
        text=True,
    )
    if check.returncode != 0:
        raise AssertionError(check.stdout + check.stderr)
    if json.loads(check.stdout).get("diagnostics") != []:
        raise AssertionError(check.stdout)
    native = subprocess.run(
        ["blood", "--db", str(root / "borrowed-pop-test.db"), "test", "--engine", "native", test.name],
        cwd=port,
        env=env,
        capture_output=True,
        text=True,
    )
    if native.returncode != 0:
        raise AssertionError(native.stdout + native.stderr)
    return native.stdout + native.stderr


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class BorrowedVecPop(unittest.TestCase):
    def test_snapshot_vec_pop_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle-bin"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            ran = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)

            source = root / "input.rs"
            source.write_text(SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["pop_generic"]["todo"], items["pop_generic"])
            self.assertIsNone(items["pop_u8"]["todo"], items["pop_u8"])
            self.assertEqual(items["pop_cell"]["todo"], "pop of a borrowed element")
            self.assertEqual(items["pop_node"]["todo"], "pop of a borrowed element")

            test = port / "borrowed_vec_pop_test.blood"
            test.write_text('''namespace baport

test "borrowed immutable vector pop" {
    assert pop_generic<u8>(mut [1u8], 2u8, 3u8) == Option<u8>.Some(3u8)
    assert pop_generic<u8>(mut [], 2u8, 3u8) == Option<u8>.Some(3u8)
    assert pop_generic__u8(mut [9u8, 8u8], 2u8, 3u8) == Option<u8>.Some(3u8)
    assert pop_u8(mut [9u8, 8u8], 2u8, 3u8) == Option<u8>.Some(3u8)
}
''')
            output = check_output(root, port, test)
            self.assertIn("executed=1 passed=1 failed=0", output)
            self.assertIn("refused=0", output)


if __name__ == "__main__":
    unittest.main()
