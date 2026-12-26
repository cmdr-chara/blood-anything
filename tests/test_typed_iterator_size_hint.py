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
pub struct Hinted { next: u32, stop: u32 }
impl Iterator for Hinted {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.next > self.stop { return None }
        let out = self.next;
        self.next += 1;
        Some(out)
    }
    fn size_hint(&self) -> (usize, Option<usize>) { (9, Some(9)) }
}
pub struct BadHinted { next: u32, stop: u32 }
impl Iterator for BadHinted {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.next > self.stop { return None }
        let out = self.next;
        self.next += 1;
        Some(out)
    }
    fn size_hint(&self) -> (usize, Option<usize>) { println!("hint"); (0, None) }
}
pub fn use_it<I: Iterator<Item = u32>>(mut it: I) -> ((usize, Option<usize>), Option<u32>) {
    it.next();
    let hint = it.size_hint();
    (hint, it.max())
}
pub fn default_case() -> ((usize, Option<usize>), Option<u32>) { use_it(Stream::new(1, 3)) }
pub fn override_case() -> ((usize, Option<usize>), Option<u32>) { use_it(Hinted { next: 1, stop: 3 }) }
pub fn bad_case() -> ((usize, Option<usize>), Option<u32>) { use_it(BadHinted { next: 1, stop: 3 }) }
'''

ORACLE_MAIN = r'''
fn main() {
    println!("{:?}", default_case());
    println!("{:?}", override_case());
    println!("{:?}", use_it(Stream::new(1, 3)));
    println!("{:?}", use_it(Hinted { next: 1, stop: 3 }));
    println!("{:?}", use_it(Stream::new(3, 1)));
}
'''

EXPECTED_ORACLE = [
    "((0, None), Some(3))",
    "((9, Some(9)), Some(3))",
    "((0, None), Some(3))",
    "((9, Some(9)), Some(3))",
    "((0, None), None)",
]


@unittest.skipUnless(installed(), "rustup toolchain or blood missing")
class TypedIteratorSizeHint(unittest.TestCase):
    def test_default_size_hint_witness(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "size_hint.rs"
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
                "<Hinted as std::iter::Iterator>::size_hint",
                "use_it",
                "default_case",
                "override_case",
            ]:
                self.assertIsNone(functions[name]["todo"], name)
            self.assertEqual(functions["bad_case"]["todo"], "concrete trait witness")

            blood = (port / "port.blood").read_text()
            self.assertIn("fn size_hint(arg0: Stream) -> (u64, Option<u64>) { (0u64, Option<u64>.None) }", blood)
            self.assertIn("fn size_hint(this: Hinted) -> (u64, Option<u64>) { Hinted_size_hint(this) }", blood)
            self.assertNotIn("impl BaTrait_std_iter_Iterator<u32> for BadHinted", blood)
            with (port / "port.blood").open("a") as output:
                output.write(r'''
test "default and overridden size_hint witnesses" {
    assert default_case() == ((0, .None), .Some(3))
    assert override_case() == ((9, .Some(9)), .Some(3))
    assert use_it<Stream>(move Stream_new(1, 3)) == ((0, .None), .Some(3))
    assert use_it<Hinted>(move Hinted { next: 1, stop: 3 }) == ((9, .Some(9)), .Some(3))
    assert use_it<Stream>(move Stream_new(3, 1)) == ((0, .None), .None)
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
