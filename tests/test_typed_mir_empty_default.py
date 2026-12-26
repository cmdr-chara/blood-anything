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


DEP_SOURCE = r'''
use std::sync::Arc;

#[derive(Clone)]
pub struct Prefilter {
    imp: Arc<dyn Fn() + Send + Sync>,
}

#[derive(Clone, Default)]
pub struct Config {
    nfa: Option<Option<u64>>,
    cache: Option<u64>,
    hidden: Option<Option<Prefilter>>,
}

impl Config {
    pub fn new() -> Config {
        Config::default().nfa_limit(Some(10)).cache_capacity(2)
    }
    pub fn plain_default() -> Config {
        Config::default()
    }
    pub fn nfa_limit(self, limit: Option<u64>) -> Config {
        Config { nfa: Some(limit), ..self }
    }
    pub fn cache_capacity(self, limit: u64) -> Config {
        Config { cache: Some(limit), ..self }
    }
    pub fn values(&self) -> (u64, u64) {
        (self.nfa.unwrap_or(None).unwrap_or(0), self.cache.unwrap_or(0))
    }
    pub fn hide_outer(self) -> Config {
        Config { hidden: Some(None), ..self }
    }
}

pub struct Dropper;
impl Drop for Dropper {
    fn drop(&mut self) {}
}

pub fn overwrite_dropper() -> Dropper {
    let mut value = Dropper;
    value = Dropper;
    value
}
'''

APP_SOURCE = r'''
use partialdep::Config;

pub struct Holder {
    cfg: Config,
    count: u64,
}

pub fn make_holder() -> Holder {
    Holder { cfg: Config::new(), count: 0 }
}

pub fn holder_values(holder: &Holder) -> (u64, u64, u64) {
    let (a, b) = holder.cfg.values();
    (a, b, holder.count)
}

pub fn defaults() -> (u64, u64, u64, u64) {
    let custom = Config::new();
    let plain = Config::plain_default();
    let (a, b) = custom.values();
    let (c, d) = plain.values();
    (a, b, c, d)
}

pub fn instantiate<T: Copy>(x: T) -> (T, (u64, u64)) {
    let cfg = Config::new();
    (x, cfg.values())
}

pub fn hide() -> Config {
    Config::new().hide_outer()
}

pub fn overwrite() -> u64 {
    let _ = partialdep::overwrite_dropper();
    1
}
'''

ORACLE = r'''
fn main() {
    println!("{:?}", partialapp::defaults());
    println!("{:?}", partialapp::instantiate(7u32));
    println!("{:?}", partialapp::instantiate('é'));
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
class MirEmptyDefault(unittest.TestCase):
    def test_empty_hidden_default_and_initial_assignment(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            write_crate(root, "partialdep", DEP_SOURCE)
            app = write_crate(
                root,
                "partialapp",
                APP_SOURCE,
                '[dependencies]\npartialdep={path="../partialdep"}\n',
            )
            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["defaults"]["todo"])
            self.assertIsNone(items["instantiate"]["todo"])
            self.assertIsNotNone(items["hide"]["todo"])
            self.assertIsNotNone(items["overwrite"]["todo"])

            runner = root / "runner.rs"
            runner.write_text(ORACLE)
            cargo = root / "oracle"
            (cargo / "src").mkdir(parents=True)
            (cargo / "Cargo.toml").write_text(
                '[package]\nname="oracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\npartialapp={path="../partialapp"}\npartialdep={path="../partialdep"}\n'
            )
            (cargo / "src/main.rs").write_text(ORACLE)
            built = subprocess.run(
                ["cargo", "+nightly-2026-10-01", "run", "--quiet"],
                cwd=cargo,
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            lines = built.stdout.splitlines()
            self.assertEqual(lines, ["(10, 2, 0, 0)", "(7, (10, 2))", "('é', (10, 2))"])

            (port / "behavior.blood").write_text('''namespace baport

test "empty hidden defaults" {
    assert defaults() == (10u64, 2u64, 0u64, 0u64)
    assert instantiate<u32>(7u32) == (7u32, (10u64, 2u64))
    assert instantiate<u64>(233u64) == (233u64, (10u64, 2u64))
    assert holder_values(make_holder()) == (10u64, 2u64, 0u64)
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
            tested = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(tested.returncode, 0, tested.stdout + tested.stderr)
            self.assertIn("executed=1 passed=1", tested.stdout)


if __name__ == "__main__":
    unittest.main()
