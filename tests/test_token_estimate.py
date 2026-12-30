import json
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
KEPT = "pub fn twice(n: u32) -> u32 { n.wrapping_mul(2) }\n"
BLOCKED = "pub fn sum(p: *const u32, n: usize) -> u32 { unsafe { std::ptr::read_volatile(p.add(n)) } }\n"


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TokenEstimate(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, name, text, *flags):
        source = self.root / name
        source.parent.mkdir(parents=True, exist_ok=True)
        source.write_text(text)
        if flags:
            source = source.parent.parent / "Cargo.toml"
            source.write_text('[package]\nname = "tiny"\nversion = "0.1.0"\nedition = "2021"\n')
        output = self.root / (name.replace("/", "_") + "_out")
        run = subprocess.run([*CLI, *flags, source, output], check=True, capture_output=True, text=True)
        report = json.loads((output / "translation.json").read_text())
        self.assertEqual(json.loads(run.stdout.splitlines()[-1])["tokens"], report["tokens"])
        for kind in ("functions", "derived", "instances"):
            self.assertFalse(any("source" in item for item in report[kind]))
        return report

    def test_blocked_functions_do_not_count(self):
        alone = self.translate("alone.rs", KEPT)["tokens"]
        mixed = self.translate("mixed.rs", KEPT + BLOCKED)
        self.assertEqual(mixed["blocked"], 1)
        self.assertEqual(mixed["tokens"], alone)
        self.assertGreater(alone["rust_read"], 0)
        self.assertGreater(alone["blood_written"], 0)
        self.assertEqual(alone["estimated_saved"], alone["rust_read"] + alone["blood_written"])
        self.assertIn("estimate", alone["note"])

    def test_nothing_translated_saves_nothing(self):
        self.assertEqual(self.translate("none.rs", BLOCKED)["tokens"]["estimated_saved"], 0)

    def test_workspace_reports_the_same_estimate_fields(self):
        report = self.translate("tiny/src/lib.rs", KEPT + BLOCKED, "--workspace")
        self.assertGreater(report["tokens"]["estimated_saved"], 0)


if __name__ == "__main__":
    unittest.main()
