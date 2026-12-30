"""Direct Rust/Blood comparisons for template matching unsafe sliding windows."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed


IMAGE_TEMPLATE_SOURCE = '''struct ImageTemplate<'a> {
    image: &'a GrayImage,
    template: &'a GrayImage,
}
impl<'a> ImageTemplate<'a> {
    fn new(image: &'a GrayImage, template: &'a GrayImage) -> Self {
        assert!(
            image.width() >= template.width(),
            "image width must be greater than or equal to template width"
        );
        assert!(
            image.height() >= template.height(),
            "image height must be greater than or equal to template height"
        );
        Self { image, template }
    }
    unsafe fn slide_window_at(&self, (x, y): (u32, u32), mut for_each: impl FnMut(f32, f32)) {
        let (image, template) = (self.image, self.template);
        debug_assert!(x + template.width() - 1 < image.width());
        debug_assert!(y + template.height() - 1 < image.height());

        for dy in 0..template.height() {
            for dx in 0..template.width() {
                let image_value = unsafe { image.unsafe_get_pixel(x + dx, y + dy)[0] as f32 };
                let template_value = unsafe { template.unsafe_get_pixel(dx, dy)[0] as f32 };
                for_each(image_value, template_value);
            }
        }
    }
}'''

IMAGE_TEMPLATE_MASK_SOURCE = '''struct ImageTemplateMask<'a> {
    inner: ImageTemplate<'a>,
    mask: &'a GrayImage,
}
impl<'a> ImageTemplateMask<'a> {
    fn new(image: &'a GrayImage, template: &'a GrayImage, mask: &'a GrayImage) -> Self {
        assert_eq!(
            template.dimensions(),
            mask.dimensions(),
            "the template and mask must be the same size"
        );
        let inner = ImageTemplate::new(image, template);
        Self { inner, mask }
    }
    unsafe fn slide_window_at(&self, (x, y): (u32, u32), mut for_each: impl FnMut(f32, f32, f32)) {
        let Self { mask, inner } = self;
        let (image, template) = (inner.image, inner.template);
        debug_assert!(x + template.width() - 1 < image.width());
        debug_assert!(y + template.height() - 1 < image.height());

        for dy in 0..template.height() {
            for dx in 0..template.width() {
                let image_value = unsafe { image.unsafe_get_pixel(x + dx, y + dy)[0] as f32 };
                let template_value = unsafe { template.unsafe_get_pixel(dx, dy)[0] as f32 };
                let mask_value = unsafe { mask.unsafe_get_pixel(dx, dy)[0] as f32 };
                for_each(image_value, template_value, mask_value);
            }
        }
    }
}'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocTemplateMatching(unittest.TestCase):
    def test_slide_window_and_scores_match_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        source = (checkout / "src/template_matching.rs").read_text()
        self.assertIn(IMAGE_TEMPLATE_SOURCE, source)
        self.assertIn(IMAGE_TEMPLATE_MASK_SOURCE, source)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run([*CLI, checkout / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "template_matching__ImageTemplate__a__slide_window_at",
                "template_matching__methods__Sse_score_at",
                "template_matching__methods__SseNormalized_score_at",
                "template_matching__methods__Ccorr_score_at",
                "template_matching__methods__CcorrNormalized_score_at",
                "template_matching__ImageTemplateMask__a__slide_window_at",
                "template_matching__methods__SseWithMask_score_at",
                "template_matching__methods__SseNormalizedWithMask_score_at",
                "template_matching__methods__CcorrWithMask_score_at",
                "template_matching__methods__CcorrNormalizedWithMask_score_at",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "imageproc-template-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
''')
            (root / "src/main.rs").write_text(r'''
use imageproc::image::{GenericImageView, GrayImage, ImageBuffer, Luma};
use imageproc::template_matching::{match_template, match_template_with_mask, MatchTemplateMethod};

''' + IMAGE_TEMPLATE_SOURCE + '\n\n' + IMAGE_TEMPLATE_MASK_SOURCE + r'''

fn blood_bytes(image: &GrayImage) -> String {
    image.as_raw().iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}

fn main() {
    let image = ImageBuffer::<Luma<u8>, Vec<u8>>::from_fn(22, 22, |x, y| {
        Luma([((x * 37 + y * 19 + 11) % 251) as u8])
    });
    let template = ImageBuffer::<Luma<u8>, Vec<u8>>::from_fn(20, 20, |x, y| {
        Luma([((x * 23 + y * 41 + 7) % 251) as u8])
    });
    let mask = ImageBuffer::<Luma<u8>, Vec<u8>>::from_fn(20, 20, |x, y| {
        Luma([((x * 13 + y * 29 + 3) % 251) as u8])
    });
    let color = "Ext_image__metadata__cicp__CicpRgb { primaries: Ext_image__metadata__CicpColorPrimaries.SRgb, transfer: Ext_image__metadata__CicpTransferCharacteristics.Bt709, luminance: Ext_image__metadata__cicp__DerivedLuminance.Constant }";
    println!("namespace baport");
    println!("test \u{22}template sliding windows and scores\u{22} {{");
    println!(
        "    let image_input = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{ width: 22u32, height: 22u32, _phantom: (), color: {} , data: [{}] }}",
        color,
        blood_bytes(&image)
    );
    println!(
        "    let template_input = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{ width: 20u32, height: 20u32, _phantom: (), color: {} , data: [{}] }}",
        color,
        blood_bytes(&template)
    );
    println!(
        "    let mask_input = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{ width: 20u32, height: 20u32, _phantom: (), color: {} , data: [{}] }}",
        color,
        blood_bytes(&mask)
    );
    println!("    let input = ImageTemplate {{ image: image_input, template: template_input }}");
    println!("    let mask_input_obj = ImageTemplateMask {{ inner: (input).clone(), mask: mask_input }}");

    let copied = ImageTemplate::new(&image, &template);
    let mut slide_acc = 0.5f32;
    let mut slide_count = 0u32;
    unsafe {
        copied.slide_window_at((1, 1), |i, t| {
            slide_acc = slide_acc * 1.0001 + i * 3.5 + t;
            slide_count += 1;
        })
    };
    println!("    let slide_acc: f32 = 0.5f32");
    println!("    let slide_count: u32 = 0");
    println!("    template_matching__ImageTemplate__a__slide_window_at((input).clone(), (1u32, 1u32), {{ (i: f32, t: f32) -> () => {{");
    println!("        slide_acc = slide_acc * 1.0001f32 + i * 3.5f32 + t");
    println!("        slide_count += 1");
    println!("    }} }})");
    println!("    assert slide_acc == {slide_acc:?}f32");
    println!("    assert slide_count == {slide_count}u32");

    let copied_mask = ImageTemplateMask::new(&image, &template, &mask);
    let mut mask_acc = 0.5f32;
    let mut mask_count = 0u32;
    unsafe {
        copied_mask.slide_window_at((1, 1), |i, t, m| {
            mask_acc = mask_acc * 1.0001 + i * 3.5 + t + m * 0.25;
            mask_count += 1;
        })
    };
    println!("    let mask_acc: f32 = 0.5f32");
    println!("    let mask_count: u32 = 0");
    println!("    template_matching__ImageTemplateMask__a__slide_window_at((mask_input_obj).clone(), (1u32, 1u32), {{ (i: f32, t: f32, m: f32) -> () => {{");
    println!("        mask_acc = mask_acc * 1.0001f32 + i * 3.5f32 + t + m * 0.25f32");
    println!("        mask_count += 1");
    println!("    }} }})");
    println!("    assert mask_acc == {mask_acc:?}f32");
    println!("    assert mask_count == {mask_count}u32");

    for (label, constructor, method) in [
        ("sse", "Sse {}", MatchTemplateMethod::SumOfSquaredErrors),
        ("ssen", "template_matching__methods__SseNormalized_init((input).clone())", MatchTemplateMethod::SumOfSquaredErrorsNormalized),
        ("ccorr", "Ccorr {}", MatchTemplateMethod::CrossCorrelation),
        ("ccorrn", "template_matching__methods__CcorrNormalized_init((input).clone())", MatchTemplateMethod::CrossCorrelationNormalized),
    ] {
        let scored = match_template(&image, &template, method);
        for (x, y) in [(0u32, 0u32), (1, 1), (2, 0)] {
            let expected = scored.get_pixel(x, y)[0];
            let function = match label {
                "sse" => "template_matching__methods__Sse_score_at",
                "ssen" => "template_matching__methods__SseNormalized_score_at",
                "ccorr" => "template_matching__methods__Ccorr_score_at",
                _ => "template_matching__methods__CcorrNormalized_score_at",
            };
            println!(
                "    assert {function}({constructor}, ({x}u32, {y}u32), (input).clone()) == {expected:?}f32"
            );
        }
    }
    for (label, constructor, method) in [
        ("ssem", "SseWithMask {}", MatchTemplateMethod::SumOfSquaredErrors),
        ("ssenm", "template_matching__methods__SseNormalizedWithMask_init((mask_input_obj).clone())", MatchTemplateMethod::SumOfSquaredErrorsNormalized),
        ("ccorrm", "CcorrWithMask {}", MatchTemplateMethod::CrossCorrelation),
        ("ccorrnm", "template_matching__methods__CcorrNormalizedWithMask_init((mask_input_obj).clone())", MatchTemplateMethod::CrossCorrelationNormalized),
    ] {
        let scored = match_template_with_mask(&image, &template, method, &mask);
        for (x, y) in [(0u32, 0u32), (1, 1), (2, 0)] {
            let expected = scored.get_pixel(x, y)[0];
            let function = match label {
                "ssem" => "template_matching__methods__SseWithMask_score_at",
                "ssenm" => "template_matching__methods__SseNormalizedWithMask_score_at",
                "ccorrm" => "template_matching__methods__CcorrWithMask_score_at",
                _ => "template_matching__methods__CcorrNormalizedWithMask_score_at",
            };
            println!(
                "    assert {function}({constructor}, ({x}u32, {y}u32), (mask_input_obj).clone()) == {expected:?}f32"
            );
        }
    }
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            (port / "template_test.blood").write_text(oracle.stdout)

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "template_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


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
            self.assertIn("pub fn find_extremes<T: Copy + BaTrait_std_cmp_PartialOrd + std.Storable>", generated)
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
