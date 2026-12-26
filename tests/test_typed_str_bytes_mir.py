import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (ROOT / "skills/blood-anything/rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedStrBytesMir(unittest.TestCase):
    def test_shared_str_byte_view_in_external_machine(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dep = root / "dep"
            app = root / "app"
            (dep / "src").mkdir(parents=True)
            (app / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text(
                '[package]\nname = "strbytesdep"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (dep / "src/lib.rs").write_text(r'''
pub fn first(s: &str) -> u8 {
    let bytes = s.as_bytes();
    bytes[0]
}
pub fn second_or_len(s: &str) -> u8 {
    let bytes = s.as_bytes();
    if bytes.len() > 1 { bytes[1] } else { bytes.len() as u8 }
}
''')
            (app / "Cargo.toml").write_text(
                '[package]\nname = "strbytesapp"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\nstrbytesdep = { path = "../dep" }\n'
            )
            (app / "src/lib.rs").write_text(r'''
pub fn literal_probe() -> u8 { strbytesdep::first("é") }
pub fn ascii_probe() -> u8 { strbytesdep::second_or_len("az") }
pub fn effect_probe(calls: &mut u64) -> u8 {
    strbytesdep::first({ *calls += 1; "界" })
}
''')
            (app / "src/main.rs").write_text(r'''
use strbytesapp::{ascii_probe, effect_probe, literal_probe};
fn main() {
    assert_eq!(literal_probe(), 0xc3);
    assert_eq!(ascii_probe(), b'z');
    let mut calls = 0u64;
    assert_eq!(effect_probe(&mut calls), 0xe7);
    assert_eq!(calls, 1);
}
''')
            subprocess.run(["cargo", "run", "--quiet"], cwd=app, check=True)
            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port, "--rustc"], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["literal_probe", "ascii_probe", "effect_probe"]:
                self.assertIsNone(items[name]["todo"], name)
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors"], cwd=port,
                check=True, capture_output=True, text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            (port / "behavior.blood").write_text('''namespace baport

test "external mir str byte view" {
    assert literal_probe() == 195u8
    assert ascii_probe() == 122u8
    let calls: u64 = 0
    assert effect_probe(mut calls) == 231u8
    assert calls == 1u64
}
''')
            db = root / "test.db"
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", db, "--json"],
                cwd=port, check=True, capture_output=True, text=True, env={
                    **dict(), **__import__("os").environ, "BLOOD_NO_VERDICT_CACHE": "1"
                },
            )
            data = json.loads(result.stdout)
            self.assertEqual(data["executed"], 1)
            self.assertEqual(data["passed"], 1)


if __name__ == "__main__":
    unittest.main()
