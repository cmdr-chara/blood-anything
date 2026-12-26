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
pub struct Wrap<I> { it: I, extra: u32 }
impl<I: Iterator> Iterator for Wrap<I> {
    type Item = I::Item;
    fn next(&mut self) -> Option<I::Item> { self.it.next() }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let (lo, hi) = self.it.size_hint();
        (lo + self.extra as usize, hi.map(|x| x + self.extra as usize))
    }
}

pub struct BadFoldWrap<I> { it: I }
impl<I: Iterator> Iterator for BadFoldWrap<I> {
    type Item = I::Item;
    fn next(&mut self) -> Option<I::Item> { self.it.next() }
    fn fold<B, F>(self, init: B, _f: F) -> B where F: FnMut(B, I::Item) -> B { init }
}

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
pub fn use_it<I: Iterator<Item = u32>>(mut it: I) -> ((usize, Option<usize>), Option<u32>) {
    let hint = it.size_hint();
    it.next();
    (hint, it.max())
}
pub fn count_use<I: Iterator<Item = u32>>(mut it: I) -> u64 {
    it.next();
    it.count() as u64
}
pub fn run() -> ((usize, Option<usize>), Option<u32>) {
    use_it(Wrap { it: Stream { next: 1, stop: 3 }, extra: 2 })
}
pub fn count_run() -> u64 {
    count_use(Wrap { it: Stream { next: 1, stop: 3 }, extra: 2 })
}
pub fn bad_count_run() -> u64 {
    count_use(BadFoldWrap { it: Stream { next: 1, stop: 3 } })
}
'''

ORACLE_MAIN = r'''
fn main() {
    println!("{:?}", run());
    println!("{:?}", use_it(Wrap { it: Stream { next: 1, stop: 3 }, extra: 2 }));
    println!("{:?}", use_it(Wrap { it: Stream { next: 4, stop: 3 }, extra: 0 }));
    println!("{:?}", count_run());
    println!("{:?}", count_use(Wrap { it: Stream { next: 1, stop: 3 }, extra: 2 }));
}
'''

EXPECTED_ORACLE = [
    "((2, None), Some(3))",
    "((2, None), Some(3))",
    "((0, None), None)",
    "2",
    "2",
]


@unittest.skipUnless(installed(), "rustup toolchain or blood missing")
class TypedGenericImplWitness(unittest.TestCase):
    def test_generic_impl_instantiated_as_concrete_witness(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "generic_impl.rs"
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
                "<Wrap<I> as std::iter::Iterator>::next",
                "<Wrap<I> as std::iter::Iterator>::size_hint",
                "use_it",
                "count_use",
                "run",
                "count_run",
            ]:
                self.assertIsNone(functions[name]["todo"], name)

            self.assertEqual(functions["bad_count_run"]["todo"], "concrete trait witness")

            blood = (port / "port.blood").read_text()
            self.assertIn("impl BaTrait_std_iter_Iterator<u32> for Wrap<Stream> {", blood)
            self.assertIn("Wrap_I__next<u32, Stream>(mut this)", blood)
            self.assertIn("Wrap_I__size_hint<u32, Stream>(this)", blood)
            self.assertIn("fn max(move arg0: Wrap<Stream>) -> Option<u32>", blood)
            self.assertIn("fn count(move arg0: Wrap<Stream>) -> u64", blood)
            self.assertNotIn("impl BaTrait_std_iter_Iterator<u32> for BadFoldWrap<Stream>", blood)
            with (port / "port.blood").open("a") as output:
                output.write(r'''
test "generic implementor witness" {
    assert run() == ((2, .None), .Some(3))
    assert use_it<Wrap<Stream>>(move Wrap<Stream> { it: Stream { next: 1, stop: 3 }, extra: 2 }) == ((2, .None), .Some(3))
    assert use_it<Wrap<Stream>>(move Wrap<Stream> { it: Stream { next: 4, stop: 3 }, extra: 0 }) == ((0, .None), .None)
    assert count_run() == 2
    assert count_use<Wrap<Stream>>(move Wrap<Stream> { it: Stream { next: 1, stop: 3 }, extra: 2 }) == 2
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
