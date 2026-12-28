"""Regression check that seam selection remains conservative while unordered."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, installed

SELECT_TODO = "method core::slice::<impl [T]>::select_nth_unstable_by"


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocLowestSeams(unittest.TestCase):
    def test_lowest_energy_seams_stay_conservative(self):
        checkout = IMAGEPROC.resolve()
        seam = (checkout / "src/seam_carving.rs").read_text()
        self.assertIn("select_nth_unstable_by", seam)
        with tempfile.TemporaryDirectory() as temporary:
            port = Path(temporary) / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(
                items["seam_carving__VerticalSeams_lowest_energy_seams"]["todo"],
                SELECT_TODO,
            )
            self.assertEqual(
                items["seam_carving__VerticalSeams_to_vec_lowest"]["todo"],
                "blocked by seam_carving__VerticalSeams_lowest_energy_seams",
            )


if __name__ == "__main__":
    unittest.main()
