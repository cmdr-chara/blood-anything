"""Differential tests of projected callbacks and ordered slice-tuple iteration."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

from test_imageproc_edges import image
from test_imageproc_histogram import WITNESS
from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed
from test_imageproc_projected_view import mutable_view


GRAY = "gradients__image__Luma_u8__F_image__Luma_u16_"
RGB = "gradients__image__Rgb_u8__F_image__Luma_u16_"
MAP = "sobel_gradient_map__image__Luma_u8__F_image__Luma_u16_"

GENERIC = ("<Ext_image__Luma<u16>, Ext_image__Luma<i16>, u8, Ext_image__Luma<u8>, "
           "u16, Ext_image__Luma<u16>>")


def channel_witness(channel, low, high):
    pixel = f"Ext_image__Luma<{channel}>"
    return mutable_view(pixel, 1, channel) + f"""
impl BaTrait_std_clone_Clone for {pixel} {{
    fn clone_from(mut dst: Self, src: Self) -> () {{ dst = src }}
    fn clone_op(p: Self) -> Self {{ p }}
}}
impl BaTrait_image_Pixel<{channel}> for {pixel} {{
    fn CHANNEL_COUNT() -> u8 {{ 1u8 }}
    fn blend(mut dst: Self, src: Self) -> () {{ dst = src }}
    fn channels(p: Self) -> [{channel}] {{ p.field0[..] }}
    fn from_slice(data: [{channel}]) -> Self {{
        assert data.len() == 1
        {pixel} {{ field0: [data[0]] }}
    }}
    fn map2__move_Self_Subpixel__move_Self_Subpixel_____Self_Subpixel(p: Self, b: Self, f: (move {channel}, move {channel}) -> {channel}) -> Self {{
        {pixel} {{ field0: [f(move p.field0[0], move b.field0[0])] }}
    }}
    fn map_without_alpha__move_u8_____u8(p: Self, f: (move u8) -> u8) -> Self {{
        {pixel} {{ field0: [f(move p.field0[0].to_u8()).to_{channel}()] }}
    }}
    fn subpixel_as__P_Subpixel(move x: f32) -> {channel} {{
        if x > {high}.0f32 {{ {high} }} else {{ if x < {low}.0f32 {{ {low} }} else {{ x.to_{channel}() }} }}
    }}
    fn subpixel_clamp_f32(move x: f32) -> {channel} {{
        if x < {high}.0f32 {{ if x > {low}.0f32 {{ x.to_{channel}() }} else {{ {low} }} }} else {{ {high} }}
    }}
    fn subpixel_from_P_Subpixel(move x: {channel}) -> f32 {{ x.to_f32() }}
    fn subpixel_into_f32(move x: {channel}) -> f32 {{ x.to_f32() }}
    fn subpixel_into_f64(move x: {channel}) -> f64 {{ x.to_f64() }}
    fn subpixel_max_value() -> {channel} {{ {high} }}
    fn subpixel_zero() -> {channel} {{ 0 }}
    fn to_rgba(p: Self) -> Ext_image__Rgba<{channel}> {{
        Ext_image__Rgba<{channel}> {{ field0: [p.field0[0], p.field0[0], p.field0[0], {high}] }}
    }}
    fn to_luma(p: Self) -> {pixel} {{ p }}
}}
"""


GENERIC_WITNESSES = WITNESS + channel_witness("i16", -32768, 32767) + channel_witness("u16", 0, 65535) + """
impl BaTrait_std_convert_Into<i32> for u8 {
    fn into_T(move x: u8) -> i32 { x.to_i32() }
}
impl BaProjection_BaTrait_map_WithChannel_u16<Ext_image__Luma<u16>> for Ext_image__Luma<u8> {}
impl BaTrait_map_WithChannel<i16, Ext_image__Luma<i16>> for Ext_image__Luma<u8> {
    fn pixel_CHANNEL_COUNT() -> u8 { 1u8 }
}
impl BaOwned_BaTrait_image_Pixel_channels<u8> for Ext_image__Luma<u8> {
    fn snapshot(p: Self) -> Vec<u8> { [p.field0[0]] }
}
impl BaOwned_BaTrait_image_Pixel_channels<i16> for Ext_image__Luma<i16> {
    fn snapshot(p: Self) -> Vec<i16> { [p.field0[0]] }
}
impl BaScope_BaTrait_image_Pixel_channels_mut<u16> for Ext_image__Luma<u16> {
    fn with_slice(mut p: Self, action: (mut [u16]) -> ()) -> () { action(mut p.field0) }
}
"""

# Same signature and slice cursors as a pairwise zip, different semantics.
# An external crate makes the verifier inspect its instantiated MIR.
REVERSED = """
pub struct Pair<'a>(std::slice::Iter<'a, i16>, std::slice::Iter<'a, i16>);

