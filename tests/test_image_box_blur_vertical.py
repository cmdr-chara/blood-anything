"""Direct Rust/Blood comparison for image's private vertical box blur."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, ROOT, installed


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageBoxBlurVertical(unittest.TestCase):
    def test_pinned_instances_match_rust(self):
        checkout = IMAGE.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/image"])
        source = (checkout / "src/imageops/fast_blur.rs").read_text()
        trait_start = source.index("pub(crate) trait BlurAccumulator<T>:")
        trait_end = source.index("impl<T: Primitive> BlurAccumulator<T> for f32", trait_start)
        accumulator = source[trait_start:trait_end].strip()
        vertical_start = source.index("fn box_blur_vertical_pass<P: Primitive, A: BlurAccumulator<P>>")
        vertical_end = source.index("\n#[cfg(test)]", vertical_start)
        vertical = source[vertical_start:vertical_end].strip()
        self.assertIn("dst.chunks_exact_mut(dst_stride).zip(0..height as usize)", vertical)
        self.assertIn("zip(buffer.iter_mut())", vertical)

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
                "box_blur_vertical_pass__u8_u32",
            ]:
                self.assertIsNone(instances[name]["todo"], instances[name])
            for name in [
                "box_blur_vertical_pass_strategy__color__Luma_u8_",
                "box_blur_vertical_pass_strategy__color__Rgba_u8_",
            ]:
                self.assertIsNone(instances[name]["todo"], instances[name])

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f'''
[package]
name = "image-vertical-blur-oracle"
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

''' + accumulator + "\n\n" + vertical + r'''

fn blood_vec<T: ToString>(values: &[T], suffix: &str) -> String {
    values.iter().map(|x| format!("{}{}", x.to_string(), suffix)).collect::<Vec<_>>().join(", ")
}
fn print_case_u8(tag: &str, src: &[u8], dst: &[u8], width: u32, height: u32, radius: usize, n: usize) {
    let stride = width as usize * n;
    println!("    {{");
    println!("        let src{tag} = [{}]", blood_vec(src, "u8"));
    println!("        let dst{tag}: Vec<u8> = [{}]", blood_vec(&vec![0u8; dst.len()], "u8"));
    println!("        box_blur_vertical_pass__u8_u32(src{tag}, {}u64, mut dst{tag}[..], {}u64, {}u32, {}u32, {}u64, {}u64)", stride, stride, width, height, radius, n);
    println!("        assert dst{tag} == [{}]", blood_vec(dst, "u8"));
    println!("    }}");
}
fn run_u8(case: usize, width: u32, height: u32, radius: usize, n: usize) {
    let len = width as usize * height as usize * n;
    let src: Vec<u8> = (0..len).map(|x| ((x * 19 + case * 31 + 7) % 251) as u8).collect();
    let mut dst = vec![0u8; len];
    box_blur_vertical_pass::<u8, u32>(&src, width as usize * n, &mut dst, width as usize * n, width, height, radius, n);
    print_case_u8(&case.to_string(), &src, &dst, width, height, radius, n);
}

fn main() {
    println!("namespace baport");
    println!("test \u{22}vertical box blur pinned instances\u{22} {{");
    run_u8(0, 3, 4, 1, 1);
    run_u8(1, 2, 3, 2, 2);
    run_u8(2, 1, 5, 3, 1);
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            (port / "vertical_blur_test.blood").write_text(oracle.stdout)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "vertical_blur_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output)
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
