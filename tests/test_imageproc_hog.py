"""Compare the pinned imageproc HoG code, which keeps a mutable slice in a record, with Rust."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, installed
from test_imageproc_unsafe_mutable_methods import CICP

NAMES = [
    "hog", "hog_descriptor_from_hist_grid", "block_norm", "cell_histograms", "hog__Array3d_T__view_mut",
    "hog__View3d__a__T__from_raw", "hog__View3d__a__T__at_mut", "hog__View3d__a__T__inner_slice",
    "hog__View3d__a__T__inner_slice_mut",
]

ORACLE = r"""

/// Prints Blood cases from the real implementation.
pub fn ba_oracle() {
    use crate::image::GrayImage;
    let bits = |v: &[f32]| v.iter().map(|x| format!("{}u32", x.to_bits())).collect::<Vec<_>>().join(", ");
    let options = [
        HogOptions::new(8, true, 4, 2, 1), HogOptions::new(9, false, 4, 2, 2), HogOptions::new(5, true, 2, 3, 1),
        HogOptions::new(1, false, 4, 1, 1), HogOptions::new(9, false, 3, 2, 1),
    ];
    let mut id = 0;
    for (w, h) in [(8u32, 8u32), (12, 8), (16, 12)] {
        for (kind, seed) in [("flat", 0u32), ("ramp", 1), ("noise", 2)] {
            let img = GrayImage::from_fn(w, h, |x, y| crate::image::Luma([match kind {
                "flat" => 77, "ramp" => (x * 13 + y * 5) as u8, _ => ((x * 7919 + y * 104729 + seed) % 251) as u8,
            }]));
            for o in options {
                id += 1;
                let made = format!("HogOptions {{ orientations: {}u64, signed: {}, cell_side: {}u64, block_side: {}u64, block_stride: {}u64 }}",
                    o.orientations, o.signed, o.cell_side, o.block_side, o.block_stride);
                let data = img.as_raw().iter().map(|v| format!("{v}u8")).collect::<Vec<_>>().join(", ");
                println!("test \"hog {id} {kind}\" {{\n    let image = gray({w}u32, {h}u32, move [{data}])\n    let options = {made}");
                match hog(&img, o) {
                    Err(e) => println!("    match provide {{ BaFfi }} {{ try hog(image, options) }} {{ .Ok(_) => {{ assert false }}, .Err(e) => {{ assert e.value == \"{e}\" }} }}"),
                    Ok(want) => {
                        println!("    match provide {{ BaFfi }} {{ try hog(image, options) }} {{ .Err(_) => {{ assert false }}, .Ok(got) => {{ same(got, [{}]) }} }}", bits(&want));
                        let spec = HogSpec::from_options(w, h, o).unwrap();
                        let grid = cell_histograms(&img, spec);
                        println!("    match (try hog__HogSpec_from_options({w}u32, {h}u32, options)) {{ .Err(_) => {{ assert false }}, .Ok(spec) => {{\n        let grid = provide {{ BaFfi }} {{ cell_histograms(image, spec) }}\n        assert grid.lengths == [{}u64, {}u64, {}u64]\n        same(grid.data, [{}])\n    }} }}",
                            grid.lengths[0], grid.lengths[1], grid.lengths[2], bits(&grid.data));
                    }
                }
                println!("}}");
            }
        }
    }
    for lengths in [[2usize, 3, 2], [1, 1, 1], [3, 1, 2]] {
        id += 1;
        let n = lengths[0] * lengths[1] * lengths[2];
        let start: Vec<f32> = (0..n).map(|v| v as f32 * 1.25 - 2.0).collect();
        let mut a = Array3d { data: start.clone(), lengths };
        let l = format!("[{}u64, {}u64, {}u64]", lengths[0], lengths[1], lengths[2]);
        let vals = |v: &[f32]| v.iter().map(|x| format!("f32.from_bits({}u32)", x.to_bits())).collect::<Vec<_>>().join(", ");
        println!("test \"view {id}\" {{\n    let a = Array3d<f32> {{ data: [{}], lengths: {l} }}\n    {{\n        let v = hog__Array3d_T__view_mut<f32>(mut a)", vals(&start));
        {
            let mut v = a.view_mut();
            for z in 0..lengths[2] { for y in 0..lengths[1] {
                println!("        same(hog__View3d__a__T__inner_slice<f32>(v, {y}u64, {z}u64), [{}])", bits(v.inner_slice(y, z)));
                println!("        same_one(block_norm(v, {y}u64, {z}u64), {}u32)", block_norm(&v, y, z).to_bits());
                let at = [lengths[0] - 1, y, z];
                println!("        same_one(hog__View3d__a__T__at_mut<f32>(mut v, [{}u64, {y}u64, {z}u64])[0], {}u32)", at[0], v.at_mut(at).to_bits());
                println!("        same(hog__View3d__a__T__inner_slice_mut<f32>(mut v, {y}u64, {z}u64), [{}])", bits(v.inner_slice_mut(y, z)));
            } }
        }
        println!("    }}\n    same(a.data, [{}])\n}}", bits(&a.data));
    }
}
"""

NEGATIVE = r"""
pub struct Two<'a> { a: &'a mut [u8], b: &'a mut [u8] }
impl<'a> Two<'a> { pub fn put(&mut self) { self.a[0] = 1; self.b[0] = 2; } }
pub struct Text<'a> { a: &'a mut [u8], name: String }
impl<'a> Text<'a> { pub fn put(&mut self) { self.a[0] = self.name.len() as u8; } }
pub struct Guard<'a> { a: &'a mut [u8] }
impl<'a> Drop for Guard<'a> { fn drop(&mut self) { self.a[0] = 9; } }
impl<'a> Guard<'a> { pub fn put(&mut self) { self.a[0] = 1; } }
"""


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and the pinned imageproc checkout")
class ImageprocHog(unittest.TestCase):
    def test_hog_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run([*CLI, IMAGEPROC / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            items = {f["name"]: f for f in json.loads((port / "translation.json").read_text())["functions"]}
            for name in NAMES:
                self.assertIsNone(items[name]["todo"], name)
            crate = root / "imageproc"
            shutil.copytree(IMAGEPROC, crate, ignore=shutil.ignore_patterns("target", ".git"))
            with (crate / "src/hog.rs").open("a") as out:
                out.write(ORACLE)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(f"""