#[inline]
pub fn pair<'a>(slices: (&'a [i16], &'a [i16])) -> Pair<'a> {
    Pair(slices.0.into_iter(), slices.1.into_iter())
}

impl<'a> Iterator for Pair<'a> {
    type Item = (&'a i16, &'a i16);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let Some(a) = self.0.next() else { return None };
        let Some(b) = self.1.next() else { return None };
        Some((b, a))
    }
}
"""

PROBES = """

/// The callback fixes one projection. The other two are still ambiguous.
pub fn triple_projection<P, F>(f: F) -> u32
where
    P: Pixel<Subpixel = u8> + WithChannel<u16> + WithChannel<i16> + WithChannel<u32>,
    ChannelMap<P, u16>: HasBlack,
    F: Fn(ChannelMap<P, u16>) -> u32,
{
    f(ChannelMap::<P, u16>::black())
}

/// Writing a captured value across the scoped borrow would lose the update.
pub fn captured_zip<P, F>(f: F, h: &[i16]) -> u32
where
    P: Pixel<Subpixel = u8> + WithChannel<u16> + WithChannel<i16>,
    ChannelMap<P, u16>: HasBlack,
    F: Fn(ChannelMap<P, u16>) -> u32,
{
    let mut p = ChannelMap::<P, u16>::black();
    let mut count = 0;
    for (x, y) in multizip((h, p.channels_mut())) {
        *y = *x as u16;
        count += 1;
    }
    f(p) + count
}

/// Test a generic callback over channels with independently bounded inputs.
pub fn zip_channels<T: Copy, F: Fn(i16, i16, T) -> u16>(
    x: &[i16], y: &[i16], extra: T, f: F,
) -> image::Rgb<u16> {
    let mut output = image::Rgb([100, 101, 102]);
    for (a, b, slot) in multizip((x, y, output.channels_mut())) {
        *slot = f(*a, *b, extra);
    }
    output
}
/// Specialize the scalar and the callback.
pub fn zip_concrete(x: &[i16], y: &[i16]) -> image::Rgb<u16> {
    zip_channels(x, y, 7u16, zip_combine)
}
/// Noncommutative callback.
pub fn zip_combine(a: i16, b: i16, extra: u16) -> u16 {
    (a * 10 + b) as u16 + extra
}
/// A returned loan cannot be reduced to an indexed scalar.
pub fn zip_escape<'a>(x: &'a [i16], y: &[i16]) -> Option<&'a i16> {
    for (a, _) in multizip((x, y)) {
        return Some(a);
    }
    None
}
/// A concrete RGB to gray callback.
pub fn gradient_rgb(i: &image::RgbImage) -> Image<Luma<u16>> {
    gradients(i, SOBEL_HORIZONTAL_3X3, SOBEL_VERTICAL_3X3, |p| {
        Luma([p[0] + 2 * p[1] + 3 * p[2]])
    })
}
/// Evaluate each source once, before the first body execution.
pub fn zip_order(x: &[i16], y: &[i16]) -> u32 {
    let mut trace = 0u32;
    let mut out = image::Rgb([0u16, 0, 0]);
    for (a, b, dest) in multizip((
        { trace = trace * 10 + 1; x },
        { trace = trace * 10 + 2; y },
        out.channels_mut(),
    )) {
        *dest = zip_combine(*a, *b, 1);
        trace = trace * 10 + *dest as u32 % 10;
    }
    trace
}
/// Verify forwarding through the public mapping API.
pub fn gradient_map(i: &GrayImage) -> Image<Luma<u16>> {
    sobel_gradient_map(i, |p| Luma([p[0] / 2]))
}

