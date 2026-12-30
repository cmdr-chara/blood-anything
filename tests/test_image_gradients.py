"""Compare vertical and horizontal gradients of every pixel format against pinned image."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_colorops_copies import CHANNELS, witnesses
from test_image_resize_dimensions import CLI, IMAGE, ROOT, TOOLCHAIN, installed
from witness_stubs import complete

SIZES = [(0, 0), (0, 3), (3, 0), (1, 1), (1, 4), (4, 1), (2, 5), (5, 3)]
NAMES = ("vertical_gradient", "horizontal_gradient")
ENDS = {
    "u8": [([0, 255, 17, 200], [255, 0, 90, 201]), ([7, 7, 7, 7], [7, 7, 7, 7])],
    "u16": [([0, 65535, 300, 40000], [65535, 0, 301, 12])],
    "f32": [(["-0.5", "0.25", "3.75", "1.0"], ["1.5", "0.1", "-2.25", "1.0"])],
}
MAXIMUM = {"u8": "255u8", "u16": "65535u16", "f32": "1.0f32"}


def cases():
    for pixel, channels in CHANNELS.items():
        for scalar, ends in ENDS.items():
            for end, (start, stop) in enumerate(ends):
                for width, height in SIZES:
                    for name in NAMES:
                        yield (
                            f"{name}_{pixel}_{scalar}_{end}_{width}_{height}", name, pixel, scalar, width, height,
                            [f"{value}{scalar}" for value in start[:channels]],
                            [f"{value}{scalar}" for value in stop[:channels]],
                        )


def gradient_witnesses():
    lines = []
    for scalar in ENDS:
        cast = "BaTrait_traits_Primitive.baNumCast"
        body = (
            "f32_lerp(a, b, ratio)" if scalar == "f32"
            else f"lerp<f32, {scalar}>(move a, move b, move ratio)"
        )
        lines.append(f"""impl BaTrait_num_traits_Bounded for {scalar} {{
    fn max_value() -> Self {{ {MAXIMUM[scalar]} }}
    fn min_value() -> Self {{ assert false }}
}}
impl BaTrait_traits_Lerp<f32> for {scalar} {{
    fn lerp(move a: Self, move b: Self, move ratio: f32) -> Self {{ {body} }}
    fn ratio_add(move a: f32, move b: f32) -> f32 {{ a + b }}
    fn ratio_div(move a: f32, move b: f32) -> f32 {{ a / b }}
    fn ratio_from_Self(move a: Self) -> Option<f32> {{ {cast}ToF32<{scalar}>(a) }}
    fn ratio_from_Self_Ratio(move a: f32) -> Option<Self> {{ {cast}FromF32<{scalar}>(a) }}
    fn ratio_from_i32(move a: i32) -> Option<f32> {{ .Some(a.to_f32()) }}
    fn ratio_from_u32(move a: u32) -> Option<f32> {{ .Some(a.to_f32()) }}
    fn ratio_gt(a: f32, b: f32) -> bool {{ a > b }}
    fn ratio_lt(a: f32, b: f32) -> bool {{ a < b }}
    fn ratio_mul(move a: f32, move b: f32) -> f32 {{ a * b }}
    fn ratio_sub(move a: f32, move b: f32) -> f32 {{ a - b }}
}}""")
        for pixel in CHANNELS:
            item = f"{pixel}<{scalar}>"
            put = f"images__buffer__ImageBuffer_P__Container__put_pixel_2__color__{pixel}_{scalar}__std__vec__Vec_{scalar}_"
            lines.append(f"""impl BaTrait_std_marker_Copy for {item} {{ fn copy_value(value: Self) -> Self {{ value }} }}
