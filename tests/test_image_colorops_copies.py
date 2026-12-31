"""Compare the copying color operations of every pixel format against pinned image."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_projected_pixels import item_witness
from test_image_resize_dimensions import CLI, IMAGE, ROOT, TOOLCHAIN, installed
from witness_stubs import complete

CHANNELS = {"Luma": 1, "LumaA": 2, "Rgb": 3, "Rgba": 4}
SCALARS = {"u8": 1, "u16": 257, "f32": 0}
SIZES = [(0, 0), (0, 3), (1, 1), (2, 5), (5, 4)]
CALLS = (
    [("contrast", f"{value}f32") for value in ("-150.0", "-100.0", "-37.5", "0.0", "45.0", "900.0")]
    + [("brighten", f"{value}i32") for value in (-70000, -31, 0, 1, 90, 70000)]
    + [
        ("filter3x3", "[" + ", ".join(f"{value}f32" for value in kernel) + "]")
        for kernel in (
            ("0.0", "0.0", "0.0", "0.0", "1.0", "0.0", "0.0", "0.0", "0.0"),
            ("-1.0", "-1.0", "-1.0", "-1.0", "8.0", "-1.0", "-1.0", "-1.0", "-1.0"),
            ("0.5", "1.25", "-0.75", "2.0", "3.5", "0.1", "-1.5", "0.3", "0.7"),
        )
    ]
)


def samples(scalar, count):
    values = [(index * 67 + index * index * 13) % 256 for index in range(count)]
    values[:2] = [0, 255][:count]
    if scalar == "f32":
        return [f"{value / 256 * 1.25 - 0.125}f32" for value in values]
    return [f"{value * SCALARS[scalar]}{scalar}" for value in values]


def cases():
    for pixel, channels in CHANNELS.items():
        for scalar in SCALARS:
            for width, height in SIZES:
                yield pixel, scalar, width, height, samples(scalar, width * height * channels)


def witnesses():
    """Implementations a caller supplies, each forwarding to the translated body."""
    unary = "move_Self_Subpixel_____Self_Subpixel"
    nested = "move_Self_Pixel_Subpixel_____Self_Pixel_Subpixel"
    lines = []
    for scalar in SCALARS:
        casts = "\n".join(
            f"    fn baNumCast{name}(value: {source}) -> Option<{target}> "
            f"{{ BaTrait_traits_Primitive.baNumCast{name}<{scalar}>(value) }}"
            for name, source, target in [
                ("FromF32", "f32", scalar), ("FromF64", "f64", scalar), ("FromI32", "i32", scalar),
                ("ToF32", scalar, "f32"), ("ToI32", scalar, "i32"),
            ]
        )
        casts += f"\n    fn baNumCastSelf(value: {scalar}) -> Option<{scalar}> {{ .Some(value) }}"
        lines.append(f"impl BaTrait_num_traits_NumCast for {scalar} {{\n{casts}\n}}")
        lines.append(
            f"impl BaTrait_num_traits_ToPrimitive for {scalar} {{\n    fn to_f32(value: {scalar}) -> Option<f32> "
            f"{{ BaTrait_traits_Primitive.baNumCastToF32<{scalar}>(value) }}\n}}"
        )
    for pixel, channels in CHANNELS.items():
        for scalar in SCALARS:
            zero = "0.0f32" if scalar == "f32" else f"0{scalar}"
            item, prefix = f"{pixel}<{scalar}>", f"color__{pixel}_T__"
            buffer = f"ImageBuffer<{item}, Vec<{scalar}>>"
            methods = f"images__buffer__ImageBuffer_P__Container__{{}}__color__{pixel}_{scalar}__std__vec__Vec_{scalar}_"
            function = f"(move {scalar}) -> {scalar}"
            borrowed = f"({scalar}) -> {scalar}"
            wrap = lambda name: f"{{ (value: {scalar}) -> {scalar} => {name}(value) }}"
            lines.append(item_witness(pixel, channels).replace("u8>", f"{scalar}>").replace("[u8]", f"[{scalar}]"))
            lines.append(f"""impl BaTrait_traits_Pixel<{scalar}> for {item} {{
    fn CHANNEL_COUNT() -> u8 {{ {channels}u8 }}
    fn HAS_ALPHA() -> bool {{ {str(pixel.endswith("A") or pixel == "Rgba").lower()} }}
    fn alpha(p: Self) -> {scalar} {{ {prefix}alpha__{scalar}(p) }}
    fn apply(mut p: Self, f: {borrowed}) -> () {{ {prefix}apply<{scalar}>(mut p, f) }}
    fn apply2(mut p: Self, q: Self, f: ({scalar}, {scalar}) -> {scalar}) -> () {{ {prefix}apply2<{scalar}>(mut p, q, f) }}
    fn apply_with_alpha(mut p: Self, f: {borrowed}, g: {borrowed}) -> () {{ {prefix}apply_with_alpha<{scalar}>(mut p, f, g) }}
    fn apply_with_alpha_F__{unary}(mut p: Self, f: {borrowed}, g: {function}) -> () {{ assert false }}
    fn broadcast(move value: {scalar}) -> Self {{ {prefix}broadcast<{scalar}>(move value) }}
    fn channels(p: Self) -> [{scalar}] {{ {prefix}channels<{scalar}>(p) }}
    fn from_slice(data: [{scalar}]) -> Self {{ {prefix}from_slice<{scalar}>(data) }}
    fn map2__move_Self_Subpixel__{unary}(p: Self, q: Self, f: (move {scalar}, move {scalar}) -> {scalar}) -> Self {{
        let out: {item} = p.clone()
        {prefix}apply2<{scalar}>(mut out, q, {{ (a: {scalar}, b: {scalar}) -> {scalar} => f(a, b) }})
        out
    }}
    fn map__{unary}(p: Self, f: {function}) -> Self {{
        let out: {item} = p.clone()
        {prefix}apply<{scalar}>(mut out, {wrap("f")})
        out
    }}
    fn map_with_alpha_F__{unary}(p: Self, f: {borrowed}, g: {function}) -> Self {{ assert false }}
    fn map_with_alpha__{unary}__{unary}(p: Self, f: {function}, g: {function}) -> Self {{
        let out: {item} = p.clone()
        {prefix}apply_with_alpha<{scalar}>(mut out, {wrap("f")}, {wrap("g")})
        out
    }}
    fn pixels_from_channels(data: [{scalar}]) -> [Self] {{ assert false }}
    fn subpixel_DEFAULT_MAX_VALUE() -> {scalar} {{ BaTrait_traits_Primitive.DEFAULT_MAX_VALUE<{scalar}>() }}
    fn subpixel_bitxor(move a: {scalar}, move b: {scalar}) -> {scalar} {{ assert false }}
    fn subpixel_into_u64(move a: {scalar}) -> u64 {{ assert false }}
    fn subpixel_zero() -> {scalar} {{ {zero} }}
    fn to_luma_alpha(p: Self) -> LumaA<{scalar}> {{ assert false }}
}}
impl BaTrait_images_generic_image_GenericImageView<{item}> for {buffer} {{
    fn dimensions(img: Self) -> (u32, u32) {{ (img.width, img.height) }}
    fn get_pixel(img: Self, move x: u32, move y: u32) -> {item} {{ {methods.format("get_pixel_2")}(img, x, y) }}
    fn height(img: Self) -> u32 {{ img.height }}
    fn width(img: Self) -> u32 {{ img.width }}
    fn pixels(img: Self) -> Pixels<Self> {{
        Pixels<Self> {{ image: img.clone(), x: 0u32, y: 0u32, width: img.width,
            height: if img.width == 0u32 {{ 0u32 }} else {{ img.height }} }}
    }}
    fn pixel_CHANNEL_COUNT() -> u8 {{ {channels}u8 }}
    fn pixel_blend(mut p: {item}, q: {item}) -> () {{ assert false }}
    fn pixel_invert(mut p: {item}) -> () {{ assert false }}
}}
impl BaNested_images_generic_image_GenericImageView_Pixel_traits_Pixel_Subpixel<{item}, {scalar}> for {buffer} {{
    fn buffer_like(img: Self) -> Self {{ {methods.format("buffer_with_dimensions")}(img, img.width, img.height) }}
    fn buffer_with_dimensions(img: Self, move w: u32, move h: u32) -> Self {{ {methods.format("buffer_with_dimensions")}(img, w, h) }}
    fn pixel_channels(p: {item}) -> [{scalar}] {{ p.field0[..] }}
    fn pixel_map__{nested}(p: {item}, f: {function}) -> {item} {{ assert false }}
    fn pixel_map_with_alpha__{nested}__{nested}(p: {item}, f: {function}, g: {function}) -> {item} {{ assert false }}
}}""")
    return "\n".join(lines)


def rust_oracle():
    lines = ["use image::{imageops, ImageBuffer, Luma, LumaA, Rgb, Rgba};", "fn main() {"]
    for pixel, scalar, width, height, data in cases():
        lines.append(
            f"    let image = ImageBuffer::<{pixel}<{scalar}>, Vec<{scalar}>>::from_raw("
            f"{width}, {height}, vec![{', '.join(data)}]).unwrap();"
        )
        for call, (name, argument) in enumerate(CALLS):
            borrow = "&" if name == "filter3x3" else ""
            lines += [
                f"    let out = imageops::{name}(&image, {borrow}{argument});",
                f'    println!("{pixel}_{scalar}_{width}_{height}_{call} {{}} {{}} {{:?}}", '
                "out.width(), out.height(), out.into_raw());",
            ]
    return "\n".join(lines + ["}"])


def blood_case(case, expected, needs_ffi=False):
    pixel, scalar, width, height, data = case
    buffer = f"ImageBuffer<{pixel}<{scalar}>, Vec<{scalar}>>"
    constructor = (
        "images__buffer__ImageBuffer_P__Container__from_raw"
        f"__color__{pixel}_{scalar}__std__vec__Vec_{scalar}_"
    )
    lines = [
        f'test "colorops {pixel} {scalar} {width} {height}" {{',
        f"    let data: Vec<{scalar}> = [{', '.join(data)}]",
        f"    let image: {buffer} = match {constructor}"
        f"({width}u32, {height}u32, move data) {{ .Some(value) => value, .None => {{ assert false }} }}",
    ]
    for call, (name, argument) in enumerate(CALLS):
        out_width, out_height, raw = expected[f"{pixel}_{scalar}_{width}_{height}_{call}"].split(" ", 2)
        values = [value + scalar for value in raw[1:-1].split(", ") if value]
        lines += [
            f"    let out_{call}: {buffer} = {name}<{buffer}, {pixel}<{scalar}>, {scalar}>(image, {argument})",
            f"    let want_{call}: Vec<{scalar}> = [{', '.join(values)}]",
            f"    assert out_{call}.width == {out_width}u32 && out_{call}.height == {out_height}u32",
            f"    assert out_{call}.data == want_{call}",
        ]
    if needs_ffi:
        lines = lines[:1] + ["    provide { BaFfi } {"] + lines[1:] + ["    }"]
    return "\n".join(lines + ["}"])


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageColoropsCopies(unittest.TestCase):
    def test_copies_match_rust(self):
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=IMAGE, text=True)
        self.assertEqual(head.strip(), pinned["image-rs/image"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                '[package]\nname = "image-colorops-oracle"\nversion = "0.1.0"\nedition = "2021"\n\n'
                f'[dependencies]\nimage = {{ path = "{IMAGE.resolve().as_posix()}", default-features = false }}\n'
            )
            (oracle / "src/main.rs").write_text(rust_oracle())
            run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=oracle, capture_output=True, text=True,
            )
            self.assertEqual(run.returncode, 0, (run.stdout + run.stderr)[-4000:])
            expected = dict(line.split(" ", 1) for line in run.stdout.splitlines())
            sources = list(cases())
            self.assertEqual(len(expected), len(sources) * len(CALLS))
            port = root / "port"
            result = subprocess.run([*CLI, IMAGE / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            items = {
                item["rust"]: item
                for item in json.loads((port / "translation.json").read_text())["functions"]
            }
            paths = ("colorops::contrast", "colorops::brighten", "sample::filter3x3")
            for path in paths:
                self.assertIsNone(items[f"imageops::{path}"]["todo"], path)
            needs_ffi = any("BaFfi" in items[f"imageops::{path}"]["needs"] for path in paths)
            (port / "colorops_oracle.blood").write_text(
                "namespace baport\n\n"
                + complete((port / "port.blood").read_text(), witnesses()) + "\n\n"
                + "\n\n".join(blood_case(case, expected, needs_ffi) for case in sources) + "\n"
            )
            native = subprocess.run(
                ["blood", "--db", str(root / "db"), "test", "--engine", "native", "colorops_oracle.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-6000:])
            count = len(sources)
            self.assertIn(
                f"picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0", output
            )


if __name__ == "__main__":
    unittest.main()
