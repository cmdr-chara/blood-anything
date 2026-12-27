import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "/tmp/ba-clones/Rust"))

SOURCE = r'''
pub fn select<'a>(first: &'a Vec<u8>, second: &'a Vec<u8>, pick: bool) -> &'a Vec<u8> {
    let mut selected = first;
    if pick { selected = second; }
    selected
}
pub fn first_stays(first: &Vec<u8>, second: &Vec<u8>, pick: bool) -> u8 {
    let mut selected = first;
    if pick { selected = second; }
    first[0] + selected[0] * 10
}
pub fn select_generic<'a, T: Copy>(first: &'a T, second: &'a T, pick: bool) -> &'a T {
    let mut selected = first;
    if pick { selected = second; }
    selected
}
pub fn pick_u8(first: &u8, second: &u8, pick: bool) -> u8 {
    *select_generic(first, second, pick)
}
pub fn caller(pick: bool) -> Vec<u8> {
    select(&vec![1, 2], &vec![3], pick).clone()
}
use std::cell::Cell;
pub fn cell_reassign(first: &Cell<u8>, second: &Cell<u8>, pick: bool) -> u8 {
    let mut selected = first;
    if pick { selected = second; }
    selected.get()
}
#[derive(Copy, Clone)]
pub struct Key(pub u8);
impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool { self.0 % 2 == other.0 % 2 }
}
impl Eq for Key {}
pub fn parity_vote(arr: &[Key]) -> Option<&Key> {
    let mut ele = arr.first()?;
    let mut cnt = 0;
    for item in arr.iter() {
        if cnt == 0 {
            cnt = 1;
            ele = item;
        } else if item == ele {
            cnt += 1;
        } else {
            cnt -= 1;
        }
    }
    let cnt_check = arr.iter().filter(|&x| x == ele).count();
    if cnt_check > arr.len() / 2 { Some(ele) } else { None }
}
'''

ORACLE_MAIN = r'''
fn main() {
    assert_eq!(select(&vec![1, 2], &vec![3], false), &vec![1, 2]);
    assert_eq!(select(&vec![1, 2], &vec![3], true), &vec![3]);
    assert_eq!(first_stays(&vec![1, 2], &vec![3], false), 11);
    assert_eq!(first_stays(&vec![1, 2], &vec![3], true), 31);
    assert_eq!(*select_generic(&7u8, &9u8, false), 7);
    assert_eq!(*select_generic(&7u8, &9u8, true), 9);
    assert_eq!(pick_u8(&7, &9, true), 9);
    assert_eq!(caller(false), vec![1, 2]);
    assert_eq!(caller(true), vec![3]);
    let keys = [Key(2), Key(1), Key(4), Key(3), Key(6)];
    assert_eq!(parity_vote(&keys).map(|key| key.0), Some(6));
}
'''

REAL_CASES = [
    [],
    [1],
    [9, 1, 8, 1, 1],
    [1, 2, 3, 4],
    [2, 2, 1, 2],
    [1, 1, 2, 2, 1],
]


def option_u8_assert(call, row):
    if row[0] == "none":
        return f"assert {call} == .None"
    return f"assert {call} == .Some({row[1]}u8)"


def blood_u8_list(values):
    if not values:
        return "[]"
    return "[" + ", ".join(f"{value}u8" for value in values) + "]"


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class ReassignableSharedReference(unittest.TestCase):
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

    def test_snapshot_rebinding_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE_MAIN)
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
            source.write_text(SOURCE)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["select", "first_stays", "select_generic", "pick_u8", "caller", "parity_vote"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["cell_reassign"]["todo"], "reassignable reference")

            test = port / "reference_rebind_test.blood"
            test.write_text('''namespace baport

test "reference snapshot rebinding" {
    assert select([1u8, 2u8], [3u8], false) == [1u8, 2u8]
    assert select([1u8, 2u8], [3u8], true) == [3u8]
    assert first_stays([1u8, 2u8], [3u8], false) == 11u8
    assert first_stays([1u8, 2u8], [3u8], true) == 31u8
    assert select_generic<u8>(7u8, 9u8, false) == 7u8
    assert select_generic<u8>(7u8, 9u8, true) == 9u8
    assert select_generic__u8(7u8, 9u8, true) == 9u8
    assert pick_u8(7u8, 9u8, true) == 9u8
    assert caller(false) == [1u8, 2u8]
    assert caller(true) == [3u8]
    assert match parity_vote([Key { field0: 2u8 }, Key { field0: 1u8 }, Key { field0: 4u8 }, Key { field0: 3u8 }, Key { field0: 6u8 }]) {
        .Some(k) => k.field0 == 6u8,
        .None => false,
    }
}
''')
            self.check_and_native(root, port, test)

    def test_real_moore_voting_matches_rust(self):
        real = CHECKOUT / "src/searching/moore_voting.rs"
        if not real.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rust_source = real.read_text()
            emitter = r'''
fn emit(name: &str, arr: &[u8]) {
    match moore_voting_2pass(arr) {
        Some(value) => println!("{name} some {value}"),
        None => println!("{name} none"),
    }
}
fn main() {
'''
            for index, case in enumerate(REAL_CASES):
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
                rows[row.split()[0]] = row.split()[1:]

            source = root / "moore_voting.rs"
            source.write_text(rust_source)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["moore_voting_2pass"]["todo"])
            self.assertEqual(items["moore_voting_it"]["todo"], "generic trait operation")

            assertions = []
            for index, case in enumerate(REAL_CASES):
                assertions.append(
                    option_u8_assert(
                        f"moore_voting_2pass<u8>({blood_u8_list(case)})",
                        rows[f"case{index}"],
                    )
                )
            test = port / "moore_voting_test.blood"
            test.write_text("namespace baport\n\ntest \"real moore voting\" {\n    " + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)


if __name__ == "__main__":
    unittest.main()
