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
pub struct Wrap { iter: Stream, extra: bool }
impl Iterator for Wrap {
    type Item = u32;
    fn next(&mut self) -> Option<u32> { self.iter.next() }
    fn count(self) -> usize { self.iter.count() + usize::from(self.extra) }
}
pub fn count_it<I: Iterator<Item = u32>>(it: I) -> u64 { it.count() as u64 }
pub fn count_run() -> u64 { count_it(Wrap { iter: Stream { next: 1, stop: 2 }, extra: true }) }
pub fn empty_count() -> u64 { count_it(Wrap { iter: Stream { next: 3, stop: 2 }, extra: true }) }
pub fn into_iter_run() -> (Option<u32>, u64) {
    let stream = Stream { next: 1, stop: 2 };
    let mut iter = stream.into_iter();
    let first = iter.next();
    (first, iter.count() as u64)
}
pub fn into_iter_generic<I: IntoIterator<IntoIter = Stream, Item = u32>>(input: I) -> u64 {
    let iter = input.into_iter();
    iter.count() as u64
}
pub fn generic_run() -> u64 { into_iter_generic(Stream { next: 1, stop: 2 }) }
pub fn make_stream(effects: &mut u32) -> Stream {
    *effects += 1;
    Stream { next: 1, stop: 2 }
}
pub fn effectful_into(effects: &mut u32) -> (u32, u64) {
    let stream = make_stream(effects);
    let iter = stream.into_iter();
    (*effects, iter.count() as u64)
}
'''

ORACLE_MAIN = r'''
fn main() {
    println!("{}", Wrap { iter: Stream { next: 1, stop: 2 }, extra: true }.count());
    println!("{}", Wrap { iter: Stream { next: 3, stop: 2 }, extra: true }.count());
    println!("{:?}", into_iter_run());
    println!("{}", generic_run());
    println!("{}", into_iter_generic(Stream { next: 1, stop: 2 }));
    let mut effects = 0;
    println!("{:?}", effectful_into(&mut effects));
    println!("{}", effects);
}
'''

EXPECTED_ORACLE = ["3", "1", "(Some(1), 1)", "2", "2", "(1, 2)", "1"]


@unittest.skipUnless(installed(), "rustup toolchain or blood missing")
class TypedIntoIteratorArithmetic(unittest.TestCase):
    def test_identity_witness_and_single_evaluation_arithmetic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "into_iter.rs"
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
                "<Wrap as std::iter::Iterator>::count",
                "into_iter_run",
                "into_iter_generic",
                "generic_run",
                "effectful_into",
            ]:
                self.assertIsNone(functions[name]["todo"], name)
            # A whole Wrap source still cannot be used as a slice-like iterator
            # witness. The negative result is preferable to an incomplete one.
            self.assertEqual(functions["count_run"]["todo"], "iterator source Wrap")
            self.assertEqual(functions["empty_count"]["todo"], "iterator source Wrap")

            blood = (port / "port.blood").read_text()
            self.assertIn("impl BaTrait_std_iter_IntoIterator<u32, Stream> for Stream", blood)
            self.assertIn("fn into_iter(move arg0: Stream) -> Stream { arg0 }", blood)
            self.assertIn("pub fn into_iter_generic<I: BaTrait_std_iter_IntoIterator<u32, Stream>>(move input: I) -> u64", blood)
            with (port / "port.blood").open("a") as output:
                output.write(r'''
test "identity into iterator and single evaluation arithmetic" {
    assert Wrap_count(move Wrap { iter: Stream { next: 1, stop: 2 }, extra: true }) == 3
    assert Wrap_count(move Wrap { iter: Stream { next: 3, stop: 2 }, extra: true }) == 1
    assert into_iter_run() == (.Some(1), 1)
    assert generic_run() == 2
    assert into_iter_generic<Stream>(move Stream { next: 1, stop: 2 }) == 2
    let effects: u32 = 0
    assert effectful_into(mut effects) == (1, 2)
    assert effects == 1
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
