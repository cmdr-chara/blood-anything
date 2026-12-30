"""Direct Rust/Blood comparison for imageproc seam-carving energy."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocComputeEnergy(unittest.TestCase):
    def test_compute_energy_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        seam = (checkout / "src/seam_carving.rs").read_text()
        start = seam.index("fn compute_energy")
        end = seam.index("// Helper traits", start)
        body = seam[start:end].strip()

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["compute_energy"]["todo"], items["compute_energy"]["todo"])

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "imageproc-energy-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
''')
            (root / "src/main.rs").write_text('''
use imageproc::definitions::Image;
use imageproc::image::{ImageBuffer, Luma};

''' + body + r'''

fn blood_u8s(values: &[u8]) -> String {
    values.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}

fn print_case(case: usize, width: u32, height: u32) {
    let image = Image::<Luma<u8>>::from_fn(width, height, |x, y| {
        Luma([((x * 47 + y * 29 + x * y * 11 + width * 7 + height * 13 + 5) % 251) as u8])
    });
    println!(
        "    let input{case}: Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{ width: {width}u32, height: {height}u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{}] }}",
        blood_u8s(image.as_raw())
    );
    let energy = compute_energy(&image);
    println!("    let out{case} = compute_energy(input{case})");
    println!("    assert out{case}.width == {}u32", energy.width());
    println!("    assert out{case}.height == {}u32", energy.height());
    for (index, value) in energy.as_raw().iter().enumerate() {
        println!("    assert out{case}.data[{index}] == {value}u16");
    }
}

fn main() {
    println!("namespace baport");
    println!("test \u{22}compute energy\u{22} {{");
    for (case, width, height) in [
        (0usize, 0u32, 0u32),
        (1, 0, 2),
        (2, 3, 0),
        (3, 1, 1),
        (4, 1, 4),
        (5, 4, 1),
        (6, 2, 2),
        (7, 4, 3),
        (8, 5, 4),
    ] {
        print_case(case, width, height);
    }
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            (port / "energy_test.blood").write_text(oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            verdict = json.loads(check.stdout)
            self.assertTrue(verdict["ok"])
            self.assertEqual(verdict["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "energy_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
