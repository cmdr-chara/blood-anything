"""Direct semantics and conservative negatives for itertools::Itertools::join."""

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
ITERTOOLS = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", Path.home() / "repos/clones/itertools"))

LIB_RS = r'''
use itertools::Itertools;

pub fn words(n: u32) -> String {
    let xs = vec!["a".to_string(), "bc".to_string(), "def".to_string()];
    let take = (n % 4) as usize;
    xs.iter().take(take).map(|s| s.clone()).join(if n % 2 == 0 { "," } else { ";" })
}

pub fn effect(n: u32) -> u32 {
    let mut calls = 0;
    let xs = vec!["a".to_string(), "b".to_string(), "c".to_string()];
    let joined = xs.iter().map(|s| s.clone()).join({ calls += 1; if n % 2 == 0 { "," } else { "--" } });
    calls + joined.len() as u32
}

pub fn stored() -> String {
    let mut it = vec!["a".to_string(), "b".to_string()].into_iter();
    let first = it.join(",");
    format!("{first}:{}", it.count())
}

pub fn reborrowed() -> String {
    let mut it = vec!["a".to_string(), "b".to_string()].into_iter();
    let first = (&mut it).map(|x| x).join(",");
    format!("{first}:{}", it.count())
}

struct Word;
impl core::fmt::Display for Word {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result { f.write_str("w") }
}
pub fn custom_item() -> String {
    [Word].iter().map(|_| Word).join(",")
}

struct CustomIt;
impl Iterator for CustomIt {
    type Item = String;
    fn next(&mut self) -> Option<String> { None }
}
pub fn custom_iterator() -> String {
    CustomIt.map(|x| x).join(",")
}
'''


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
        and (ITERTOOLS / "Cargo.toml").is_file()
    )


@unittest.skipUnless(installed(), "requires Blood, pinned rustc-dev and the itertools checkout")
class ItertoolsJoin(unittest.TestCase):
    def test_join_text_semantics_and_negatives(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text(
                '[package]\nname="joinprobe"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(ITERTOOLS.resolve()))} }}\n'
            )
            (crate / "src/lib.rs").write_text(LIB_RS)
            (crate / "src/main.rs").write_text(r'''
fn main() {
    println!("namespace baport");
    println!("test \u{22}itertools join text\u{22} {{");
    for n in [0u32, 1, 2, 3, 4, 5, 8] {
        println!(
            "    assert words({}u32) == {:?}",
            n,
            joinprobe::words(n)
        );
        println!(
            "    assert effect({}u32) == {}u32",
            n,
            joinprobe::effect(n)
        );
    }
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=crate,
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            translated = subprocess.run(
                [*CLI, crate / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["words"]["todo"])
            self.assertIsNone(items["effect"]["todo"])
            self.assertEqual(items["stored"]["todo"], "itertools join iterator state")
            self.assertEqual(items["reborrowed"]["todo"], "itertools join iterator state")
            self.assertEqual(items["custom_item"]["todo"], "itertools join item")
            self.assertEqual(items["custom_iterator"]["todo"], "itertools join size hint")

            (port / "join_test.blood").write_text(oracle.stdout)
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "join_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
