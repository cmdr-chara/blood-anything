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
IMAGEPROC_ENV = os.environ.get("BA_IMAGEPROC_CHECKOUT")
IMAGEPROC = Path(IMAGEPROC_ENV) if IMAGEPROC_ENV else None


def installed():
    return (
        IMAGEPROC is not None
        and IMAGEPROC.exists()
        and shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and the pinned imageproc checkout")
class ImageprocMirOracle(unittest.TestCase):
    def test_verified_mir_pixel_bodies_have_native_oracles(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            self.assertIsNotNone(IMAGEPROC)
            result = subprocess.run(
                [*CLI, IMAGEPROC / "Cargo.toml", port],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "image__ImageBuffer_P__std__vec__Vec__P_as_image__Pixel___Subpixel___get_pixel_or_extend",
                "inside",
                "sum_image_pixels",
                "image__Luma_T__data",
            ]:
                self.assertIsNone(items[name]["todo"], name)
            # Rgb and Rgba need the private Enlargeable bound through their
            # Pixel impl. The caller only assumes Rgb<T>: Pixel, so using the
            # impl without proving that bound would be circular.
            for name in ["image__Rgb_T__data", "image__Rgba_T__data"]:
                self.assertEqual(items[name]["todo"], "method image::Pixel::channels", name)

            shutil.copy(ROOT / "benchmarks/imageproc_mir_oracle.blood", port / "mir_oracle.blood")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            diagnostics = json.loads(check.stdout)["diagnostics"]
            self.assertEqual(diagnostics, [])

            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "mir_oracle.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=2 passed=2 failed=0", native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()