/// A pair iterator that swaps the lanes cannot be indexed in input order.
pub fn zip_reversed(x: &[i16], y: &[i16]) -> u32 {
    let mut result = 0;
    for (a, b) in reversed::pair((x, y)) {
        result += zip_combine(*a, *b, 0) as u32;
    }
    result
}
"""


def kernels(values, width):
    height = len(values) // width
    return (
        f"Kernel::new(&{values}, {width}, {height})",
        f"Kernel<i32> {{ data: {values}, width: {width}, height: {height} }}",
    )


def image_cases():
    pairs = [
        (kernels([1], 1), kernels([-1], 1)),
        (kernels([0, -3, 7, 1], 2), kernels([2, 4, -3], 1)),
        (kernels([100000], 1), kernels([-100000], 1)),
        (kernels([-3, 0, 3, -10, 0, 10, -3, 0, 3], 3),
         kernels([-3, -10, -3, 0, 0, 0, 3, 10, 3], 3)),
    ]
    for w, h in [(0, 0), (0, 2), (3, 0), (1, 1), (1, 4), (5, 1), (3, 3), (8, 5)]:
        data = [(i * 83 + i * i * 9 + 193) % 256 for i in range(w * h)]
        rs = f"&GrayImage::from_raw({w}, {h}, vec!{data}).unwrap()"
        bl = image("u8", w, h, data)
        for name in ["sobel_gradients", "prewitt_gradients", "gradient_map"]:
            yield f"{name}({rs})", f"{name}({bl})"
        yield (f"sobel_gradient_map({rs}, |p| Luma([p[0] / 2]))",
               f"sobel_gradient_map{GENERIC}({bl}, halve)")
        for (rx, bx), (ry, by) in pairs:
            yield (f"gradients({rs}, {rx}, {ry}, |p| Luma([p[0] / 2]))",
                   f"gradients{GENERIC}({bl}, {bx}, {by}, halve)")
            yield (f"gradients_grayscale({rs}, {rx}, {ry})",
                   f"gradients_grayscale({bl}, {bx}, {by})")
            yield (f"gradients({rs}, {rx}, {ry}, |p| Luma([p[0] / 2]))",
                   f"{GRAY}({bl}, {bx}, {by}, halve)")
        rgb = [v for i, value in enumerate(data) for v in (value, i % 31, 255 - value)]
        yield (f"gradient_rgb(&image::RgbImage::from_raw({w}, {h}, vec!{rgb}).unwrap())",
               f"gradient_rgb({image('u8', w, h, rgb).replace('Luma', 'Rgb')})")


def zip_cases():
    # Each source, including the destination, is the shortest at least once.
    # An additional pull of the last lane would overflow in zip_combine.
    for x, y in [([], [3]), ([4], []), ([1], [8, 7]), ([3, 9, 6], [4, 1]),
                 ([1, 2, 3], [4, 5, 6]), ([1, 2, 3, 32767], [7, 8, 9, 0])]:
        yield (f"zip_channels(&{x}, &{y}, 7, zip_combine)",
               f"zip_channels<u16>({x}, {y}, move 7, zip_combine)")
        yield f"zip_concrete(&{x}, &{y})", f"zip_concrete({x}, {y})"


def ordered_cases():
    for x, y in [([], [2]), ([1, 2], [7]), ([1, 2, 3, 4], [7, 6, 4, 2])]:
        yield f"zip_order(&{x}, &{y})", f"zip_order({x}, {y})"


def traps():
    # First and second convolution overflow independently.
    rs = "&GrayImage::from_raw(1, 1, vec![255]).unwrap()"
    bl = image("u8", 1, 1, [255])
    small, large = kernels([1], 1), kernels([2147483647], 1)
    for (rx, bx), (ry, by) in [(large, small), (small, large)]:
        yield (f"gradients({rs}, {rx}, {ry}, |p| Luma([p[0] / 2]))",
               f"gradients{GENERIC}({bl}, {bx}, {by}, halve)", "BaTrait_std_ops_Mul_i32_for_i32")
        yield (f"gradients_grayscale({rs}, {rx}, {ry})",
               f"gradients_grayscale({bl}, {bx}, {by})", "accumulate__image__Luma_u8__i32")
    yield ("zip_channels(&[1, 32767], &[5, 0], 7, zip_combine)",
           "zip_channels<u16>([1, 32767], [5, 0], move 7, zip_combine)", "zip_combine")
    yield ("zip_concrete(&[32767], &[0])", "zip_concrete([32767], [0])", "zip_combine")


def rust_main():
    lines = ["use imageproc::{gradients::*, kernel::Kernel}; use image::{GrayImage, Luma};",
             "fn main() {"]
    for call, _ in image_cases():
        lines += [f"let val = {call};",
                  'println!("[{},{},{:?}]", val.width(), val.height(), val.as_raw());']
    for call, _ in zip_cases():
        lines.append(f'println!("{{:?}}", {call}.0);')
    for call, _ in ordered_cases():
        lines.append(f'println!("{{}}", {call});')
    lines.append("assert_eq!(zip_reversed(&[1], &[2]), 21);")
    for call, _, _ in traps():
        lines.append(f"assert!(std::panic::catch_unwind(|| {call}).is_err());")
    return "\n".join(lines + ["}"])


def blood_tests(rows, negative):
    lines = ["namespace baport", GENERIC_WITNESSES, """
