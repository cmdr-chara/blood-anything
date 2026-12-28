"""Regression: witness-guided instance seeding must skip associated
constants and projections - seeding their DefIds queries fn_sig on a
constant and panics (imageproc CHANNEL_COUNT)."""

import json
import subprocess
import tempfile
import unittest
from pathlib import Path

CLI = [
    "python3",
    "/tmp/ba-extwit/skills/blood-anything/scripts/ba.py",
    "translate",
    "--rustc",
]


class ConstantSeeding(unittest.TestCase):
    def test_trait_with_associated_constant_translates(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "out"
            run = subprocess.run(
                CLI + ["/tmp/cstfix/app/Cargo.toml", str(out)],
                capture_output=True, timeout=280,
            )
            self.assertTrue(
                (out / "translation.json").exists(),
                f"translation must not panic: {run.stderr[-200:]}",
            )
            data = json.loads((out / "translation.json").read_text())
            probe = next((f for f in data["functions"] if f["name"] == "probe"), None)
            self.assertIsNotNone(probe)


if __name__ == "__main__":
    unittest.main()
