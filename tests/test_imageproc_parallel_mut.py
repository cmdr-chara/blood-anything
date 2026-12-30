"""Parallel mutable for_each lowering against the real pinned imageproc crate."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, installed

FIXTURES = Path(__file__).parent / "imageproc_witness"

ORACLE_MAIN = r'''
use image::{ImageBuffer, Luma};
use imageproc::map::map_subpixels_mut_parallel;

fn main() {
    println!("test \"parallel map subpixels mut\" {{");
    for (i, (width, height, len)) in [(1u32, 1u32, 1usize), (3, 2, 6), (2, 3, 6), (5, 1, 5), (1, 4, 4)].into_iter().enumerate() {
        let data = (0..len).map(|n| (n * 31 + 7) as u8).collect::<Vec<_>>();
        let mut img = ImageBuffer::<Luma<u8>, Vec<u8>>::from_vec(width, height, data.clone()).unwrap();
        map_subpixels_mut_parallel(&mut img, |x| x.wrapping_mul(2).wrapping_add(1));
        println!(
            "let img{i} = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{
                width: {width}, height: {height}, _phantom: (),
                color: Ext_image__metadata__cicp__CicpRgb {{
                    primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant
                }}, data: {data:?}
            }}
            map_subpixels_mut_parallel<u8, Ext_image__Luma<u8>>(
                mut img{i}, {{ (x: u8) -> u8 => x.wrapping_mul(2u8).wrapping_add(1u8) }}
            )"
        );
        println!("assert img{i}.data.len() == {}", img.as_raw().len());
        for (j, v) in img.as_raw().iter().enumerate() {
            println!("assert img{i}.data[{j}] == {v}u8");
        }
    }
    println!("}}");
}
'''


def env_with_cc():
    env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
    return env


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocParallelMut(unittest.TestCase):
    def test_map_subpixels_mut_parallel_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                """[package]
name = "parallel-mut-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
imageproc = { path = "%s" }
image = "=0.25.9"
"""
                % IMAGEPROC.resolve().as_posix()
            )
            (oracle / "src/main.rs").write_text(ORACLE_MAIN)
            run = subprocess.run(["cargo", "run", "--quiet"], cwd=oracle, capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr)
            self.assertIn("assert ", run.stdout)

            port = root / "port"
            result = subprocess.run(
                [*CLI, IMAGEPROC / "Cargo.toml", port],
                capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["map_subpixels_mut_parallel"]["todo"])
            self.assertIsNone(items["map_pixels_mut_parallel"]["todo"])

            witness = (FIXTURES / "manual.blood").read_text()
            blood = witness + "\n" + run.stdout
            (port / "parallel_mut_test.blood").write_text(blood)

            env = env_with_cc()
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "parallel_mut_test.blood"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, (native.stdout + native.stderr)[-3000:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()
