import json
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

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
pub fn require_after_loop(mut n: u8, x: u8) -> u8 {
    while n > 0 { n -= 1; }
    assert!(x < 10, "bad value {}", x);
    x
}

pub fn finite_loop(mut n: u8) -> u8 {
    while n > 0 {
        n = n.wrapping_add(1);
        if n == 0 { break }
    }
    n
}

pub fn write_before_panic(mut n: u8, out: &mut u8, x: u8) -> u8 {
    while n > 0 { n -= 1; }
    if x >= 10 {
        *out += 1;
        panic!("bad value {}", x);
    }
    x
}

pub fn sat_after_loop(mut n: u8, x: u8, y: u8) -> u8 {
    while n > 0 { n -= 1; }
    x.saturating_sub(y)
}
'''

APP = r'''
pub fn app_require(n: u8, x: u8) -> u8 { divdep::require_after_loop(n, x) }
pub fn app_finite(n: u8) -> u8 { divdep::finite_loop(n) }
pub fn app_write_before_panic(n: u8, out: &mut u8, x: u8) -> u8 { divdep::write_before_panic(n, out, x) }
pub fn app_sat(n: u8, x: u8, y: u8) -> u8 { divdep::sat_after_loop(n, x, y) }
'''

ORACLE = r'''
fn main() {
    println!("require={}", divapp::app_require(3, 9));
    println!("finite={}", divapp::app_finite(255));
    println!("sat_less={}", divapp::app_sat(2, 3, 9));
    println!("sat_eq={}", divapp::app_sat(2, 9, 9));
    println!("sat_more={}", divapp::app_sat(2, 10, 9));
    println!("sat_max={}", divapp::app_sat(2, u8::MAX, 1));
}
'''

BLOOD_TEST = r'''
test "mir divergence and saturating sub" {
    assert app_require(3u8, 9u8) == 9u8
    assert app_finite(255u8) == 0u8
    assert app_sat(2u8, 3u8, 9u8) == 0u8
    assert app_sat(2u8, 9u8, 9u8) == 0u8
    assert app_sat(2u8, 10u8, 9u8) == 1u8
    assert app_sat(2u8, 255u8, 1u8) == 254u8
}
'''

PANIC_TEST = r'''
test "inert panic branch traps" {
    let _ = app_require(3u8, 10u8)
}
'''


def write_crate(root: Path, name: str, source: str, extra: str = ""):
    crate = root / name
    (crate / "src").mkdir(parents=True)
    (crate / "Cargo.toml").write_text(
        f'[package]\nname="{name}"\nversion="0.1.0"\nedition="2021"\n[workspace]\n{extra}'
    )
    (crate / "src/lib.rs").write_text(source)
    return crate


@unittest.skipUnless(installed(), "pinned rust toolchain or blood is unavailable")
class TypedMirDivergenceSaturating(unittest.TestCase):
    def test_divergence_pruning_and_saturating_sub(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            write_crate(root, "divdep", DEP)
            app = write_crate(root, "divapp", APP, '[dependencies]\ndivdep={path="../divdep"}\n')

            oracle_crate = root / "oracle"
            (oracle_crate / "src").mkdir(parents=True)
            (oracle_crate / "Cargo.toml").write_text(
                '[package]\nname="oracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\ndivapp={path="../divapp"}\n'
            )
            (oracle_crate / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.run(
                ["cargo", "+" + TOOLCHAIN, "run", "--quiet", "--manifest-path", oracle_crate / "Cargo.toml"],
                check=True, capture_output=True, text=True,
            ).stdout
            self.assertEqual(
                oracle.splitlines(),
                ["require=9", "finite=0", "sat_less=0", "sat_eq=0", "sat_more=1", "sat_max=254"],
            )

            port = root / "port"
            translated = subprocess.run(
                [*CLI, app / "Cargo.toml", port], cwd=ROOT,
                capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in ("app_require", "app_finite", "app_sat"):
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertIsNotNone(items["app_write_before_panic"]["todo"])

            blood = (port / "port.blood").read_text()
            self.assertIn("assert false", blood)
            self.assertNotIn("fn app_write_before_panic", blood)
            (port / "port.blood").write_text(blood + BLOOD_TEST)
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-store"],
                cwd=port, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout).get("diagnostics", []), [])
            test = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-store"],
                cwd=port,
                env={"PATH": subprocess.os.environ["PATH"], "BLOOD_NO_VERDICT_CACHE": "1"},
                capture_output=True, text=True,
            )
            self.assertEqual(test.returncode, 0, test.stdout + test.stderr)
            self.assertIn("executed=1 passed=1", test.stdout)

            panic_port = root / "panicport"
            panic_port.mkdir()
            (panic_port / "package.blood").write_text((port / "package.blood").read_text())
            (panic_port / "port.blood").write_text(blood + PANIC_TEST)
            trapped = subprocess.run(
                ["blood", "test", "inert panic branch traps", "--engine", "native", "--db", root / "panic-store"],
                cwd=panic_port,
                env={"PATH": subprocess.os.environ["PATH"], "BLOOD_NO_VERDICT_CACHE": "1"},
                capture_output=True, text=True,
            )
            self.assertNotEqual(trapped.returncode, 0, trapped.stdout + trapped.stderr)


if __name__ == "__main__":
    unittest.main()
