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


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


SOURCE = r'''
pub fn sort_pairs(mut xs: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    xs.sort_by_key(|x| (x.1, x.0));
    xs
}

pub fn sort_nested(mut xs: Vec<u64>) -> Vec<u64> {
    xs.sort_by_key(|x| (*x % 3, (*x % 2, *x)));
    xs
}

pub fn rebind_nested<'a>(first: &'a str, second: &'a str, pick: bool) -> usize {
    let mut cur = &first;
    if pick {
        cur = &second;
    }
    cur.len() + first.len() * 10 + second.len() * 100
}

pub fn mutate_param_nested<'a>(mut x: &'a str, next: &'a str) -> usize {
    x = next;
    x.len()
}
'''

ORACLE = SOURCE + r'''
fn main() {
    assert_eq!(
        sort_pairs(vec![(2, 1), (1, 2), (0, 2), (3, 0), (4, 2)]),
        vec![(3, 0), (2, 1), (0, 2), (1, 2), (4, 2)]
    );
    assert_eq!(sort_nested(vec![0, 1, 2, 3, 4, 5, 6, 7, 8]), vec![0, 6, 3, 4, 1, 7, 2, 8, 5]);
    assert_eq!(rebind_nested("a", "bbbb", false), 411);
    assert_eq!(rebind_nested("a", "bbbb", true), 414);
    assert_eq!(mutate_param_nested("aaa", "bb"), 2);
}
'''

TEXT_PAIR_KEY = r'''
pub fn text_pair_key(xs: &mut [u64]) {
    xs.sort_by_key(|x| (*x, x.to_string()));
}
'''

NESTED_SLICE = r'''
pub fn rebind_slice<'a>(first: &'a [u8], second: &'a [u8], pick: bool) -> usize {
    let mut cur = &first;
    if pick {
        cur = &second;
    }
    cur.len()
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TupleSortKey(unittest.TestCase):
    def translate(self, root: Path, source: str, name: str) -> Path:
        input_rs = root / f"{name}.rs"
        input_rs.write_text(source)
        port = root / f"{name}-port"
        subprocess.run([*CLI, input_rs, port], check=True)
        return port

    def test_tuple_keys_and_nested_text_rebinding(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", root / "oracle-bin"],
                check=True,
            )
            subprocess.run([root / "oracle-bin"], check=True)

            port = self.translate(root, SOURCE, "input")
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["sort_pairs", "sort_nested", "rebind_nested", "mutate_param_nested"]:
                self.assertIsNone(items[name]["todo"], name)

            (port / "tuple_sort_test.blood").write_text('''namespace baport
test "tuple keys and nested str rebinding" {
    assert sort_pairs(move [(2,1),(1,2),(0,2),(3,0),(4,2)]) == [(3,0),(2,1),(0,2),(1,2),(4,2)]
    assert sort_nested(move [0,1,2,3,4,5,6,7,8]) == [0,6,3,4,1,7,2,8,5]
    assert rebind_nested("a", "bbbb", false) == 411
    assert rebind_nested("a", "bbbb", true) == 414
    assert mutate_param_nested("aaa", "bb") == 2
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "tuple_sort_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)

            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    def test_unsupported_nested_key_stays_todo_and_slice_reference_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "nestedslice-oracle.rs"
            oracle.write_text(NESTED_SLICE + r'''
fn main() {
    assert_eq!(rebind_slice(&[1, 2], &[3], false), 2);
    assert_eq!(rebind_slice(&[1, 2], &[3], true), 1);
}
''')
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", root / "oracle-bin"],
                check=True,
            )
            subprocess.run([root / "oracle-bin"], check=True)

            textpair = self.translate(root, TEXT_PAIR_KEY, "textpair")
            report = json.loads((textpair / "translation.json").read_text())
            self.assertIsNotNone(report["functions"][0]["todo"], report["functions"][0])

            port = self.translate(root, NESTED_SLICE, "nestedslice")
            report = json.loads((port / "translation.json").read_text())
            self.assertIsNone(report["functions"][0]["todo"], report["functions"][0])
            (port / "nested_slice_test.blood").write_text("""namespace baport
test "nested slice reference rebinding" {
    assert rebind_slice([1u8, 2u8], [3u8], false) == 2
    assert rebind_slice([1u8, 2u8], [3u8], true) == 1
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "nested-native.db", "nested_slice_test.blood"],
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
