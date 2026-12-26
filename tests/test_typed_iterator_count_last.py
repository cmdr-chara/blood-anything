import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]
SKILL = ROOT / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


SOURCE = r'''
pub struct Stream { next: u32, stop: u32 }
impl Iterator for Stream {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.next > self.stop { return None }
        let out = self.next;
        self.next += 1;
        Some(out)
    }
}
pub fn count_it<I: Iterator<Item = u32>>(mut it: I) -> (Option<u32>, u64) {
    let first = it.next();
    (first, it.count() as u64)
}
pub fn last_it<I: Iterator<Item = u32>>(mut it: I) -> (Option<u32>, Option<u32>) {
    let first = it.next();
    (first, it.last())
}
pub fn count_run() -> (Option<u32>, u64) { count_it(Stream { next: 1, stop: 3 }) }
pub fn last_run() -> (Option<u32>, Option<u32>) { last_it(Stream { next: 1, stop: 3 }) }
pub fn empty_last() -> (Option<u32>, Option<u32>) { last_it(Stream { next: 4, stop: 3 }) }
pub fn make_stream(effects: &mut u32) -> Stream {
    *effects += 1;
    Stream { next: 1, stop: 2 }
}
pub fn effectful_count(effects: &mut u32) -> (u32, u64) {
    let (_, counted) = count_it(make_stream(effects));
    (*effects, counted)
}

pub struct Item { value: u32 }
pub struct Items { next: u32, stop: u32 }
impl Iterator for Items {
    type Item = Item;
    fn next(&mut self) -> Option<Item> {
        if self.next > self.stop { return None }
        let out = self.next;
        self.next += 1;
        Some(Item { value: out })
    }
}
pub fn count_items<I: Iterator<Item = Item>>(mut it: I) -> (u32, u64) {
    let first = it.next().map(|x| x.value).unwrap_or(0);
    (first, it.count() as u64)
}
pub fn last_items<I: Iterator<Item = Item>>(mut it: I) -> (u32, u32) {
    let first = it.next().map(|x| x.value).unwrap_or(0);
    let last = it.last().map(|x| x.value).unwrap_or(0);
    (first, last)
}
pub fn count_items_run() -> (u32, u64) { count_items(Items { next: 1, stop: 3 }) }
pub fn last_items_run() -> (u32, u32) { last_items(Items { next: 1, stop: 3 }) }


pub struct Manual { next: u32, stop: u32 }
impl Iterator for Manual {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.next > self.stop { return None }
        let out = self.next;
        self.next += 1;
        Some(out)
    }
    fn count(self) -> usize { 99 }
    fn last(self) -> Option<u32> { Some(77) }
}
pub fn manual_count_run() -> (Option<u32>, u64) { count_it(Manual { next: 1, stop: 3 }) }
pub fn manual_last_run() -> (Option<u32>, Option<u32>) { last_it(Manual { next: 1, stop: 3 }) }

pub struct Odd { next: u32, stop: u32 }
impl Iterator for Odd {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.next > self.stop { return None }
        let out = self.next;
        self.next += 1;
        Some(out)
    }
    fn fold<B, F>(mut self, init: B, mut f: F) -> B where F: FnMut(B, u32) -> B {
        // Observable override: it applies the callback twice for one item.
        match self.next() {
            Some(x) => { let a = f(init, x); f(a, x) },
            None => init,
        }
    }
}
pub fn odd_count_run() -> (Option<u32>, u64) { count_it(Odd { next: 1, stop: 3 }) }

pub struct StringItems { next: u32, stop: u32 }
impl Iterator for StringItems {
    type Item = String;
    fn next(&mut self) -> Option<String> {
        if self.next > self.stop { return None }
        let out = self.next;
        self.next += 1;
        Some(out.to_string())
    }
}
pub fn count_strings<I: Iterator<Item = String>>(mut it: I) -> (bool, u64) {
    let first = it.next().is_some();
    (first, it.count() as u64)
}
pub fn string_count_run() -> (bool, u64) { count_strings(StringItems { next: 1, stop: 3 }) }
'''

