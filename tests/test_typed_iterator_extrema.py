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
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Item(pub u32);
pub struct Stream { next: u32, stop: u32 }
impl Stream { pub fn new(start: u32, stop: u32) -> Stream { Stream { next: start, stop } } }
impl Iterator for Stream {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.next > self.stop { return None }
        let out = self.next;
        self.next += 1;
        Some(out)
    }
}
pub struct ItemStream { done: bool }
impl Iterator for ItemStream {
    type Item = Item;
    fn next(&mut self) -> Option<Item> {
        if self.done { None } else { self.done = true; Some(Item(7)) }
    }
}
pub struct FoldOverride { next: u32, stop: u32 }
impl Iterator for FoldOverride {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.next > self.stop { return None }
        let out = self.next;
        self.next += 1;
        Some(out)
    }
    fn fold<B, F>(self, init: B, mut f: F) -> B where F: FnMut(B, u32) -> B {
        f(init, 100)
    }
}
pub struct ReduceOverride { next: u32, stop: u32 }
impl Iterator for ReduceOverride {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.next > self.stop { return None }
        let out = self.next;
        self.next += 1;
        Some(out)
    }
    fn reduce<F>(self, _f: F) -> Option<u32> where F: FnMut(u32, u32) -> u32 {
        Some(100)
    }
}
pub struct MaxOverride { next: u32, stop: u32 }
impl Iterator for MaxOverride {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.next > self.stop { return None }
        let out = self.next;
        self.next += 1;
        Some(out)
    }
    fn max(mut self) -> Option<u32> { Some(50 + self.next().unwrap_or(0)) }
    fn min(mut self) -> Option<u32> { Some(20 + self.next().unwrap_or(0)) }
}
pub fn max_after<I: Iterator<Item = u32>>(mut it: I) -> (u32, Option<u32>) {
    let first = it.next().unwrap_or(99);
    (first, it.max())
}
pub fn min_after<I: Iterator<Item = u32>>(mut it: I) -> (u32, Option<u32>) {
    let first = it.next().unwrap_or(99);
    (first, it.min())
}
pub fn max_items<I: Iterator<Item = Item>>(mut it: I) -> Option<Item> { it.next(); it.max() }
pub fn max_run() -> (u32, Option<u32>) { max_after(Stream::new(1, 3)) }
pub fn min_run() -> (u32, Option<u32>) { min_after(Stream::new(1, 3)) }
pub fn max_empty() -> (u32, Option<u32>) { max_after(Stream::new(3, 1)) }
pub fn item_case() -> Option<Item> { max_items(ItemStream { done: false }) }
pub fn fold_case() -> (u32, Option<u32>) { max_after(FoldOverride { next: 1, stop: 3 }) }
pub fn reduce_case() -> (u32, Option<u32>) { max_after(ReduceOverride { next: 1, stop: 3 }) }
pub fn max_override_case() -> (u32, Option<u32>) { max_after(MaxOverride { next: 1, stop: 3 }) }
pub fn min_override_case() -> (u32, Option<u32>) { min_after(MaxOverride { next: 1, stop: 3 }) }
'''

ORACLE_MAIN = r'''
fn main() {
    println!("{:?}", max_run());
    println!("{:?}", min_run());
    println!("{:?}", max_empty());
    println!("{:?}", max_after(Stream::new(1, 3)));
    println!("{:?}", min_after(Stream::new(1, 3)));
    println!("{:?}", max_after(Stream::new(3, 1)));
    println!("{:?}", fold_case());
    println!("{:?}", reduce_case());
    println!("{:?}", max_override_case());
    println!("{:?}", min_override_case());
}
'''

EXPECTED_ORACLE = [
    "(1, Some(3))",
    "(1, Some(2))",
    "(99, None)",
    "(1, Some(3))",
    "(1, Some(2))",
    "(99, None)",
    "(1, Some(100))",
    "(1, Some(100))",
    "(1, Some(52))",
    "(1, Some(22))",
]


@unittest.skipUnless(installed(), "rustup toolchain or blood missing")
class TypedIteratorExtrema(unittest.TestCase):
    def test_inherited_min_max_witnesses(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "extrema.rs"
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
                "<Stream as std::iter::Iterator>::next",
                "max_after",
                "min_after",
                "max_run",
                "min_run",
                "max_empty",
                "<MaxOverride as std::iter::Iterator>::max",
                "max_override_case",
                "min_override_case",
            ]:
                self.assertIsNone(functions[name]["todo"], name)
            for name in ["item_case", "fold_case", "reduce_case"]:
                self.assertEqual(functions[name]["todo"], "concrete trait witness", name)

            blood = (port / "port.blood").read_text()
            self.assertIn("impl BaTrait_std_iter_Iterator<u32> for Stream", blood)
            self.assertIn("fn max(move arg0: Stream) -> Option<u32>", blood)
            self.assertIn("fn min(move arg0: Stream) -> Option<u32>", blood)
            self.assertNotIn("impl BaTrait_std_iter_Iterator<u32> for FoldOverride", blood)
            self.assertNotIn("impl BaTrait_std_iter_Iterator<u32> for ReduceOverride", blood)
            self.assertNotIn("impl BaTrait_std_iter_Iterator<baport.Item> for ItemStream", blood)
            with (port / "port.blood").open("a") as output:
                output.write(r'''
test "inherited iterator extrema" {
    assert max_run() == (1, .Some(3))
    assert min_run() == (1, .Some(2))
    assert max_empty() == (99, .None)
    assert max_after<Stream>(move Stream_new(1, 3)) == (1, .Some(3))
    assert min_after<Stream>(move Stream_new(1, 3)) == (1, .Some(2))
    assert max_after<Stream>(move Stream_new(3, 1)) == (99, .None)
    assert max_override_case() == (1, .Some(52))
    assert min_override_case() == (1, .Some(22))
    assert max_after<MaxOverride>(move MaxOverride { next: 1, stop: 3 }) == (1, .Some(52))
    assert min_after<MaxOverride>(move MaxOverride { next: 1, stop: 3 }) == (1, .Some(22))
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
