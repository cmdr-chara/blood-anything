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
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]
SKILL = ROOT / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


HASH_SOURCE = r'''
#![feature(hasher_prefixfree_extras)]
use std::hash::{Hash, Hasher};
pub fn probe<H: Hasher>(s: &str, state: &mut H) {
    s.hash(state)
}
pub fn probe_u64<H: Hasher>(state: &mut H) {
    42u64.hash(state)
}
'''

ORACLE = HASH_SOURCE + r'''
#[derive(Default)]
struct Tape {
    pieces: usize,
    seen: String,
    numbers: u64,
}
impl Hasher for Tape {
    fn finish(&self) -> u64 { 0 }
    fn write(&mut self, bytes: &[u8]) {
        panic!("default write must not be used: {bytes:?}")
    }
    fn write_str(&mut self, piece: &str) {
        self.pieces += 1;
        self.seen = piece.to_owned();
    }
    fn write_u64(&mut self, value: u64) {
        self.numbers += value;
    }
}
fn run(s: &str) -> (usize, String) {
    let mut tape = Tape::default();
    probe(s, &mut tape);
    (tape.pieces, tape.seen)
}
fn main() {
    assert_eq!(run(""), (1, String::new()));
    assert_eq!(run("abc"), (1, "abc".to_owned()));
    assert_eq!(run("é🦀"), (1, "é🦀".to_owned()));
    let mut tape = Tape::default();
    probe_u64(&mut tape);
    assert_eq!(tape.numbers, 42);
}
'''

TEMP_SOURCE = r'''
#![feature(hasher_prefixfree_extras)]
use std::hash::{Hash, Hasher};
#[derive(Default)]
pub struct Tape;
impl Hasher for Tape {
    fn finish(&self) -> u64 { 0 }
    fn write(&mut self, _: &[u8]) {}
}
pub fn temp() {
    "x".hash(&mut Tape)
}
'''


@unittest.skipUnless(installed(), "pinned rust toolchain or blood is unavailable")
class TypedHashStr(unittest.TestCase):
    def test_str_hash_dispatches_mutable_write_str(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "hash.rs"
            source.write_text(HASH_SOURCE)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            binary = root / "oracle-bin"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", binary],
                check=True,
            )
            subprocess.run([binary], check=True)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertIsNone(report["functions"][0]["todo"])
            blood = (port / "port.blood").read_text()
            trait = re.search(r"pub trait (BaTrait_\w*hash_Hasher)", blood).group(1)
            self.assertIn(f"probe<H: {trait}>", blood)
            self.assertIn("fn write_str(mut arg0: Self, arg1: str) -> ()", blood)
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            (port / "behavior.blood").write_text(f'''namespace baport

struct Tape {{ pieces: u64, seen: str, numbers: u64 }}
impl {trait} for Tape {{
    fn write_str(mut arg0: Self, arg1: str) -> () {{
        arg0.pieces += 1
        arg0.seen = arg1.clone()
    }}
    fn write_u64(mut arg0: Self, arg1: u64) -> () {{
        arg0.numbers += arg1
    }}
}}

test "str hash uses the mutable write_str override" {{
    let tape = Tape {{ pieces: 0, seen: "", numbers: 0 }}
    probe<Tape>("é🦀", mut tape)
    assert tape.pieces == 1
    assert tape.seen == "é🦀"
    probe<Tape>("abc", mut tape)
    assert tape.pieces == 2
    assert tape.seen == "abc"
    probe<Tape>("", mut tape)
    assert tape.pieces == 3
    assert tape.seen == ""
    probe_u64<Tape>(mut tape)
    assert tape.numbers == 42
}}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            db = root / "native" / "native.db"
            db.parent.mkdir()
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(db)],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=1 passed=1", result.stdout + result.stderr)

    def test_mutable_temporary_hash_state_is_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "temp.rs"
            source.write_text(TEMP_SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["temp"]["todo"], "method std::hash::Hash::hash")
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])


if __name__ == "__main__":
    unittest.main()
