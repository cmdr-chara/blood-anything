"""Run the imageproc witness tests against Rust from BA_IMAGEPROC_CHECKOUT."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed

FIXTURES = Path(__file__).parent / "imageproc_witness"


def private_items(src):
    # Private top-level items at the pinned revision close at column zero.
    def items(module, *starts):
        text = (src / f"{module}.rs").read_text()
        for start in starts:
            i = text.index(start)
            yield text[i : text.index("\n}", i) + 2]

    yield from items(
        "distance_transform",
        "trait Source {",
        "struct Column<'",
        "impl Source for Column<",
        "trait Sink {",
        "struct LowerEnvelope {",
        "impl LowerEnvelope {",
        "fn intersection<S:",
        "fn distance_transform_1d_mut<",
    )
    yield from items("hog", "pub struct View3d<", "fn contains_outer<")
    yield from items("filter/mod", "fn accumulate<", "fn clamp_and_reset<")
    yield from items("binary_descriptors/brief", "fn local_pixel_average(")
    yield from items("corners", "fn intensity_centroid(")
    corners = (src / "corners.rs").read_text()
    yield corners[corners.index("fn is_corner_fast9(") : corners.index("#[cfg(test)]")]
    haar = (src / "haar.rs").read_text()
    end = haar.index("\n}", haar.index("fn feature_size(")) + 2
    yield haar[haar.index("#[derive") : end]
    sizes = haar.index("#[derive", haar.index("// Indicates that a size"))
    yield haar[sizes : haar.index("// Returns the valid block")]


def run(command, cwd):
    result = subprocess.run(
        command, cwd=cwd, text=True, capture_output=True,
        env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
    )
    if result.returncode:
        raise AssertionError(f"{command}\n{result.stdout}\n{result.stderr}")
    return result.stdout + result.stderr


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocWitnessOracle(unittest.TestCase):
    def test_real_witnesses(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        self.assertEqual(run(["git", "rev-parse", "HEAD"], checkout).strip(), pinned["image-rs/imageproc"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            run([*CLI, checkout / "Cargo.toml", port], ROOT)
            shutil.copytree(FIXTURES, root / "src")
            (root / "src/private.rs").write_text("\n".join(private_items(checkout / "src")))
            (root / "Cargo.toml").write_text(f"""
[package]
name = "imageproc-witness-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))} }}
image = "=0.25.9"
num = "0.4"
""")
            oracle = subprocess.run(["cargo", "run", "--quiet"], text=True, capture_output=True, cwd=root)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            (port / "witness_test.blood").write_text(oracle.stdout)
            check = run(["blood", "check", "--json", "--all-errors", "--db", root / "check-db"], port)
            self.assertTrue(json.loads(check)["ok"], check)
            for name, count in [
                ("external reads", 85),
                ("fast and haar", 381),
                ("column transform", 92),
                ("convert reset", 360),
                ("accumulate channels", 180),
                ("scalar image constructor", 46),
                ("pixel map", 306),
                ("mean squared error", 2),
                ("mean squared identical", 1),
            ]:
                with self.subTest(name=name):
                    body = oracle.stdout.split(f'test "{name}"', 1)[1].split('test "', 1)[0]
                    self.assertEqual(body.count("\nassert "), count)
                    result = run(["blood", "test", name, "--engine", "native", "--db", root / f"db-{name}"], port)
                    self.assertIn("executed=1 passed=1 failed=0", result)
            trap = subprocess.run(
                ["blood", "test", "mismatched dimensions", "--engine", "native", "--db", root / "db"],
                cwd=port, text=True, capture_output=True, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            )
            output = trap.stdout + trap.stderr
            self.assertNotEqual(trap.returncode, 0, output)
            self.assertIn("executed=1 passed=0 failed=1", output)
            self.assertIn("blood trap:", output)