ORACLE_MAIN = r'''
fn main() {
    println!("{:?}", count_run());
    println!("{:?}", count_it(Stream { next: 1, stop: 3 }));
    println!("{:?}", last_run());
    println!("{:?}", last_it(Stream { next: 1, stop: 3 }));
    println!("{:?}", empty_last());
    let mut effects = 0;
    println!("{:?}", effectful_count(&mut effects));
    println!("{:?}", count_items_run());
    println!("{:?}", count_items(Items { next: 1, stop: 3 }));
    println!("{:?}", last_items_run());
    println!("{:?}", manual_count_run());
    println!("{:?}", count_it(Manual { next: 1, stop: 3 }));
    println!("{:?}", manual_last_run());
    println!("{:?}", last_it(Manual { next: 1, stop: 3 }));
    println!("{:?}", odd_count_run());
}
'''

EXPECTED_ORACLE = [
    "(Some(1), 2)",
    "(Some(1), 2)",
    "(Some(1), Some(3))",
    "(Some(1), Some(3))",
    "(None, None)",
    "(1, 1)",
    "(1, 2)",
    "(1, 2)",
    "(1, 3)",
    "(Some(1), 99)",
    "(Some(1), 99)",
    "(Some(1), Some(77))",
    "(Some(1), Some(77))",
    # Odd::fold applies the +1 callback twice for the one remaining item.
    "(Some(1), 2)",
]


@unittest.skipUnless(installed(), "rustup toolchain or blood missing")
class TypedIteratorCountLast(unittest.TestCase):
    def test_inherited_count_and_last_witnesses(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "count_last.rs"
            source.write_text(SOURCE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE_MAIN)
            oracle = root / "oracle"
            subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition", "2024", oracle_source, "-o", oracle],
                check=True,
                capture_output=True,
                text=True,
            )
            oracle_run = subprocess.run([oracle], check=True, capture_output=True, text=True)
            self.assertEqual(oracle_run.stdout.splitlines(), EXPECTED_ORACLE)

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for name in [
                "count_it",
                "last_it",
                "count_run",
                "last_run",
                "empty_last",
                "effectful_count",
                "count_items",
                "last_items",
                "count_items_run",
                "last_items_run",
                "manual_count_run",
                "manual_last_run",
                "count_strings",
            ]:
                self.assertIsNone(functions[name]["todo"], name)
            self.assertEqual(functions["odd_count_run"]["todo"], "concrete trait witness")
            self.assertEqual(functions["string_count_run"]["todo"], "concrete trait witness")

            blood = (port / "port.blood").read_text()
            self.assertIn("fn count(move arg0: Stream) -> u64", blood)
            self.assertIn("fn last(move arg0: Stream) -> Option<u32>", blood)
            self.assertIn("impl BaTrait_std_iter_Iterator<Item> for Items", blood)
            self.assertNotIn("impl BaTrait_std_iter_Iterator<u32> for Odd", blood)
            self.assertNotIn("impl BaTrait_std_iter_Iterator<str> for StringItems", blood)
            with (port / "port.blood").open("a") as output:
                output.write(r'''
test "inherited count and last" {
    assert count_run() == (.Some(1), 2)
    assert count_it<Stream>(move Stream { next: 1, stop: 3 }) == (.Some(1), 2)
    assert last_run() == (.Some(1), .Some(3))
    assert last_it<Stream>(move Stream { next: 1, stop: 3 }) == (.Some(1), .Some(3))
    assert empty_last() == (.None, .None)
    let effects: u32 = 0
    assert effectful_count(mut effects) == (1, 1)
    assert effects == 1
    assert count_items_run() == (1, 2)
    assert count_items<Items>(move Items { next: 1, stop: 3 }) == (1, 2)
    assert last_items_run() == (1, 3)
    assert last_items<Items>(move Items { next: 1, stop: 3 }) == (1, 3)
    assert manual_count_run() == (.Some(1), 99)
    assert count_it<Manual>(move Manual { next: 1, stop: 3 }) == (.Some(1), 99)
    assert manual_last_run() == (.Some(1), .Some(77))
    assert last_it<Manual>(move Manual { next: 1, stop: 3 }) == (.Some(1), .Some(77))
}
''')

            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-store"],
                cwd=port,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            check_json = json.loads(check.stdout)
            self.assertTrue(check_json["ok"])
            self.assertEqual(check_json.get("diagnostics", []), [])

            test = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-store"],
                cwd=port,
                env={"PATH": subprocess.os.environ["PATH"], "BLOOD_NO_VERDICT_CACHE": "1"},
                capture_output=True,
                text=True,
            )
            self.assertEqual(test.returncode, 0, test.stdout + test.stderr)
            self.assertIn("executed=1 passed=1", test.stdout)


if __name__ == "__main__":
    unittest.main()