impl BaTrait_std_clone_Clone for {item} {{
    fn clone_op(value: Self) -> Self {{ value.clone() }}
    fn clone_from(mut value: Self, source: Self) -> () {{ value = source.clone() }}
}}
impl BaTrait_images_generic_image_GenericImage<{item}> for ImageBuffer<{item}, Vec<{scalar}>> {{
    fn put_pixel(mut img: Self, move x: u32, move y: u32, move pixel: {item}) -> () {{ {put}(mut img, x, y, pixel) }}
}}""")
    return "\n".join(lines)


def rust_oracle():
    lines = [
        "use image::{imageops, ImageBuffer, Luma, LumaA, Rgb, Rgba};",
        "fn main() {",
        "    std::panic::set_hook(Box::new(|_| {}));",
    ]
    for key, name, pixel, scalar, width, height, start, stop in cases():
        lines += [
            "    let out = std::panic::catch_unwind(|| {",
            f"        let mut image = ImageBuffer::<{pixel}<{scalar}>, Vec<{scalar}>>::new({width}, {height});",
            f"        imageops::{name}(&mut image, &{pixel}([{', '.join(start)}]), &{pixel}([{', '.join(stop)}]));",
            f"        image.into_raw(){'.into_iter().map(f32::to_bits).collect::<Vec<_>>()' if scalar == 'f32' else ''}",
            "    });",
            f'    match out {{ Ok(raw) => println!("{key} {{raw:?}}"), Err(_) => println!("{key} PANIC") }}',
        ]
    return "\n".join(lines + ["}"])


def blood_case(case, expected):
    key, name, pixel, scalar, width, height, start, stop = case
    item, buffer = f"{pixel}<{scalar}>", f"ImageBuffer<{pixel}<{scalar}>, Vec<{scalar}>>"
    make = f"images__buffer__ImageBuffer_P__Container__from_raw__color__{pixel}_{scalar}__std__vec__Vec_{scalar}_"
    count = width * height * CHANNELS[pixel]
    lines = [
        f'test "{key}" {{',
        f"    let data: Vec<{scalar}> = [{', '.join(['0.0f32' if scalar == 'f32' else '0' + scalar] * count)}]",
        f"    let image: {buffer} = match {make}({width}u32, {height}u32, move data) "
        "{ .Some(value) => value, .None => { assert false } }",
        f"    let start: {item} = {item} {{ field0: [{', '.join(start)}] }}",
        f"    let stop: {item} = {item} {{ field0: [{', '.join(stop)}] }}",
        f"    {name}<f32, {scalar}, {item}, {buffer}>(mut image, start, stop)",
    ]
    if expected != "PANIC":
        kind = "u32" if scalar == "f32" else scalar
        values = [value + kind for value in expected[1:-1].split(", ") if value]
        lines += [
            f"    let want: Vec<{kind}> = [{', '.join(values)}]",
            "    assert image.data.len() == want.len()",
        ]
        read = "image.data[i].to_bits()" if scalar == "f32" else "image.data[i]"
        if values:
            lines.append(f"    for i in 0u64..want.len() {{ assert {read} == want[i] }}")
    return "\n".join(lines + ["}"])


def run_native(port, database, name, tests):
    (port / name).write_text("namespace baport\n\n" + "\n\n".join(tests) + "\n")
    result = subprocess.run(
        ["blood", "--db", str(database), "test", "--engine", "native", name],
        cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
    )
    return result.returncode, result.stdout + result.stderr


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageGradients(unittest.TestCase):
    def test_gradients_match_rust(self):
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=IMAGE, text=True)
        self.assertEqual(head.strip(), pinned["image-rs/image"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                '[package]\nname = "image-gradient-oracle"\nversion = "0.1.0"\nedition = "2021"\n\n'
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
            self.assertEqual(len(expected), len(sources))
            port = root / "port"
            result = subprocess.run([*CLI, IMAGE / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            items = {
                item["rust"]: item
                for item in json.loads((port / "translation.json").read_text())["functions"]
            }
            for name in NAMES:
                self.assertIsNone(items[f"imageops::{name}"]["todo"], name)
            shared = complete((port / "port.blood").read_text(), witnesses() + "\n" + gradient_witnesses())
            values = [case for case in sources if expected[case[0]] != "PANIC"]
            panics = [case for case in sources if expected[case[0]] == "PANIC"]
            self.assertTrue(values and panics)
            code, output = run_native(
                port, root / "db", "gradient_oracle.blood",
                [shared] + [blood_case(case, expected[case[0]]) for case in values],
            )
            count = len(values)
            self.assertEqual(code, 0, output[-6000:])
            self.assertIn(f"picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0", output)
            code, output = run_native(
                port, root / "db", "gradient_oracle.blood",
                [shared] + [blood_case(case, "PANIC") for case in panics],
            )
            count = len(panics)
            self.assertNotEqual(code, 0, output[-6000:])
            self.assertIn(f"picked={count} executed={count} passed=0 failed={count} skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
