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
#[path="/home/ubuntu/repos/clones/itertools/src/repeatn.rs"]
mod repeatn;
use repeatn::repeat_n;
pub struct Track(pub u32);
impl Clone for Track {
    fn clone(&self) -> Self { Track(self.0 + 10) }
}
pub fn manual_clone_probe(n: i32) -> u64 {
    let count = (n as usize) % 5;
    let it = repeat_n(Track(3), count);
    it.fold(0u64, |acc, x| acc * 100 + x.0 as u64)
}
#[derive(Clone)]
pub struct Token(pub u32);
pub fn derived_clone_probe(n: i32) -> u64 {
    let count = (n as usize) % 5;
    let it = repeat_n(Token(4), count);
    it.fold(1u64, |acc, x| acc * 10 + x.0 as u64)
}
pub fn effect_probe(n: i32) -> u64 {
    let count = (n as usize) % 5;
    let it = repeat_n(3u32, count);
    let mut calls = 0u64;
    let out = it.fold(0u64, |acc, x| {
        calls += 1;
        acc * 10 + x as u64
    });
    out * 100 + calls
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class RepeatNFold(unittest.TestCase):
    def translate(self, source, target, *extra):
        result = subprocess.run(
            [*CLI, source, target, *extra],
            capture_output=True,
            text=True,
            env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19"},
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def native(self, port, name, text):
        test = port / name
        test.write_text(text)
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port / (name + ".db"), test],
            cwd=port,
            capture_output=True,
            text=True,
            env={
                **os.environ,
                "BLOOD_CC": "/usr/bin/clang-19",
                "BLOOD_NO_VERDICT_CACHE": "1",
            },
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("executed=1 passed=1", result.stdout)

    def test_self_pattern_reborrowed_fnmut_and_real_oracle(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "input.rs"
            fixture.write_text(SOURCE)
            port = root / "fixture-port"
            self.translate(fixture, port, "--verify", "--edges")
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["<repeatn::RepeatN<A> as std::iter::Iterator>::fold"]["todo"])
            self.assertIsNone(functions["<repeatn::RepeatN<A> as std::iter::DoubleEndedIterator>::rfold"]["todo"])
            self.assertEqual(functions["manual_clone_probe"]["todo"], "standard trait witness")
            self.assertEqual(functions["derived_clone_probe"]["todo"], "standard trait witness")
            self.assertEqual(report["verified_symbols"], ["effect_probe"])
            self.assertEqual(report["verified_samples"], 32)

            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + r'''
fn main() {
    for n in [-1, 0, 1, 2, 3, 42] {
        println!("{}", effect_probe(n));
    }
}
''')
            binary = root / "oracle-bin"
            build = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(build.returncode, 0, build.stderr)
            rust = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(rust.returncode, 0, rust.stderr)
            self.assertEqual(rust.stdout.split(), ["0", "0", "301", "3302", "33303", "3302"])

            crate_port = root / "itertools-port"
            self.translate(Path("/home/ubuntu/repos/clones/itertools/Cargo.toml"), crate_port)
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "itertools-check.db"],
                cwd=crate_port,
                capture_output=True,
                text=True,
                env={**os.environ, "BLOOD_CC": "/usr/bin/clang-19"},
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            text = (crate_port / "port.blood").read_text()
            self.assertIn("pub fn repeatn__RepeatN_A__fold<A: BaTrait_std_clone_Clone, B>", text)
            self.assertIn("f(move baAcc45, move baMapped47)", text)
            self.native(
                crate_port,
                "repeat_direct_test.blood",
                '''test "direct generic RepeatN fold" {
    let it = baport.repeat_n<u32>(3u32, 3u64)
    assert baport.repeatn__RepeatN_A__fold<u32, u64>(move it, 0u64, { (move acc: u64, move x: u32) -> u64 => acc * 10u64 + x.to_u64() }) == 333u64
    let one = baport.repeat_n<u32>(7u32, 1u64)
    assert baport.repeatn__RepeatN_A__fold<u32, u64>(move one, 2u64, { (move acc: u64, move x: u32) -> u64 => acc * 10u64 + x.to_u64() }) == 27u64
    let zero = baport.repeat_n<u32>(9u32, 0u64)
    assert baport.repeatn__RepeatN_A__fold<u32, u64>(move zero, 5u64, { (move acc: u64, move x: u32) -> u64 => acc * 10u64 + x.to_u64() }) == 5u64
    let rev = baport.repeat_n<u32>(4u32, 2u64)
    assert baport.repeatn__RepeatN_A__rfold<u32, u64>(move rev, 1u64, { (move acc: u64, move x: u32) -> u64 => acc * 10u64 + x.to_u64() }) == 144u64
}
''',
            )
            self.native(
                crate_port,
                "repeat_effect_test.blood",
                '''test "direct generic RepeatN fold effects" {
    let calls = 0u64
    let it = baport.repeat_n<u32>(3u32, 3u64)
    assert baport.repeatn__RepeatN_A__fold<u32, u64>(move it, 0u64, { (move acc: u64, move x: u32) -> u64 => { calls += 1u64; acc * 10u64 + x.to_u64() } }) == 333u64
    assert calls == 3u64
}
''',
            )


if __name__ == "__main__":
    unittest.main()
