"""Compare the pinned imageproc functions built on ImageBuffer::from_fn with Rust."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, installed
from test_imageproc_warp import witness


NAMES = [
    "crop", "transpose", "filter_parallel", "filter_clamped_parallel", "match_template",
    "match_template_parallel", "match_template_with_mask", "match_template_with_mask_parallel",
    "match_template_2", "match_template_parallel_2",
]

RUST = r"""
use imageproc::compose::crop;
use imageproc::filter::{filter_clamped_parallel, filter_parallel};
use imageproc::image::{math::Rect, ImageBuffer, Luma, Pixel, Rgb, Rgba};
use imageproc::kernel::Kernel;
use imageproc::template_matching::*;

trait Lit: Copy { fn lit(self) -> String; fn of(v: u32) -> Self; const TY: &'static str; }
impl Lit for u8 {
    fn lit(self) -> String { format!("{self}u8") }
    fn of(v: u32) -> u8 { (v * 37 % 256) as u8 }
    const TY: &'static str = "u8";
}
impl Lit for f32 {
    fn lit(self) -> String { format!("f32.from_bits({}u32)", self.to_bits()) }
    fn of(v: u32) -> f32 { (v * 37 % 101) as f32 / 7.0 - 5.5 }
    const TY: &'static str = "f32";
}
type Img<P> = ImageBuffer<P, Vec<<P as Pixel>::Subpixel>>;

fn list<T: Lit>(v: &[T]) -> String {
    v.iter().map(|x| x.lit()).collect::<Vec<_>>().join(", ")
}
fn image<P: Pixel>(name: &str, i: &Img<P>) -> String where P::Subpixel: Lit {
    format!("mk_{name}({}u32, {}u32, move [{}])", i.width(), i.height(), list(i.as_raw()))
}
fn build<P: Pixel>(w: u32, h: u32, seed: u32) -> Img<P> where P::Subpixel: Lit {
    let n = P::CHANNEL_COUNT as u32;
    ImageBuffer::from_raw(w, h, (0..w * h * n).map(|v| P::Subpixel::of(v * v + seed)).collect()).unwrap()
}
fn emit<P: Pixel>(id: &mut u32, what: &str, name: &str, setup: String, call: String, out: Img<P>) where P::Subpixel: Lit {
    *id += 1;
    let values = list(out.as_raw());
    let diagnose = if name.ends_with("_f32") {
        format!("let wanted: Vec<f32> = [{values}]\n    assert actual.data.len() == wanted.len()\n    for i in 0..wanted.len() {{ assert actual.data[i].to_bits() == wanted[i].to_bits() }}\n    ")
    } else { String::new() };
    println!("test \"{what} {name} {id}\" {{\n    {setup}\n    let actual = {call}\n    {diagnose}same_{name}(actual, {}u32, {}u32, [{values}])\n}}",
        out.width(), out.height());
}

fn crops<P: Pixel>(id: &mut u32, name: &str) where P::Subpixel: Lit {
    let sub = <P::Subpixel as Lit>::TY;
    let ty = format!("Ext_image__{}<{sub}>", name.split('_').next().unwrap());
    let img = build::<P>(5, 4, 3);
    for (x, y, width, height) in [(0, 0, 5, 4), (1, 2, 3, 2), (4, 3, 1, 1), (0, 1, 5, 1), (2, 0, 1, 4), (5, 4, 0, 0), (1, 1, 0, 2), (1, 1, 2, 0)] {
        emit(id, "crop", name, format!("let source = {}", image(name, &img)),
            format!("crop<{sub}, {ty}>(source, Ext_image__math__Rect {{ x: {x}u32, y: {y}u32, width: {width}u32, height: {height}u32 }})"),
            crop(&img, Rect { x, y, width, height }));
    }
}

fn filters(id: &mut u32) {
    let kernels: [(Vec<f32>, u32, u32); 4] = [
        (vec![1.0], 1, 1),
        (vec![0.0, -1.0, 0.0, -1.0, 5.0, -1.0, 0.0, -1.0, 0.0], 3, 3),
        (vec![0.1, 0.2, 0.3, -0.4], 2, 2),
        (vec![0.11, 0.22, 0.33, 0.2, 0.14], 5, 1),
    ];
    for (w, h) in [(1, 1), (5, 4), (3, 6)] {
        for (data, kw, kh) in &kernels {
            let kernel = Kernel::new(data, *kw, *kh);
            let k = format!("let weights: [f32; {}] = [{}]", data.len(), list(data));
            let kb = format!("Kernel<f32> {{ data: weights, width: {kw}u32, height: {kh}u32 }}");
            let img = build::<Luma<u8>>(w, h, 11);
            let source = format!("let source = {}\n    {k}", image("Luma_u8", &img));
            let out: Img<Luma<f32>> = filter_parallel(&img, kernel, |v: f32| v * 0.5 - 1.0);
            emit(id, "filter", "Luma_f32", source.clone(),
                format!("filter_parallel<u8, Ext_image__Luma<u8>, f32, f32, Ext_image__Luma<f32>>(source, move {kb}, {{ (v: f32) -> f32 => v * 0.5f32 - 1.0f32 }})"), out);
            let out: Img<Luma<u8>> = filter_clamped_parallel(&img, kernel);
            emit(id, "clamped", "Luma_u8", source,
                format!("filter_clamped_parallel<Ext_image__Luma<u8>, u8, Ext_image__Luma<u8>, f32, u8>(source, move {kb})"), out);
            let img = build::<Rgb<u8>>(w, h, 5);
            let source = format!("let source = {}\n    {k}", image("Rgb_u8", &img));
            let out: Img<Rgb<u8>> = filter_clamped_parallel(&img, kernel);
            emit(id, "clamped", "Rgb_u8", source,
                format!("filter_clamped_parallel<Ext_image__Rgb<u8>, u8, Ext_image__Rgb<u8>, f32, u8>(source, move {kb})"), out);
        }
    }
}

fn templates(id: &mut u32) {
    use MatchTemplateMethod as M;
    let n = "Luma_u8";
    for (w, h, tw, th) in [(1, 1, 1, 1), (6, 5, 2, 3), (4, 4, 4, 4), (5, 3, 1, 3)] {
        for zero in [false, true] {
            let img = if zero { ImageBuffer::new(w, h) } else { build::<Luma<u8>>(w, h, 9) };
            let template = build::<Luma<u8>>(tw, th, 2);
            let mask = build::<Luma<u8>>(tw, th, 1);
            let setup = format!("let source = {}\n    let template = {}\n    let mask = {}", image(n, &img), image(n, &template), image(n, &mask));
            for (method, m) in [
                (M::SumOfSquaredErrors, "SumOfSquaredErrors"), (M::SumOfSquaredErrorsNormalized, "SumOfSquaredErrorsNormalized"),
                (M::CrossCorrelation, "CrossCorrelation"), (M::CrossCorrelationNormalized, "CrossCorrelationNormalized"),
            ] {
                let mb = format!("MatchTemplateMethod.{m}");
                emit(id, "match", "Luma_f32", setup.clone(), format!("match_template(source, template, {mb})"), match_template(&img, &template, method));
                emit(id, "match parallel", "Luma_f32", setup.clone(), format!("match_template_parallel(source, template, {mb})"), match_template_parallel(&img, &template, method));
                emit(id, "match mask", "Luma_f32", setup.clone(), format!("match_template_with_mask(source, template, {mb}, mask)"), match_template_with_mask(&img, &template, method, &mask));
                emit(id, "match mask parallel", "Luma_f32", setup.clone(), format!("match_template_with_mask_parallel(source, template, {mb}, mask)"), match_template_with_mask_parallel(&img, &template, method, &mask));
            }
        }
    }
}

fn main() {
    let id = &mut 0;
    crops::<Luma<u8>>(id, "Luma_u8");
    crops::<Rgb<u8>>(id, "Rgb_u8");
    crops::<Rgba<u8>>(id, "Rgba_u8");
    crops::<Rgb<f32>>(id, "Rgb_f32");
    for (w, h) in [(1, 1), (5, 2), (3, 4), (0, 3)] {
        let img = build::<Luma<f32>>(w, h, 4);
        emit(id, "transpose", "Luma_f32", format!("let source = {}", image("Luma_f32", &img)), "transpose(source)".into(), imageproc::ba_transpose(&img));
    }
    filters(id);
    templates(id);
}
"""

EXTRA = """
impl BaTrait_std_convert_Into<f32> for u8 {
    fn into_T(move arg0: Self) -> f32 { arg0.to_f32() }
}
impl BaTrait_definitions_Clamp<f32> for u8 {
    fn clamp_T(move x: f32) -> Self {
        if x < 255.0f32 { if x > 0.0f32 { x.to_u8() } else { 0u8 } } else { 255u8 }
    }
}
"""


def channel(name, sub):
    ty = f"Ext_image__{name}<{sub}>"
    count = {"Luma": 1, "Rgb": 3}[name]
    return f"""
impl BaTrait_map_WithChannel<{sub}, {ty}> for {ty} {{ fn pixel_CHANNEL_COUNT() -> u8 {{ {count}u8 }} }}
impl BaOwned_BaTrait_image_Pixel_channels<{sub}> for {ty} {{
    fn snapshot(p: Self) -> Vec<{sub}> {{ p.field0[..].to_vec() }}
}}
"""


@unittest.skipUnless(installed(), "needs the pinned tools and imageproc")
class ImageprocFromFn(unittest.TestCase):
    def test_from_fn_family_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run([*CLI, IMAGEPROC / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            items = {f["name"]: f for f in json.loads((port / "translation.json").read_text())["functions"]}
            for name in NAMES:
                self.assertIsNone(items[name]["todo"], name)
            crate = root / "imageproc"
            shutil.copytree(IMAGEPROC, crate, ignore=shutil.ignore_patterns("target", ".git"))
            for path, code in [
                ("src/image_hash/signals.rs", "pub(crate) fn ba_transpose(img: &Image<Luma<f32>>) -> Image<Luma<f32>> { transpose(img) }"),
                ("src/image_hash/mod.rs", "pub(crate) use self::signals::ba_transpose;"),
                ("src/lib.rs", "/// Exposes the private transpose.\npub fn ba_transpose(img: &definitions::Image<image::Luma<f32>>) -> definitions::Image<image::Luma<f32>> { image_hash::ba_transpose(img) }"),
            ]:
                with (crate / path).open("a") as out:
                    out.write("\n" + code + "\n")
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(f"""
[package]
name = "imageproc-from-fn-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
imageproc = {{ path = {json.dumps(str(crate))}, default-features = false, features = ["rayon", "fft"] }}
# Match the pinned source crate's own dev optimization profile.
[profile.dev]
opt-level = 1
""")
            (oracle / "src/main.rs").write_text(RUST)
            run = subprocess.run(["cargo", "run", "--quiet"], cwd=oracle, capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr)
            count = run.stdout.count('test "')
            witnesses = "".join(witness(*args) for args in [
                ("Luma", 1, "u8"), ("Rgb", 3, "u8"), ("Rgba", 4, "u8"), ("Rgb", 3, "f32"), ("Luma", 1, "f32"),
            ]) + channel("Luma", "u8") + channel("Rgb", "u8") + EXTRA
            (port / "from_fn_oracle.blood").write_text("namespace baport\n" + witnesses + run.stdout)
            native = subprocess.run(
                ["blood", "--db", str(root / "db"), "test", "--engine", "native", "from_fn_oracle.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            if keep := os.environ.get("BA_KEEP"):
                Path(keep).write_text(output)
                Path(keep + ".blood").write_text((port / "from_fn_oracle.blood").read_text())
            self.assertEqual(native.returncode, 0, output[-6000:])
            self.assertIn(f"executed={count} passed={count} failed=0 skipped=0 refused=0", output)

    def test_owned_capture_stays_todo(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f"""
[package]
name = "grid-negative"
version = "0.1.0"
edition = "2021"
[dependencies]
imageproc = {{ path = {json.dumps(str(IMAGEPROC))}, default-features = false }}
""")
            (root / "src/lib.rs").write_text("""
use imageproc::image::{ImageBuffer, Luma};
pub fn owned(w: u32, h: u32) -> ImageBuffer<Luma<u8>, Vec<u8>> {
    let v = vec![1u8, 2, 3];
    ImageBuffer::from_fn(w, h, move |x, _| Luma([v[(x % 3) as usize]]))
}
""")
            subprocess.run([*CLI, root / "Cargo.toml", root / "port"], check=True, capture_output=True)
            [item] = json.loads((root / "port/translation.json").read_text())["functions"]
            self.assertEqual(item["todo"], "grid constructor callback drop")


if __name__ == "__main__":
    unittest.main()
