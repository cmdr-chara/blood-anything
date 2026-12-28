"""Direct Rust/Blood comparison for imageproc find_extremes."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocFindExtremes(unittest.TestCase):
    def test_find_extremes_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        source = (checkout / "src/template_matching.rs").read_text()
        body = source[source.index("pub fn find_extremes"):source.index("\n#[cfg(test)]", source.index("pub fn find_extremes"))]
        self.assertIn("image.get_pixel(0, 0)[0]", body)
        self.assertIn("for (x, y, p) in image.enumerate_pixels()", body)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["find_extremes"]["todo"], items["find_extremes"]["todo"])
            generated = (port / "port.blood").read_text()
            self.assertIn("pub fn find_extremes<T: Copy + BaTrait_std_cmp_PartialOrd>", generated)
            conversion = generated.index("let baTransparent: [T]", generated.index("pub fn find_extremes"))
            copyout = generated.index("baTransparent[0]", conversion)
            self.assertLess(conversion, copyout)

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "imageproc-extremes-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
''')
            (root / "src/main.rs").write_text(r'''
use imageproc::image::{ImageBuffer, Luma};
use imageproc::template_matching::find_extremes;

fn blood_values_u8(values: &[u8]) -> String {
    values.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}
fn blood_values_u16(values: &[u16]) -> String {
    values.iter().map(|value| format!("{value}u16")).collect::<Vec<_>>().join(", ")
}
fn literal_u8(width: u32, height: u32, data: &[u8]) -> String {
    format!(
        "Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{ width: {width}u32, height: {height}u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{}] }}",
        blood_values_u8(data)
    )
}
fn literal_u16(width: u32, height: u32, data: &[u16]) -> String {
    format!(
        "Ext_image__ImageBuffer<Ext_image__Luma<u16>, Vec<u16>> {{ width: {width}u32, height: {height}u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{}] }}",
        blood_values_u16(data)
    )
}
fn print_u8(case: usize, width: u32, height: u32, data: &[u8]) {
    let image = ImageBuffer::<Luma<u8>, Vec<u8>>::from_vec(width, height, data.to_vec()).unwrap();
    let result = find_extremes(&image);
    println!("    let input{case} = {}", literal_u8(width, height, data));
    println!("    let direct{case} = find_extremes<u8>(input{case})");
    println!("    assert direct{case}.min_value == {}u8", result.min_value);
    println!("    assert direct{case}.max_value == {}u8", result.max_value);
    println!("    assert direct{case}.min_value_location.0 == {}u32", result.min_value_location.0);
    println!("    assert direct{case}.min_value_location.1 == {}u32", result.min_value_location.1);
    println!("    assert direct{case}.max_value_location.0 == {}u32", result.max_value_location.0);
    println!("    assert direct{case}.max_value_location.1 == {}u32", result.max_value_location.1);
}
fn print_u16(case: usize, width: u32, height: u32, data: &[u16]) {
    let image = ImageBuffer::<Luma<u16>, Vec<u16>>::from_vec(width, height, data.to_vec()).unwrap();
    let result = find_extremes(&image);
    println!("    let wide{case} = {}", literal_u16(width, height, data));
    println!("    let wide_out{case} = find_extremes<u16>(wide{case})");
    println!("    assert wide_out{case}.min_value == {}u16", result.min_value);
    println!("    assert wide_out{case}.max_value == {}u16", result.max_value);
    println!("    assert wide_out{case}.min_value_location.0 == {}u32", result.min_value_location.0);
    println!("    assert wide_out{case}.min_value_location.1 == {}u32", result.min_value_location.1);
    println!("    assert wide_out{case}.max_value_location.0 == {}u32", result.max_value_location.0);
    println!("    assert wide_out{case}.max_value_location.1 == {}u32", result.max_value_location.1);
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}find extremes\u{22} {{");
    print_u8(0, 1, 1, &[7]);
    print_u8(1, 2, 2, &[5, 5, 5, 5]);
    print_u8(2, 3, 2, &[9, 1, 4, 1, 9, 2]);
    print_u8(3, 4, 3, &[3, 8, 8, 3, 2, 9, 1, 9, 2, 1, 9, 2]);
    print_u16(4, 3, 2, &[65535, 0, 300, 0, 65535, 7]);
    println!("}}");

    let empty = ImageBuffer::<Luma<u8>, Vec<u8>>::from_vec(0, 0, Vec::new()).unwrap();
    assert!(std::panic::catch_unwind(|| {
        find_extremes(&empty)
    }).is_err());
}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            (port / "find_extremes_test.blood").write_text(oracle.stdout)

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
                ["blood", "test", "find_extremes_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

            (port / "find_extremes_empty_test.blood").write_text('''namespace baport
test "find extremes empty traps" {
    let empty = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> { width: 0u32, height: 0u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb { primaries: .SRgb, transfer: .Bt709, luminance: .Constant }, data: [] }
    let _ = find_extremes<u8>(empty)
}
''')
            trapped = subprocess.run(
                ["blood", "test", "find_extremes_empty_test.blood", "--engine", "native", "--db", root / "panic.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            panic_output = trapped.stdout + trapped.stderr
            self.assertNotEqual(trapped.returncode, 0, panic_output)
            self.assertIn("blood trap:", panic_output)


if __name__ == "__main__":
    unittest.main()
