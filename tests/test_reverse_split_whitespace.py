"""Differential tests for reversing direct split_whitespace iterators."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

SOURCE = r'''
pub fn reverse_words<'a>(text: &'a str) -> Vec<&'a str> {
    text.split_whitespace().rev().collect()
}

pub fn reverse_mapped<'a>(text: &'a str) -> Vec<&'a str> {
    text.split_whitespace().map(|word| word).rev().collect()
}
'''

ORACLE = SOURCE + r'''
fn texts(values: &[&str]) -> String {
    values.iter().map(|value| format!("{value:?}")).collect::<Vec<_>>().join(", ")
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}reverse split whitespace\u{22} {{");
    for (case, input) in [
        (0usize, "alpha beta gamma"),
        (1, "  alpha\t beta\n\ngamma  "),
        (2, ""),
        (3, "alpha\u{2003}beta alpha"),
    ] {
        let out = reverse_words(input);
        println!("    assert reverse_words({input:?}) == [{}]", texts(&out));
    }
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ReverseSplitWhitespace(unittest.TestCase):
    def test_reverse_split_whitespace_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "split_fixture.rs"
            fixture.write_text(SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, fixture, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["reverse_words"]["todo"])
            self.assertEqual(functions["reverse_mapped"]["todo"], "rev source")

            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            binary = root / "oracle-bin"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-O", "-o", binary],
                capture_output=True, text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            run = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr)
            (port / "split_test.blood").write_text(run.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check.db"), "check", "--json", "--all-errors"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "native.db"), "test", "split_test.blood", "--engine", "native"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
