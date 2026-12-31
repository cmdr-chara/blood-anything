"""Compare grayscale conversion into a chosen pixel type against pinned image."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_colorops_copies import CHANNELS, SCALARS, samples, witnesses
from test_image_gradients import run_native
from test_image_resize_dimensions import CLI, IMAGE, ROOT, TOOLCHAIN, installed
from witness_stubs import complete

SIZES = [(0, 0), (0, 3), (3, 0), (1, 1), (4, 1), (2, 5), (5, 3)]
NAMES = {"grayscale_with_type": "Luma", "grayscale_with_type_alpha": "LumaA"}
TARGETS = {"u8": ("u8", "u16", "f32"), "u16": ("u16",), "f32": ("f32",)}
MAXIMUM = {"u8": "255u8", "u16": "65535u16", "f32": "1.0f32"}


def cases():
    for pixel, channels in CHANNELS.items():
        for scalar, targets in TARGETS.items():
            for target in targets:
                for width, height in SIZES:
                    for name in NAMES:
                        yield (
                            f"{name}_{pixel}_{scalar}_{target}_{width}_{height}", name, pixel, scalar, target,
                            width, height, samples(scalar, width * height * channels),
                        )


def luma(port, pixel, scalar, alpha):
    kind = "LumaA" if alpha else "Luma"
    name = f"color__{pixel}_T__to_luma{'_alpha' if alpha else ''}__{scalar}"
    if f"fn {name}(" in port:
        return f"{name}(p)"
    first = "p.field0[0]" if pixel.startswith("Luma") else f"color__Rgb_T__to_luma__{scalar}(Rgb<{scalar}> {{ field0: [p.field0[0], p.field0[1], p.field0[2]] }}).field0[0]"
    last = f"p.field0[{CHANNELS[pixel] - 1}]" if pixel.endswith("A") or pixel == "Rgba" else MAXIMUM[scalar]
    return f"{kind}<{scalar}> {{ field0: [{first}{', ' + last if alpha else ''}] }}"


def conversions(port, same):
    lines = []
    for block in witnesses().split("\nimpl "):
        for pixel in CHANNELS:
            for scalar in SCALARS:
                if block.startswith("BaNested_") and f" for ImageBuffer<{pixel}<{scalar}>," in block.split("\n")[0]:
                    head, rest = block.split("\n", 1)
                    block = "\n".join([
                        head,
                        f"    fn pixel_to_luma(p: {pixel}<{scalar}>) -> Luma<{scalar}> {{ {luma(port, pixel, scalar, False)} }}",
                        f"    fn pixel_to_luma_alpha(p: {pixel}<{scalar}>) -> LumaA<{scalar}> {{ {luma(port, pixel, scalar, True)} }}",
                        rest,
                    ])
        lines.append(block)
    text = "\nimpl ".join(lines)
    for kind in NAMES.values():
        for scalar, targets in TARGETS.items():
            for target in targets:
                if (scalar == target) != same:
                    continue
                text += f"""