fn halve(p: Ext_image__Luma<u16>) -> Ext_image__Luma<u16> {
    Ext_image__Luma<u16> { field0: [p.field0[0] / 2] }
}
"""]
    if negative:
        for index, (_, call, _) in enumerate(traps()):
            lines.append(f'test "overflow {index}" {{ let _ = provide {{ BaFfi }} {{ {call} }} }}')
    else:
        for index, (_, call) in enumerate(image_cases()):
            width, height, data = next(rows)
            lines.append(f"""test "gradient {index}" {{
    let actual = provide {{ BaFfi }} {{ {call} }}
    assert actual.width == {width} && actual.height == {height}
    let expected: Vec<u16> = {data}
    assert actual.data == expected
}}""")
        for index, (_, call) in enumerate(zip_cases()):
            lines.append(f"""test "zip {index}" {{
    let actual = {call}
    let expected: [u16; 3] = {next(rows)}
    assert actual.field0 == expected
}}""")
        for index, (_, call) in enumerate(ordered_cases()):
            lines.append(f'test "order {index}" {{ assert {call} == {next(rows)} }}')
    return "\n".join(lines)


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocGradients(unittest.TestCase):
    def test_gradients(self):
        checkout = IMAGEPROC.resolve()
        pin = json.loads((ROOT / "benchmarks/sources.json").read_text())["image-rs/imageproc"]
        self.assertEqual(subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=checkout, text=True
        ).strip(), pin)
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            shutil.copytree(checkout / "src", root / "src")
            for name in ["Cargo.toml", "Cargo.lock", "README.md"]:
                if (checkout / name).exists():
                    shutil.copy(checkout / name, root)
            manifest = root / "Cargo.toml"
            manifest.write_text(manifest.read_text().replace('version = "0.25.8"', 'version = "=0.25.9"'))
            dependency = root / "reversed"
            dependency.mkdir()
            (dependency / "Cargo.toml").write_text(
                '[package]\nname = "reversed"\nversion = "0.1.0"\nedition = "2021"\n'
                '[lib]\npath = "lib.rs"\n'
            )
            (dependency / "lib.rs").write_text(REVERSED)
            with manifest.open("a") as cargo:
                cargo.write('\n[dependencies.reversed]\npath = "reversed"\n')
            with (root / "src/gradients.rs").open("a") as source:
                source.write(PROBES)
            subprocess.run([*CLI, manifest, port], check=True, env=env, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f["todo"] for f in report["functions"] + report["instances"]}
            for name in ["gradients", "sobel_gradient_map", "gradients_grayscale", "sobel_gradients", "prewitt_gradients",
                         "gradient_rgb", "gradient_map", MAP, GRAY, RGB, "zip_order",
                         "zip_channels", "zip_concrete", "zip_combine"]:
                self.assertIsNone(items[name], name)
            self.assertEqual(items["triple_projection"], "two instances of one parameterized trait")
            self.assertEqual(items["captured_zip"], "projected zip capture")
            self.assertEqual(items["zip_escape"], "escaping tuple iterator item")
            self.assertIsNotNone(items["zip_reversed"])
            (root / "src/main.rs").write_text(rust_main())
            rust = subprocess.run(["cargo", "run", "--quiet"], cwd=root, text=True, env=env, capture_output=True)
            self.assertEqual(rust.returncode, 0, rust.stderr[-2000:])
            rows = list(map(json.loads, rust.stdout.splitlines()))
            self.assertEqual(len(rows), sum(1 for cases in [image_cases, zip_cases, ordered_cases] for _ in cases()))
            expected = [site for _, _, site in traps()]
            self.assertEqual(rust.stderr.count("panicked at"), len(expected))
            self.assertEqual(rust.stderr.count("attempt to multiply with overflow"), len(expected))
            for negative in [False, True]:
                tests = port / "gradients_test.blood"
                tests.write_text(blood_tests(iter(rows), negative))
                run = subprocess.run(["blood", "test", tests.name, "--engine", "native",
                                      "--db", root / f"test-{negative}"],
                                     cwd=port, env=env, text=True, capture_output=True)
                output = run.stdout + run.stderr
                self.assertEqual(run.returncode, int(negative), output[:2000])
                passed, failed = (0, len(expected)) if negative else (len(rows), 0)
                self.assertIn(f"executed={passed + failed} passed={passed} failed={failed} "
                              "skipped=0 refused=0", output)
                if negative:
                    actual = re.findall(r"integer_overflow in [^ ]*?\.(\w+)(?:#[^ ]+)? at port.blood:", output)
                    self.assertCountEqual(actual, expected, output)


if __name__ == "__main__":
    unittest.main()
