"""Private GIF and PNG byte-row comparisons against the pinned image sources."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_png_copy_pixel_bytes import blood_u8s
from test_image_resize_dimensions import CLI, IMAGE, ROOT, installed


GIF = [
    ("Any", [2, 4, 6, 8, 1, 3, 5, 7], [9, 8, 7, 0, 3, 4, 5, 1]),
    ("Background", [2, 3, 4, 5, 7, 8, 9, 10, 11], [5, 4, 3, 0, 99]),
    ("Keep", [5, 6, 7, 8, 9], [1, 2, 3, 255, 7, 6, 5, 0, 11]),
    ("Previous", [1, 4, 5, 6, 2, 4, 6, 8], [5, 4, 3, 0, 1, 2, 3, 255]),
    ("Previous", [1, 2, 3], [4, 3, 2, 0]),
]


def oracle(root, checkout):
    gif = (checkout / "src/codecs/gif.rs").read_text()
    gif = gif[gif.index("fn blend_and_dispose_region("):gif.index("\nstruct FrameInfo {")]
    png = (checkout / "src/codecs/png.rs").read_text()
    png = png[png.index("    fn inner<P: crate::Pixel>", png.index("fn blend_pixel_bytes(")):
              png.index("\n    let row_transformer =", png.index("fn blend_pixel_bytes("))]
    lines = []
    for mode, a, b in GIF:
        lines.extend([
            f"let mut a = {a}; let mut b = {b};",
            f"blend_and_dispose_region(DisposalMethod::{mode}, &mut a, &mut b);",
            'println!("{:?}\\n{:?}", a, b);',
        ])
    (root / "src").mkdir()
    (root / "src/main.rs").write_text(f"""
use gif::DisposalMethod;
use image::{{Pixel, Rgb, Rgba}};

{gif}
{png}

fn main() {{
    {" ".join(lines)}
    let mut dst = [201u8; 11];
    let src = [0u8, 55, 190, 11, 33, 99, 67, 45];
    inner::<Rgb<u8>>(&mut dst, &src);
    println!("{{:?}}", dst);
    let mut words = [1234u16; 7];
    let samples = [1u16, 512, 65000, 255, 1717, 55555, 901, 181, 4];
    let dst: &mut [u8] = bytemuck::cast_slice_mut(&mut words);
    let src: &[u8] = bytemuck::cast_slice(&samples);
    println!("{{:?}}\\n{{:?}}", dst, src);
    inner::<Rgb<u16>>(dst, src);
    println!("{{:?}}", dst);
    std::panic::set_hook(Box::new(|_| {{}}));
    for (a, b) in [(0usize, 1usize), (1, 1), (0, 2)] {{
        let bad = std::panic::catch_unwind(|| {{
            let mut out = [0u16; 3];
            let buf: &mut [u8] = bytemuck::cast_slice_mut(&mut out);
            let end = buf.len() - b;
            inner::<Rgb<u16>>(&mut buf[a..end], src)
        }});
        println!("{{}}", bad.is_err());
    }}
    let bad = std::panic::catch_unwind(|| {{
        let mut out = [0u16; 3];
        let buf: &mut [u8] = bytemuck::cast_slice_mut(&mut out);
        inner::<Rgb<u16>>(buf, &src[1..3]);
    }});
    println!("{{}}", bad.is_err());
}}
""")
    (root / "Cargo.toml").write_text(f"""
[package]
name = "image-blend-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = {{ path = {json.dumps(str(checkout))}, default-features = false }}
gif = "0.14.1"
bytemuck = "1"
""")
    out = subprocess.run(["cargo", "run", "--quiet"], cwd=root, text=True, capture_output=True)
    if out.returncode:
        raise AssertionError(out.stderr)
    return [json.loads(line) for line in out.stdout.splitlines()]


def rgb_witness(t):
    return f"""
impl BaPacked_inner<{t}> for Rgb<{t}> {{
    fn count() -> u8 {{ 3u8 }}
    fn load_mut(mut row: [{t}]) -> Rgb<{t}> {{
        let loan = color__Rgb_T__from_slice_mut<{t}>(mut row)
        baGet_color__Rgb_T__from_slice_mut<{t}>(loan, 0u64)
    }}
    fn load(row: [{t}]) -> Rgb<{t}> {{ color__Rgb_T__from_slice<{t}>(row) }}
    fn apply(mut dst: Rgb<{t}>, src: Rgb<{t}>) -> () {{
        color__Rgb_T__blend<{t}>(mut dst, src)
    }}
    fn store(mut row: [{t}], value: Rgb<{t}>) -> () {{
        let loan = color__Rgb_T__from_slice_mut<{t}>(mut row)
        baSet_color__Rgb_T__from_slice_mut<{t}>(mut loan, 0u64, value)
    }}
}}
"""


def native(root, port, results):
    lines = []
    for i, (mode, a, b) in enumerate(GIF):
        lines.extend([
            f"    let a{i} = {blood_u8s(a)}",
            f"    let b{i} = {blood_u8s(b)}",
            f"    blend_and_dispose_region(.{mode}, mut a{i}, mut b{i})",
            f"    assert a{i} == {blood_u8s(results[2*i])}",
            f"    assert b{i} == {blood_u8s(results[2*i+1])}",
        ])
    expected, dst, src, wide, *panics = results[2*len(GIF):]
    assert panics == [True, True, False, True]
    (port / "word_witness.blood").write_text(
        "namespace baport\n" + rgb_witness("u8") + rgb_witness("u16")
    )
    (port / "blend_rows_test.blood").write_text(f"""namespace baport
