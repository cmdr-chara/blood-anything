"""Direct Rust/Blood comparisons for mutable slice identity through ImageBuffer::as_mut."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed


TRANSPOSE_SOURCE = '''fn transpose_inplace(img: &mut Image<Luma<f32>>) {
    assert_eq!(
        img.width(),
        img.height(),
        "inplace transposition supported only for square images."
    );
    let n = usize::try_from(img.width()).unwrap();
    let at = |row, col| {
        debug_assert!(row < n);
        debug_assert!(col < n);
        row + n * col
    };
    let buf = img.as_mut();
    assert_eq!(buf.len(), n * n);
    for row in 0..n {
        for col in row..n {
            let a = buf[at(row, col)];
            let b = buf[at(col, row)];
            buf[at(row, col)] = b;
            buf[at(col, row)] = a;
        }
    }
}'''

CUMULATIVE_SOURCE = '''fn compute_bottom_up_min_cumulative_energy<C>(energy: &Image<Luma<u16>>) -> Image<Luma<C>>
where
    C: CumulativeCost,
{
    let width = energy.width() as usize;
    let height = energy.height() as usize;
    debug_assert!(width > 1);
    let mut output = ImageBuffer::<Luma<C>, Vec<C>>::new(energy.width(), energy.height());
    let m = output.as_mut();
    let energy = energy.as_raw();

    {
        let y = height - 1;
        let row = y * width;

        for x in 0..width {
            let idx = row + x;
            m[idx] = <C as From<u16>>::from(energy[idx]);
        }
    }

    for y in (0..height - 1).rev() {
        let below = (y + 1) * width;

        {
            let x = 0;
            let idx = y * width + x;
            let best = m[below + x].min(m[below + x + 1]);
            m[idx] = <C as From<u16>>::from(energy[idx]) + best;
        }

        for x in 1..width - 1 {
            let idx = y * width + x;

            let best = m[below + x].min(m[below + x - 1]).min(m[below + x + 1]);

            m[idx] = <C as From<u16>>::from(energy[idx]) + best;
        }

        {
            let x = width - 1;
            let idx = y * width + x;
            let best = m[below + x].min(m[below + x - 1]);
            m[idx] = <C as From<u16>>::from(energy[idx]) + best;
        }
    }

    output
}'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocAsMut(unittest.TestCase):
    def test_transpose_and_cumulative_energy_match_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        signals = (checkout / "src/image_hash/signals.rs").read_text()
        seams = (checkout / "src/seam_carving.rs").read_text()
        self.assertIn(TRANSPOSE_SOURCE, signals)
        self.assertIn(CUMULATIVE_SOURCE, seams)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run([*CLI, checkout / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["transpose_inplace"]["todo"])
            self.assertIsNone(items["compute_bottom_up_min_cumulative_energy"]["todo"])

            oracle_src = root / "src"
            oracle_src.mkdir()
            (oracle_src / "main.rs").write_text(r'''
use imageproc::image::{ImageBuffer, Luma};
use imageproc::image::Primitive;

trait CumulativeCost:
    Primitive + Copy + Ord + Default + From<u16> + Into<u64> + core::ops::Add<Output = Self>
{
}
impl CumulativeCost for u32 {}
impl CumulativeCost for u64 {}

type Image<P> = ImageBuffer<P, Vec<<P as imageproc::image::Pixel>::Subpixel>>;

''' + TRANSPOSE_SOURCE + '''

''' + CUMULATIVE_SOURCE + r'''

fn blood_u16s(values: &[u16]) -> String {
    values.iter().map(|v| format!("{v}u16")).collect::<Vec<_>>().join(", ")
}

fn main() {
    println!("namespace baport");
    println!("test \u{22}imageproc as_mut transpose and cumulative\u{22} {{");

    let transpose_values = [1.5f32, -0.0, 3.25, 4.5, 5.75, -6.5, 7.125, 8.5, 9.75];
    let mut transpose = ImageBuffer::<Luma<f32>, Vec<f32>>::from_fn(3, 3, |x, y| {
        Luma([transpose_values[(y * 3 + x) as usize]])
    });
    transpose_inplace(&mut transpose);
    println!(
        "    let transpose_input = Ext_image__ImageBuffer<Ext_image__Luma<f32>, Vec<f32>> {{ width: 3u32, height: 3u32, _phantom: (), color: {} , data: [{}] }}",
        "Ext_image__metadata__cicp__CicpRgb { primaries: Ext_image__metadata__CicpColorPrimaries.SRgb, transfer: Ext_image__metadata__CicpTransferCharacteristics.Bt709, luminance: Ext_image__metadata__cicp__DerivedLuminance.Constant }",
        transpose_values.iter().map(|v| format!("{v:?}f32")).collect::<Vec<_>>().join(", ")
    );
    println!("    transpose_inplace(mut transpose_input)");
    for (index, value) in transpose.as_raw().iter().enumerate() {
        println!("    assert transpose_input.data[{index}] == {value:?}f32");
    }

    let energy_values = [9u16, 2, 7, 4, 5, 6, 8, 1, 3];
    let energy = ImageBuffer::<Luma<u16>, Vec<u16>>::from_fn(3, 3, |x, y| {
        Luma([energy_values[(y * 3 + x) as usize]])
    });
    println!(
        "    let energy_input = Ext_image__ImageBuffer<Ext_image__Luma<u16>, Vec<u16>> {{ width: 3u32, height: 3u32, _phantom: (), color: {} , data: [{}] }}",
        "Ext_image__metadata__cicp__CicpRgb { primaries: Ext_image__metadata__CicpColorPrimaries.SRgb, transfer: Ext_image__metadata__CicpTransferCharacteristics.Bt709, luminance: Ext_image__metadata__cicp__DerivedLuminance.Constant }",
        blood_u16s(&energy_values)
    );
    let cumulative32 = compute_bottom_up_min_cumulative_energy::<u32>(&energy);
    println!("    let cumulative32 = compute_bottom_up_min_cumulative_energy<u32>(energy_input)");
    println!("    let specialized32 = compute_bottom_up_min_cumulative_energy__u32(energy_input)");
    for (index, value) in cumulative32.as_raw().iter().enumerate() {
        println!("    assert cumulative32.data[{index}] == {value}u32");
        println!("    assert specialized32.data[{index}] == {value}u32");
    }
    let cumulative64 = compute_bottom_up_min_cumulative_energy::<u64>(&energy);
    println!("    let cumulative64 = compute_bottom_up_min_cumulative_energy<u64>(energy_input)");
    println!("    let specialized64 = compute_bottom_up_min_cumulative_energy__u64(energy_input)");
    for (index, value) in cumulative64.as_raw().iter().enumerate() {
        println!("    assert cumulative64.data[{index}] == {value}u64");
        println!("    assert specialized64.data[{index}] == {value}u64");
    }
    println!("}}");
}
''')
            (root / "Cargo.toml").write_text(f'''
[package]
name = "imageproc-as-mut-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            witnesses = """impl BaTrait_std_convert_From<u16> for u32 {
    fn from_T(move arg0: u16) -> Self { arg0.to_u32() }
}
impl BaTrait_std_convert_From<u16> for u64 {
    fn from_T(move arg0: u16) -> Self { arg0.to_u64() }
}
impl BaTrait_num_Zero for u32 {
    fn zero() -> Self { 0u32 }
}
impl BaTrait_num_Zero for u64 {
    fn zero() -> Self { 0u64 }
}
"""
            blood_test = oracle.stdout.replace("namespace baport\n", "namespace baport\n" + witnesses, 1)
            (port / "as_mut_test.blood").write_text(blood_test)

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "as_mut_test.blood", "--engine", "native", "--db", root / "native.db"],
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
