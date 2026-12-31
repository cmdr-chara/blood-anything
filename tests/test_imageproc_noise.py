"""Reproduce the pinned imageproc noise streams with local StdRng state."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_compute_intensity import WITNESSES
from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed
from test_imageproc_projected_view import mutable_view
from test_imageproc_unsafe_mutable_methods import CICP, u8_vec
from test_rand_semantic_binding import function_todos, write_probe


ORACLE = r'''
use imageproc::image::{ImageBuffer, Luma, Rgb};
use imageproc::noise::*;
use rand::{SeedableRng, rngs::StdRng};
use rand_distr::{Distribution, Normal, Uniform};

fn main() {
    let mut rng = StdRng::seed_from_u64(42);
    let uniform = Uniform::new(-5.0f64, 32.0).unwrap();
    let normal = Normal::new(0.0f64, 1.0).unwrap();
    let mut digest = 0u64;
    let mut tail = false;
    for _ in 0..32768 {
        let v = normal.sample(&mut rng);
        tail |= v.abs() > 3.654153;
        digest = digest.rotate_left(7) ^ v.to_bits();
        digest = digest.wrapping_add(uniform.sample(&mut rng).to_bits());
    }
    assert!(tail);
    println!("{digest}");
    for &(n, seed, rate, sigma) in &[
        (0u32, 0u64, 0.0, 0.0),
        (3, 42, 1.0, -20.0),
        (37, u64::MAX, 0.41, 98.5),
        (100, 19, 0.0, 38.0),
    ] {
        macro_rules! case {
            ($p:ident, $channels:expr) => {{
                let data = (0..n * $channels + 2).map(|i| (i * 73 + 19) as u8).collect();
                let input = ImageBuffer::<$p<u8>, Vec<u8>>::from_raw(n, 1, data).unwrap();
                let a = gaussian_noise(&input, -3.25, sigma, seed);
                let b = salt_and_pepper_noise(&input, rate, seed);
                let mut direct = input.clone();
                gaussian_noise_mut(&mut direct, -3.25, sigma, seed);
                assert_eq!(direct.as_raw(), a.as_raw());
                direct = input.clone();
                salt_and_pepper_noise_mut(&mut direct, rate, seed);
                assert_eq!(direct.as_raw(), b.as_raw());
                println!("{} {n} {seed} {rate:?} {sigma:?} {:?} {:?} {:?}",
                    stringify!($p), input.as_raw(), a.as_raw(), b.as_raw());
            }};
        }
        case!(Luma, 1);
        case!(Rgb, 3);
    }
}
'''

CLAMP = '''
impl BaTrait_definitions_Clamp<f64> for u8 {
    fn clamp_T(move x: f64) -> Self {
        if x < 255.0f64 { if x > 0.0f64 { x.to_u8() } else { 0u8 } } else { 255u8 }
    }
}
'''


def cases(output):
    yield "namespace baport"
    digest, *rows = output.splitlines()
    yield f"""
test "interleaved uniform and normal draws including tails" {{
    provide {{ BaFfi }} {{
        let rng = baStdSeed(42u64)
        let uniform = baStdUniform(-5.0f64, 32.0f64)
        let normal = baStdNormal(0.0f64, 1.0f64)
        let digest: u64 = 0u64
        for i in 0u64..32768u64 {{
            let v: f64 = baStdGaussian(normal, mut rng)
            digest = digest.rotate_left(7u64) ^ v.to_bits()
            digest = digest.wrapping_add(baStdSample(uniform, mut rng).to_bits())
        }}
        assert digest == {digest}u64
    }}
}}
"""
    for index, row in enumerate(rows):
        kind, width, seed, rate, sigma, arrays = row.split(" ", 5)
        original, gaussian, salt = json.loads("[" + arrays.replace("] [", "], [") + "]")
        pixel = f"Ext_image__{kind}<u8>"
        yield f'test "seeded image {index}" {{'
        yield f'    let input = Ext_image__ImageBuffer<{pixel}, Vec<u8>> {{ width: {width}u32, height: 1u32, _phantom: (), color: {CICP}, data: [{u8_vec(original)}] }}'
        for name, args, expected in [
            ("gaussian_noise", f"-3.25f64, {sigma}f64", gaussian),
            ("salt_and_pepper_noise", f"{rate}f64", salt),
        ]:
            yield '    provide { BaFfi } {'
            yield f'        let output = {name}<u8, {pixel}>(input, {args}, {seed}u64)'
            yield f'        assert output.data == [{u8_vec(expected)}]'
            yield '        let direct = input.clone()'
            yield f'        {name}_mut<u8, {pixel}>(mut direct, {args}, {seed}u64)'
            yield '        assert direct.data == output.data'
            yield f'        assert input.data == [{u8_vec(original)}]'
            yield '    }'
        yield '}'


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocNoise(unittest.TestCase):
    def test_seeded_noise_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        self.assertEqual(subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=checkout, text=True
        ).strip(), pinned["image-rs/imageproc"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run([*CLI, checkout / "Cargo.toml", port], check=True, capture_output=True)
            todos = function_todos(json.loads((port / "translation.json").read_text()))
            for name in ("gaussian_noise", "salt_and_pepper_noise"):
                for suffix in ("", "_mut"):
                    self.assertIsNone(todos[f"noise::{name}{suffix}"], todos[f"noise::{name}{suffix}"])
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(ORACLE)
            (root / "Cargo.toml").write_text(f'''
[package]
name = "imageproc-noise-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
rand = "=0.10.5"
rand_distr = "=0.6.0"
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
''')
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=root, text=True, capture_output=True)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            with (port / "port.blood").open("a") as out:
                out.write(WITNESSES + CLAMP)
                out.write(mutable_view("Ext_image__Luma<u8>", 1, "u8"))
                out.write(mutable_view("Ext_image__Rgb<u8>", 3, "u8"))
            (port / "noise_test.blood").write_text("\n".join(cases(oracle.stdout)) + "\n")
            native = subprocess.run(
                ["blood", "test", "noise_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, (native.stdout + native.stderr)[:3000])
            self.assertIn("executed=9 passed=9", native.stdout)

    def test_unsupported_distributions_and_generators(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = write_probe(root, "badstreams", r'''
use rand::{SeedableRng, rngs::{SmallRng, StdRng}, distr::{Distribution, Uniform}};
pub fn different_generator(seed: u64) -> f64 {
    let mut rng = SmallRng::seed_from_u64(seed);
    let uniform = Uniform::new(0.0, 1.0).unwrap();
    uniform.sample(&mut rng)
}
pub fn different_precision(seed: u64) -> f32 {
    let mut rng = StdRng::seed_from_u64(seed);
    let uniform = Uniform::new(0.0f32, 1.0f32).unwrap();
    uniform.sample(&mut rng)
}
''')
            port = root / "port"
            subprocess.run([*CLI, crate / "Cargo.toml", port], check=True)
            todos = function_todos(json.loads((port / "translation.json").read_text()))
            for name in ("different_generator", "different_precision"):
                self.assertIsNotNone(todos[name])