test "zipped GIF buffers" {{
{chr(10).join(lines)}
}}
test "PNG native words and incomplete groups" {{
    let dst = {blood_u8s([201]*11)}
    inner<Rgb<u8>, u8>(mut dst, {blood_u8s([0,55,190,11,33,99,67,45])}, 1u64, 1u64)
    assert dst == {blood_u8s(expected)}
    let wide = {blood_u8s(dst)}
    inner<Rgb<u16>, u16>(mut wide, {blood_u8s(src)}, 0u64, 0u64)
    assert wide == {blood_u8s(wide)}
    let short = [1u8, 2u8, 3u8, 4u8]
    inner<Rgb<u16>, u16>(mut short, {blood_u8s(src)}, 0u64, 0u64)
    assert short == [1u8, 2u8, 3u8, 4u8]
}}
""")
    env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
    test = subprocess.run(
        ["blood", "test", "blend_rows_test.blood", "--engine", "native", "--db", root / "native.db"],
        cwd=port, env=env, capture_output=True, text=True,
    )
    output = test.stdout + test.stderr
    if test.returncode or "executed=2 passed=2 failed=0 skipped=0 refused=0" not in output:
        raise AssertionError(output[-3000:])
    (port / "invalid_rows.blood").write_text("""namespace baport
test "odd target byte count" {
    let dst = [1u8, 2u8, 3u8, 4u8, 5u8]
    inner<Rgb<u16>, u16>(mut dst, [1u8, 2u8], 0u64, 0u64)
}
test "unaligned target" {
    let dst = [1u8, 2u8, 3u8, 4u8]
    inner<Rgb<u16>, u16>(mut dst, [1u8, 2u8], 1u64, 0u64)
}
test "unaligned source" {
    let dst = [1u8, 2u8, 3u8, 4u8, 5u8, 6u8]
    inner<Rgb<u16>, u16>(mut dst, [1u8, 2u8], 0u64, 1u64)
}
""")
    invalid = subprocess.run(
        ["blood", "test", "invalid_rows.blood", "--engine", "native", "--db", root / "invalid.db"],
        cwd=port, env=env, capture_output=True, text=True,
    )
    output = invalid.stdout + invalid.stderr
    if (invalid.returncode != 1
            or "executed=3 passed=0 failed=3 skipped=0 refused=0" not in output
            or output.count("assertion_failed in baport:baport.inner") != 3):
        raise AssertionError(output[-3000:])


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageBlendRows(unittest.TestCase):
    def test_blending_matches_rust(self):
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        checkout = IMAGE.resolve()
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/image"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            results = oracle(root, checkout)
            port = root / "port"
            subprocess.run([*CLI, checkout / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {f["rust"]: f for f in report["functions"]}
            for name in ("codecs::gif::blend_and_dispose_region", "codecs::png::blend_pixel_bytes::inner"):
                self.assertIsNone(items[name]["todo"])
            native(root, port, results)

    def test_refuses_unchecked_pack_effects(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "pack.rs"
            fixture.write_text("""
#[repr(transparent)]
#[derive(Copy, Clone)]
pub struct Quad<T>([T; 4]);
impl<T: Copy> Quad<T> {
    pub fn pack(s: &mut [T]) -> &mut [Self] {
        let n = s.len() / 4;
        unsafe { std::slice::from_raw_parts_mut(s.as_mut_ptr() as *mut Self, n) }
    }
}

fn patch(mode: u8, a: &mut Quad<u8>, b: &mut Quad<u8>) {
    if mode == 0 { *a = *b; } else { *b = *a; }
}
fn select() -> u8 { panic!("must not be hoisted or dropped") }
pub fn side_effect(a: &mut [u8], b: &mut [u8]) {
    let a = Quad::<u8>::pack(a);
    let b = Quad::<u8>::pack(b);
    for (x, y) in a.iter_mut().zip(b.iter_mut()) {
        patch(select(), x, y);
    }
}
pub fn another_write(mode: u8, a: &mut [u8], b: &mut [u8]) {
    let a = Quad::<u8>::pack(a);
    let b = Quad::<u8>::pack(b);
    for (x, y) in a.iter_mut().zip(b.iter_mut()) {
        patch(mode, x, y);
        x.0[2] += 1;
    }
}

// A local namesake must never acquire the verified bytemuck contract.
mod bytemuck {
    pub fn cast_slice_mut<A, B>(_: &mut [A]) -> &mut [B] { panic!("wrong cast") }
    pub fn cast_slice<A, B>(_: &[A]) -> &[B] { panic!("wrong cast") }
}
pub trait Record: Copy {
    type Word: Copy;
    const COUNT: u8;
    fn read_mut(slice: &mut [Self::Word]) -> &mut Self;
    fn read(slice: &[Self::Word]) -> &Self;
    fn apply(&mut self, other: &Self);
}
pub fn impostor<R: Record>(dst: &mut [u8], src: &[u8]) {
    let a = bytemuck::cast_slice_mut::<_, R::Word>(dst);
    let b = bytemuck::cast_slice::<_, R::Word>(src);
    for (x, y) in a.chunks_exact_mut(usize::from(R::COUNT)).zip(b.chunks_exact(usize::from(R::COUNT))) {
        R::read_mut(x).apply(R::read(y));
    }
}
""")
            port = root / "port"
            subprocess.run([*CLI, fixture, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f for f in report["functions"]}
            self.assertIsNone(items["Quad_T__pack"]["todo"])
            self.assertNotIn("BaPacked_impostor", (port / "port.blood").read_text())
            for name in ("side_effect", "another_write"):
                self.assertIsNotNone(items[name]["todo"])


if __name__ == "__main__":
    unittest.main()
