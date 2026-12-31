"""Direct Rust/Blood comparison for image's private horizontal box blur."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, ROOT, installed


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageBoxBlurHorizontal(unittest.TestCase):
    def test_pinned_instances_match_rust(self):
        checkout = IMAGE.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/image"])
        source = (checkout / "src/imageops/fast_blur.rs").read_text()
        trait_start = source.index("pub(crate) trait BlurAccumulator<T>:")
        trait_end = source.index("impl<T: Primitive> BlurAccumulator<T> for f32", trait_start)
        accumulator = source[trait_start:trait_end].strip()
        horizontal_start = source.index("fn box_blur_horizontal_pass<P: Primitive, A: BlurAccumulator<P>, const CN: usize>")
        horizontal_end = source.index("\n#[allow(clippy::too_many_arguments)]", horizontal_start)
        horizontal = source[horizontal_start:horizontal_end].strip()
        self.assertIn("dst.as_chunks_mut::<CN>().0.iter_mut()", horizontal)
        self.assertIn(".zip(advanced_kernel_part_chunks)", horizontal)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            instances = {item["name"]: item for item in report["instances"]}
            for name in [
                "box_blur_horizontal_pass__u8_u32_1",
                "box_blur_horizontal_pass__u8_u32_4",
            ]:
                self.assertIsNone(instances[name]["todo"], instances[name])
            for name in [
                "box_blur_horizontal_pass_strategy__color__Luma_u8_",
                "box_blur_horizontal_pass_strategy__color__Rgba_u8_",
            ]:
                self.assertIsNone(instances[name]["todo"], instances[name])

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "image-horizontal-blur-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = {{ path = {json.dumps(str(checkout))}, default-features = false }}
num-traits = "0.2.19"
''')
            (root / "src/main.rs").write_text('''
use image::Primitive;
use std::ops::{Add, AddAssign, Sub, SubAssign};

trait SafeAdd<S> {
    fn safe_add(&self, rhs: S) -> Result<S, ()>;
}
impl SafeAdd<usize> for usize {
    #[inline]
    fn safe_add(&self, rhs: usize) -> Result<usize, ()> {
        self.checked_add(rhs).ok_or(())
    }
}

#[inline]
fn test_radius_size(bound: usize, radius: usize) {
    match bound.safe_add(radius) {
        Ok(_) => {}
        Err(_) => panic!("Radius overflowed maximum possible size"),
    }
}

''' + accumulator + "\n\n" + horizontal + r'''

fn blood_vec<T: ToString>(values: &[T], suffix: &str) -> String {
    values.iter().map(|x| format!("{}{}", x.to_string(), suffix)).collect::<Vec<_>>().join(", ")
}
fn print_case_u8(tag: &str, cn: usize, src: &[u8], dst: &[u8], width: u32, radius: usize) {
    let stride = width as usize * cn;
    println!("    {{");
    println!("        let src{tag} = [{}]", blood_vec(src, "u8"));
    println!("        let dst{tag}: Vec<u8> = [{}]", blood_vec(&vec![0u8; dst.len()], "u8"));
    println!("        box_blur_horizontal_pass__u8_u32_{cn}(src{tag}, {}u64, mut dst{tag}[..], {}u64, {}u32, {}u64)", stride, stride, width, radius);
    println!("        assert dst{tag} == [{}]", blood_vec(dst, "u8"));
    println!("    }}");
}
fn run_u8(case: usize, width: u32, rows: usize, radius: usize, cn: usize) {
    let stride = width as usize * cn;
    let len = rows * stride;
    let src: Vec<u8> = (0..len).map(|x| ((x * 19 + case * 31 + 7) % 251) as u8).collect();
    let mut dst = vec![0u8; len];
    match cn {
        1 => box_blur_horizontal_pass::<u8, u32, 1>(&src, stride, &mut dst, stride, width, radius),
        2 => box_blur_horizontal_pass::<u8, u32, 2>(&src, stride, &mut dst, stride, width, radius),
        3 => box_blur_horizontal_pass::<u8, u32, 3>(&src, stride, &mut dst, stride, width, radius),
        4 => box_blur_horizontal_pass::<u8, u32, 4>(&src, stride, &mut dst, stride, width, radius),
        _ => unreachable!(),
    }
    print_case_u8(&case.to_string(), cn, &src, &dst, width, radius);
}

fn print_fast_case_u8(tag: &str, input: &[u8], output: &[u8], width: u32, height: u32, sigma: &str) {
    println!("    {{");
    println!("        let rgb{tag} = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}");
    println!("        let input{tag} = ImageBuffer<Luma<u8>, Vec<u8>> {{ width: {}u32, height: {}u32, _phantom: (), color: rgb{tag}, data: [{}] }}", width, height, blood_vec(input, "u8"));
    println!("        let blurred{tag} = fast_blur__color__Luma_u8_(input{tag}, {}f32)", sigma);
    println!("        assert blurred{tag}.width == {}u32", width);
    println!("        assert blurred{tag}.height == {}u32", height);
    println!("        assert blurred{tag}.data == [{}]", blood_vec(output, "u8"));
    println!("    }}");
}
fn run_fast_u8(case: usize, width: u32, height: u32, sigma: f32, sigma_text: &str) {
    let len = width as usize * height as usize;
    let data: Vec<u8> = (0..len).map(|x| ((x * 23 + case * 17 + 5) % 251) as u8).collect();
    let input = image::ImageBuffer::<image::Luma<u8>, Vec<u8>>::from_raw(width, height, data.clone()).unwrap();
    let output = image::imageops::fast_blur(&input, sigma);
    print_fast_case_u8(&case.to_string(), &data, output.as_raw(), width, height, sigma_text);
}

fn main() {
    println!("namespace baport");
    println!("test \u{22}horizontal box blur pinned instances\u{22} {{");
    run_u8(0, 5, 3, 1, 1);
    run_u8(1, 4, 2, 2, 2);
    run_u8(2, 7, 2, 1, 4);
    run_u8(3, 5, 2, 1, 3);
    run_u8(4, 2, 3, 3, 1);
    println!("}}");
    println!("test \u{22}fast blur end-to-end instance\u{22} {{");
    run_fast_u8(0, 4, 3, 0.5, "0.5");
    run_fast_u8(1, 5, 4, 1.4, "1.4");
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            fixture = oracle.stdout
            if "BaFfi" in instances["fast_blur__color__Luma_u8_"]["needs"]:
                fixture = fixture.replace('test "fast blur end-to-end instance" {',
                                          'test "fast blur end-to-end instance" {\n    provide { BaFfi } {', 1)
                fixture = fixture.rstrip() + "\n}\n"
            (port / "horizontal_blur_test.blood").write_text(fixture)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "horizontal_blur_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output)
            self.assertIn(
                "ok listed=0 picked=2 executed=2 passed=2 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