impl BaTrait_color_FromColor<{kind}<{scalar}>> for {kind}<{target}> {{
    fn from_color_Other(mut p: Self, q: {kind}<{scalar}>) -> () {{ color__{kind}_T__from_color__{scalar}_{target}(mut p, q) }}
}}"""
    return complete(port, text)


def rust_oracle():
    lines = [
        "use image::{imageops, metadata::*, ImageBuffer, Luma, LumaA, Rgb, Rgba};",
        "fn main() {",
    ]
    for key, name, pixel, scalar, target, width, height, data in cases():
        lines += [
            f"    let mut image = ImageBuffer::<{pixel}<{scalar}>, Vec<{scalar}>>::from_raw("
            f"{width}, {height}, vec![{', '.join(data)}]).unwrap();",
            "    image.set_rgb_primaries(CicpColorPrimaries::SmpteRp432);",
            "    image.set_transfer_function(CicpTransferCharacteristics::Linear);",
            f"    let out: ImageBuffer<{NAMES[name]}<{target}>, Vec<{target}>> = imageops::{name}(&image);",
            "    assert!(out.color_space() == image.color_space());",
            *([
                f"    let gray = imageops::{name.replace('_with_type', '')}(&image);",
                "    assert!(gray.color_space() == out.color_space());",
                "    assert_eq!(gray, out);",
            ] if scalar == target else []),
            f'    println!("{key} {{}} {{}} {{:?}}", out.width(), out.height(), '
            f"out.into_raw(){'.into_iter().map(f32::to_bits).collect::<Vec<_>>()' if target == 'f32' else ''});",
        ]
    return "\n".join(lines + ["}"])


def blood_case(case, expected):
    key, name, pixel, scalar, target, width, height, data = case
    item, buffer = f"{pixel}<{scalar}>", f"ImageBuffer<{pixel}<{scalar}>, Vec<{scalar}>>"
    new = f"{NAMES[name]}<{target}>"
    make = f"images__buffer__ImageBuffer_P__Container__from_raw__color__{pixel}_{scalar}__std__vec__Vec_{scalar}_"
    out_width, out_height, raw = expected.split(" ", 2)
    kind = "u32" if target == "f32" else target
    values = [value + kind for value in raw[1:-1].split(", ") if value]
    lines = [
        f'test "{key}" {{',
        f"    let data: Vec<{scalar}> = [{', '.join(data)}]",
        f"    let image: {buffer} = match {make}({width}u32, {height}u32, move data) "
        "{ .Some(value) => value, .None => { assert false } }",
        "    image.color.primaries = CicpColorPrimaries.SmpteRp432",
        "    image.color.transfer = CicpTransferCharacteristics.Linear",
        f"    let out: ImageBuffer<{new}, Vec<{target}>> = {name}<{target}, {new}, {item}, {buffer}, {scalar}>(image)",
        f"    let want: Vec<{kind}> = [{', '.join(values)}]",
        f"    assert out.width == {out_width}u32 && out.height == {out_height}u32",
        "    assert out.color.primaries is .SmpteRp432",
        "    assert out.color.transfer is .Linear",
        "    assert out.data.len() == want.len()",
    ]
    if values:
        read = "out.data[i].to_bits()" if target == "f32" else "out.data[i]"
        lines.append(f"    for i in 0u64..want.len() {{ assert {read} == want[i] }}")
    if scalar == target:
        wrapper = name.replace("_with_type", "")
        lines.extend([
            f"    let gray = {wrapper}<{item}, {buffer}, {scalar}, {new}>(image)",
            "    assert gray.width == out.width && gray.height == out.height",
            "    assert gray.color.primaries is .SmpteRp432",
            "    assert gray.color.transfer is .Linear",
            "    assert gray.data.len() == want.len()",
        ])
        if values:
            read = "gray.data[i].to_bits()" if target == "f32" else "gray.data[i]"
            lines.append(f"    for i in 0u64..want.len() {{ assert {read} == want[i] }}")
    return "\n".join(lines + ["}"])


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageGrayscaleTypes(unittest.TestCase):
    def test_conversions_match_rust(self):
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=IMAGE, text=True)
        self.assertEqual(head.strip(), pinned["image-rs/image"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                '[package]\nname = "image-grayscale-oracle"\nversion = "0.1.0"\nedition = "2021"\n\n'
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
                wrapper = name.replace("_with_type", "")
                self.assertIsNone(items[f"imageops::colorops::{name}"]["todo"], name)
                self.assertIsNone(items[f"imageops::colorops::{wrapper}"]["todo"], wrapper)
                self.assertEqual(items[f"imageops::colorops::{wrapper}"]["calls"], [name])
            generated = (port / "port.blood").read_text()
            # Blood cannot choose between two FromColor implementations of one type.
            for same in (True, False):
                chosen = [case for case in sources if (case[3] == case[4]) == same]
                code, output = run_native(
                    port, root / "db", "grayscale_oracle.blood",
                    [conversions(generated, same)] + [blood_case(case, expected[case[0]]) for case in chosen],
                )
                count = len(chosen)
                self.assertEqual(code, 0, output[:3000] + output[-3000:])
                self.assertIn(
                    f"picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0", output
                )


if __name__ == "__main__":
    unittest.main()
