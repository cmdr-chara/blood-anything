"""Compare the four generic row-count observers against the pinned image crate."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, ROOT, TOOLCHAIN, installed


ORACLE = r"""
use image::GrayImage;

fn main() {
    for (width, height) in [(0, 3), (3, 0), (1, 1), (2, 4), (5, 3)] {
        let image = GrayImage::new(width, height);
        let mut rows = image.rows();
        let mut numbered = image.enumerate_rows();
        for step in 0..=height + 1 {
            let (low, high) = rows.size_hint();
            let (first, last) = numbered.size_hint();
            println!("{width} {height} {step} {} {low} {} {} {first} {}",
                     rows.len(), high.unwrap(), numbered.len(), last.unwrap());
            if step % 2 == 0 {
                rows.next();
            } else {
                rows.next_back();
            }
            numbered.next();
        }
    }
}
"""


def row_case(line):
    width, height, step, length, low, high, count, first, last = map(int, line.split())
    pixels = width * max(0, height - step)
    return f"""
test "remaining rows {width} by {height} after {step}" {{
    let data = [Luma<u8> {{ field0: [0u8] }}; {max(1, pixels)}]
    let chunks = Ext_std__slice__ChunksExact<Luma<u8>> {{
        v: data[..{pixels}], rem: data[..0], chunk_size: {max(width, 1)}u64
    }}
    let rows = Rows<Luma<u8>> {{ pixels: chunks }}
    assert images__buffer__Rows__a__P__len<Luma<u8>>(rows) == {length}u64
    assert images__buffer__Rows__a__P__size_hint<Luma<u8>>(rows) == ({low}u64, Option<u64>.Some({high}u64))
    let numbered = EnumerateRows<Luma<u8>> {{ rows: rows, y: {step}u32, width: {width}u32 }}
    assert images__buffer__EnumerateRows__a__P__len<Luma<u8>>(numbered) == {count}u64
    assert images__buffer__EnumerateRows__a__P__size_hint<Luma<u8>>(numbered) == ({first}u64, Option<u64>.Some({last}u64))
}}
"""


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageRowCounts(unittest.TestCase):
    def test_remaining_rows(self):
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=IMAGE, text=True)
        self.assertEqual(head.strip(), pinned["image-rs/image"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(ORACLE)
            (root / "Cargo.toml").write_text(f"""[package]
name = "image-row-counts"
version = "0.1.0"
edition = "2021"
[dependencies]
image = {{ path = "{IMAGE.resolve().as_posix()}", default-features = false }}
""")
            lines = subprocess.check_output(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], cwd=root, text=True
            ).splitlines()
            self.assertEqual(len(lines), 21)
            port = root / "port"
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            fixture = port / "rows_test.blood"
            fixture.write_text("namespace baport\n" + "".join(map(row_case, lines)))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--all-errors", "--json", "--db", root / "check.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            result = json.loads(check.stdout)
            self.assertTrue(result["ok"])
            self.assertEqual(result["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", fixture.name, "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output)
            self.assertIn("picked=21 executed=21 passed=21 failed=0 skipped=0 refused=0", output)
