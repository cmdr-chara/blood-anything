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

SOURCE = r'''
pub struct Owned {
    pub score: u64,
    pub values: Vec<u64>,
}

fn consume(item: Owned) -> u64 {
    item.score + item.values.len() as u64
}

pub fn or_move(
    left: Option<(Owned, Owned)>,
    right: Option<(Owned, Owned)>,
    pick: bool,
) -> u64 {
    match (left, right) {
        (Some((a, b)), None) | (None, Some((a, b))) if pick => consume(a) + consume(b),
        (zx, zy) => {
            if zx.is_some() {
                90
            } else if zy.is_some() {
                80
            } else {
                70
            }
        }
    }
}

pub fn caller(left: Option<(Owned, Owned)>, right: Option<(Owned, Owned)>) -> u64 {
    or_move(left, right, true)
}
'''

NEGATIVE = r'''
pub struct LoudDrop(pub u64);
impl Drop for LoudDrop {
    fn drop(&mut self) {}
}

pub fn drop_or(x: Option<(LoudDrop, LoudDrop)>, y: Option<(LoudDrop, LoudDrop)>) -> u8 {
    match (x, y) {
        (Some((a, _b)), None) | (None, Some((a, _b))) => a.0 as u8,
        _ => 0,
    }
}

pub fn array_or(x: [u8; 2]) -> u8 {
    match x {
        [a, 0] | [0, a] => a,
        _ => 0,
    }
}

pub fn mut_or(x: Option<(u8, u8)>) -> u8 {
    match x {
        Some((mut a, _)) | Some((_, mut a)) => {
            a += 1;
            a
        }
        None => 0,
    }
}
'''

ORACLE_MAIN = r'''
fn owned(score: u64, len: u64) -> Owned {
    Owned { score, values: vec![0; len as usize] }
}
fn pair(a: u64, alen: u64, b: u64, blen: u64) -> Option<(Owned, Owned)> {
    Some((owned(a, alen), owned(b, blen)))
}
fn main() {
    println!("lefttrue {}", or_move(pair(1, 2, 4, 1), None, true));
    println!("leftfalse {}", or_move(pair(1, 2, 4, 1), None, false));
    println!("righttrue {}", or_move(None, pair(1, 2, 4, 1), true));
    println!("rightfalse {}", or_move(None, pair(1, 2, 4, 1), false));
    println!("none {}", or_move(None, None, false));
    println!("caller {}", caller(pair(2, 3, 5, 1), None));
}
'''


def installed():
    return shutil.which("rustup") and shutil.which("blood") and shutil.which("cargo") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


def owned(score, length):
    values = ",".join(["0u64"] * length)
    return "Owned { score: %du64, values: [%s] }" % (score, values)


def pair(a, alen, b, blen):
    return f"Option<(Owned, Owned)>.Some(({owned(a, alen)},{owned(b, blen)}))"


NONE = "Option<(Owned, Owned)>.None"


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class OrPatternMoves(unittest.TestCase):
    def translate(self, source_text, root, name="input.rs"):
        source = root / name
        source.write_text(source_text)
        port = root / (name + "-port")
        result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return port

    def test_noncopy_or_pattern_move_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = self.translate(SOURCE, root)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["or_move"]["todo"])
            self.assertIsNone(items["caller"]["todo"])

            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle-bin"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = dict(line.split() for line in subprocess.check_output([binary], text=True).splitlines())
            left = pair(1, 2, 4, 1)
            caller_left = pair(2, 3, 5, 1)
            test_file = port / "or_move_test.blood"
            test_file.write_text(f'''namespace baport

test "or pattern moves" {{
    assert or_move({left}, {NONE}, true) == {rows['lefttrue']}u64
    assert or_move({left}, {NONE}, false) == {rows['leftfalse']}u64
    assert or_move({NONE}, {left}, true) == {rows['righttrue']}u64
    assert or_move({NONE}, {left}, false) == {rows['rightfalse']}u64
    assert or_move({NONE}, {NONE}, false) == {rows['none']}u64
    assert caller({caller_left}, {NONE}) == {rows['caller']}u64
}}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", test_file.name],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)

    def test_destructors_arrays_and_mutable_alternatives_stay_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = self.translate(NEGATIVE, root, "negative.rs")
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(items["drop_or"]["todo"], "unsupported item LoudDrop")
            self.assertEqual(items["array_or"]["todo"], "pattern")
            self.assertEqual(items["mut_or"]["todo"], "mutable alternative pattern binding")


if __name__ == "__main__":
    unittest.main()