[package]
name = "imageproc-hog-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
imageproc = {{ path = {json.dumps(str(crate))}, default-features = false }}
""")
            (oracle / "src/main.rs").write_text("fn main() { imageproc::hog::ba_oracle() }\n")
            run = subprocess.run(["cargo", "run", "--quiet"], cwd=oracle, capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr[-3000:])
            count = run.stdout.count('test "')
            (port / "hog_oracle.blood").write_text("namespace baport\n" + f"""
fn gray(width: u32, height: u32, move data: Vec<u8>) -> Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{
    Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{ width: width, height: height, _phantom: (), color: {CICP}, data: move data }}
}}
fn same_one(a: f32, b: u32) -> () {{ assert a.to_bits() == b }}
fn same(a: [f32], b: [u32]) -> () {{
    assert a.len() == b.len()
    for i in 0..a.len() {{ assert a[i].to_bits() == b[i] }}
}}
""" + run.stdout)
            native = subprocess.run(
                ["blood", "--db", str(root / "db"), "test", "--engine", "native", "hog_oracle.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertIn(f"executed={count} passed={count} failed=0 skipped=0 refused=0", output, output[:3000] + output[-1500:])

    def test_other_records_stay_unsupported(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text('[package]\nname = "records"\nversion = "0.1.0"\nedition = "2021"\n')
            (root / "src/lib.rs").write_text(NEGATIVE)
            subprocess.run([*CLI, root / "Cargo.toml", root / "port"], check=True, stdout=subprocess.DEVNULL)
            for item in json.loads((root / "port/translation.json").read_text())["functions"]:
                self.assertIsNotNone(item["todo"], item["name"])


if __name__ == "__main__":
    unittest.main()
