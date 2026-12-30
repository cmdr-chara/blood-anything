"""Parallel collect lowering against the real pinned imageproc crate."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, installed

FIXTURES = Path(__file__).parent / "imageproc_witness"

ORACLE_MAIN = r'''
use image::{ImageBuffer, Luma, Rgb};
use imageproc::map::map_subpixels_parallel;

fn main() {
    println!("test \"parallel map subpixels\" {{");
    for (i, (width, height, len)) in [(0u32, 0u32, 0usize), (1, 1, 1), (3, 2, 6), (2, 3, 8)].into_iter().enumerate() {
        let data = (0..len).map(|n| (n * 31 + 7) as u8).collect::<Vec<_>>();
        let src = ImageBuffer::<Luma<u8>, Vec<u8>>::from_vec(width, height, data.clone()).unwrap();
        let out = map_subpixels_parallel(&src, |x| x.wrapping_mul(2));
        println!(
            "let img{i} = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{
                width: {width}, height: {height}, _phantom: (),
                color: Ext_image__metadata__cicp__CicpRgb {{
                    primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant
                }}, data: {data:?}
            }}
            let out{i} = map_subpixels_parallel<Ext_image__Luma<u8>, u8, Ext_image__Luma<u8>, u8>(
                img{i}, {{ (x: u8) -> u8 => x.wrapping_mul(2u8) }}
            )"
        );
        println!("assert out{i}.width == {}", out.width());
        println!("assert out{i}.height == {}", out.height());
        println!("assert out{i}.data.len() == {}", out.as_raw().len());
        for (j, v) in out.as_raw().iter().enumerate() {
            println!("assert out{i}.data[{j}] == {v}u8");
        }
    }
    for (i, (width, height)) in [(1u32, 1u32), (2, 2)].into_iter().enumerate() {
        let full = vec![1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        let len = (width * height * 3) as usize;
        let data = full[..len].to_vec();
        let src = ImageBuffer::<Rgb<u8>, Vec<u8>>::from_vec(width, height, data.clone()).unwrap();
        let out: ImageBuffer<Rgb<u16>, Vec<u16>> = map_subpixels_parallel(&src, |x| u16::from(x) * 3 + 10);
        println!(
            "let rgb{i} = Ext_image__ImageBuffer<Ext_image__Rgb<u8>, Vec<u8>> {{
                width: {width}, height: {height}, _phantom: (),
                color: Ext_image__metadata__cicp__CicpRgb {{
                    primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant
                }}, data: {data:?}
            }}
            let rout{i} = map_subpixels_parallel<Ext_image__Rgb<u16>, u8, Ext_image__Rgb<u8>, u16>(
                rgb{i}, {{ (x: u8) -> u16 => x.to_u16() * 3u16 + 10u16 }}
            )"
        );
        println!("assert rout{i}.data.len() == {}", out.as_raw().len());
        for (j, v) in out.as_raw().iter().enumerate() {
            println!("assert rout{i}.data[{j}] == {v}u16");
        }
    }
    println!("}}");
}
'''


def env_with_cc():
    env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
    return env


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocParallelCollect(unittest.TestCase):
    def test_map_subpixels_parallel_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                """[package]
name = "parallel-map-oracle"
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
            self.assertIsNone(items["map_subpixels_parallel"]["todo"])

            witness = (FIXTURES / "manual.blood").read_text()
            witness += """
impl BaTrait_map_WithChannel<u8, Ext_image__Luma<u8>> for Ext_image__Luma<u8> {
    fn pixel_CHANNEL_COUNT() -> u8 { 1u8 }
}
"""
            blood = witness + "\n" + run.stdout
            (port / "parallel_map_test.blood").write_text(blood)
            env = env_with_cc()
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "parallel_map_test.blood"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, (native.stdout + native.stderr)[-3000:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)
