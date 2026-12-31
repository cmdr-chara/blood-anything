"""Direct Rust/Blood comparison for imageproc benchmark image constructors."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocBenchImage(unittest.TestCase):
    def test_bench_images_match_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run([*CLI, checkout / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["utils::gray_bench_image"]["todo"])
            self.assertIsNone(items["utils::rgb_bench_image"]["todo"])
            self.assertIsNone(items["utils::luma32f_bench_image"]["todo"])

            oracle_src = root / "src"
            oracle_src.mkdir()
            (oracle_src / "main.rs").write_text(r"""
use imageproc::utils::{gray_bench_image, luma32f_bench_image, rgb_bench_image};

fn main() {
    for (w, h) in [(1u32, 1u32), (5, 4)] {
        let gray = gray_bench_image(w, h);
        println!("G {w} {h} {} {}", gray.width(), gray.height());
        println!("{}", gray.as_raw().iter().map(|v| v.to_string()).collect::<Vec<_>>().join(","));
        let rgb = rgb_bench_image(w, h);
        println!("R {w} {h} {} {}", rgb.width(), rgb.height());
        println!("{}", rgb.as_raw().iter().map(|v| v.to_string()).collect::<Vec<_>>().join(","));
        let luma = luma32f_bench_image(w, h);
        println!("{}", luma.as_raw().iter().map(|v| v.to_bits().to_string()).collect::<Vec<_>>().join(","));
    }
}
""")
            (root / "Cargo.toml").write_text(f"""
[package]
name = "imageproc-bench-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
""")
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            lines = oracle.stdout.splitlines()
            self.assertEqual(len(lines), 10)

            def blood_vec(values):
                return ", ".join(f"{value}u8" for value in values.split(",") if value)

            test_lines = [
                "namespace baport",
                'test "bench image constructors match Rust" {',
            ]
            for index in range(0, len(lines), 5):
                gray_header = lines[index].split()
                gray_values = lines[index + 1]
                rgb_header = lines[index + 2].split()
                rgb_values = lines[index + 3]
                luma_values = lines[index + 4].split(",")
                self.assertEqual(gray_header[0], "G")
                self.assertEqual(rgb_header[0], "R")
                width, height = gray_header[1], gray_header[2]
                self.assertEqual([width, height], [rgb_header[1], rgb_header[2]])
                test_lines.extend([
                    f"    let gray{index} = gray_bench_image({width}u32, {height}u32)",
                    f"    assert gray{index}.width == {width}u32",
                    f"    assert gray{index}.height == {height}u32",
                    f"    let expectedGray{index}: Vec<u8> = [{blood_vec(gray_values)}]",
                    f"    assert gray{index}.data == expectedGray{index}",
                    f"    let rgb{index} = rgb_bench_image({width}u32, {height}u32)",
                    f"    assert rgb{index}.width == {width}u32",
                    f"    assert rgb{index}.height == {height}u32",
                    f"    let expectedRgb{index}: Vec<u8> = [{blood_vec(rgb_values)}]",
                    f"    assert rgb{index}.data == expectedRgb{index}",
                    f"    let luma{index} = luma32f_bench_image({width}u32, {height}u32)",
                    f"    assert luma{index}.width == {width}u32",
                    f"    assert luma{index}.height == {height}u32",
                    f"    assert luma{index}.data.len() == {len(luma_values)}u64",
                ])
                for at, bits in enumerate(luma_values):
                    test_lines.append(f"    assert luma{index}.data[{at}].to_bits() == {bits}u32")
            test_lines.append("}")
            (port / "bench_image_test.blood").write_text("\n".join(test_lines) + "\n")

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "bench_image_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                native.stdout,
            )


if __name__ == "__main__":
    unittest.main()
