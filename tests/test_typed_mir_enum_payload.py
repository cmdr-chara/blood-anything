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


DEP = r'''
pub struct NfaError {
    limit: Option<u64>,
}

impl NfaError {
    pub fn size_limit(&self) -> Option<u64> { self.limit }
}

pub enum BuildKind {
    Syntax { pid: u64, err: u8 },
    Nfa(NfaError),
    Other,
}

pub struct BuildError {
    kind: BuildKind,
}

impl BuildError {
    pub fn nfa(limit: Option<u64>) -> BuildError {
        BuildError { kind: BuildKind::Nfa(NfaError { limit }) }
    }
    pub fn syntax(pid: u64, err: u8) -> BuildError {
        BuildError { kind: BuildKind::Syntax { pid, err } }
    }
    pub fn size_limit(&self) -> Option<u64> {
        match self.kind {
            BuildKind::Nfa(ref err) => err.size_limit(),
            _ => None,
        }
    }
    pub fn pattern(&self) -> Option<u64> {
        match self.kind {
            BuildKind::Syntax { pid, .. } => Some(pid),
            _ => None,
        }
    }
}

pub enum HiddenPayload {
    One(*const u8),
    Two,
}

pub fn hidden_value(value: &HiddenPayload) -> u64 {
    match value {
        HiddenPayload::One(_) => 1,
        HiddenPayload::Two => 2,
    }
}

pub enum Slot<T> {
    Pair(T, u8),
    Empty,
}

pub fn pair<T>(value: T, tag: u8) -> Slot<T> { Slot::Pair(value, tag) }
pub fn empty<T>() -> Slot<T> { Slot::Empty }
pub fn first_or<T: Copy>(slot: &Slot<T>, fallback: T) -> T {
    match slot {
        Slot::Pair(value, _) => *value,
        Slot::Empty => fallback,
    }
}
'''

APP = r'''
use payloaddep::{BuildError, first_or, pair, empty};

pub fn nfa_limit(limit: u64) -> u64 {
    BuildError::nfa(Some(limit)).size_limit().unwrap_or(0)
}

pub fn syntax_limit() -> u64 {
    BuildError::syntax(7, 3).size_limit().unwrap_or(9)
}

pub fn syntax_pattern() -> u64 {
    BuildError::syntax(7, 3).pattern().unwrap_or(0)
}

pub fn hidden(value: &payloaddep::HiddenPayload) -> u64 {
    payloaddep::hidden_value(value)
}

pub fn pick<T: Copy>(value: T, tag: u8, fallback: T, full: bool) -> T {
    if full {
        first_or(&pair(value, tag), fallback)
    } else {
        first_or(&empty(), fallback)
    }
}
'''

ORACLE = r'''
fn main() {
    println!("{}|{}|{}", payloadapp::nfa_limit(42), payloadapp::syntax_limit(), payloadapp::syntax_pattern());
    println!("{}|{}", payloadapp::pick(5u32, 2, 9u32, true), payloadapp::pick(5u32, 2, 9u32, false));
    println!("{}|{}", payloadapp::pick(6u64, 3, 10u64, true), payloadapp::pick(6u64, 3, 10u64, false));
}
'''


def write_crate(root: Path, name: str, source: str, dependency: str = ""):
    crate = root / name
    (crate / "src").mkdir(parents=True)
    (crate / "Cargo.toml").write_text(
        f'[package]\nname="{name}"\nversion="0.1.0"\nedition="2021"\n{dependency}'
    )
    (crate / "src/lib.rs").write_text(source)
    return crate


@unittest.skipUnless(installed(), "pinned rust toolchain or blood is unavailable")
class MirEnumPayload(unittest.TestCase):
    def test_downcast_payload_projection(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            write_crate(root, "payloaddep", DEP)
            app = write_crate(
                root,
                "payloadapp",
                APP,
                '[dependencies]\npayloaddep={path="../payloaddep"}\n',
            )
            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["nfa_limit", "syntax_limit", "syntax_pattern", "pick"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertIsNotNone(items["hidden"]["todo"])

            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                '[package]\nname="oracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\npayloadapp={path="../payloadapp"}\n'
            )
            (oracle / "src/main.rs").write_text(ORACLE)
            rust = subprocess.run(
                ["cargo", "+" + TOOLCHAIN, "run", "--quiet"],
                cwd=oracle,
                capture_output=True,
                text=True,
            )
            self.assertEqual(rust.returncode, 0, rust.stdout + rust.stderr)
            self.assertEqual(rust.stdout.splitlines(), ["42|9|7", "5|9", "6|10"])

            (port / "behavior.blood").write_text('''namespace baport

test "enum payload projection" {
    assert nfa_limit(42u64) == 42u64
    assert syntax_limit() == 9u64
    assert syntax_pattern() == 7u64
    assert pick<u32>(5u32, 2u8, 9u32, true) == 5u32
    assert pick<u32>(5u32, 2u8, 9u32, false) == 9u32
    assert pick<u64>(6u64, 3u8, 10u64, true) == 6u64
    assert pick<u64>(6u64, 3u8, 10u64, false) == 10u64
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            self.assertTrue(json.loads(checked.stdout)["ok"])
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])
            tested = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(tested.returncode, 0, tested.stdout + tested.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", tested.stdout)


if __name__ == "__main__":
    unittest.main()
