"""Compare generic and DynamicImage thumbnails of every pixel format against pinned image."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_colorops_copies import witnesses as pixel_witnesses
from test_image_dynamic_transforms import DYNAMIC, VARIANTS
from test_image_resize_dimensions import CLI, IMAGE, ROOT, TOOLCHAIN, installed
from witness_stubs import complete

# Reductions average whole blocks, enlargements and uneven ratios interpolate
# in one or both axes, and the last source needs more than 256 * 256 samples.
SIZES = [
    (7, 5, [(3, 2), (7, 5), (12, 9), (12, 2), (3, 9), (1, 1), (7, 9), (12, 5)]),
    (1, 6, [(1, 3), (1, 1)]),
    (300, 260, [(1, 1), (2, 1)]),
]


def rust_oracle():
    lines = [
        "use image::{DynamicImage, GenericImage, ImageBuffer, Rgba};",
        "fn show(label: &str, image: DynamicImage) {",
        "    match image {",
    ]
    for _, variant, _, _ in VARIANTS:
        lines.append(
            f'        DynamicImage::{variant}(b) => println!("{{label}} {{}} {{}} {{:?}}", '
            "b.width(), b.height(), b.into_raw()),"
        )
    lines += ["        _ => unreachable!(),", "    }", "}", "fn main() {"]
    for key, variant, _, _ in VARIANTS:
        for width, height, targets in SIZES:
            lines += [
                f"    let mut image = DynamicImage::{variant}(ImageBuffer::new({width}, {height}));",
                f"    for y in 0..{height}u32 {{ for x in 0..{width}u32 {{",
                "        image.put_pixel(x, y, Rgba([((x * 37 + y * 91) % 256) as u8, "
                "((x * 53 + y * 17) % 256) as u8, ((x * 11 + y * 71) % 256) as u8, "
                "((x * 29 + y * 43) % 256) as u8]));",
                "    } }",
            ]
            for w, h in targets:
                for method in ("thumbnail", "thumbnail_exact"):
                    lines.append(
                        f'    show("{key}_{width}_{w}_{h}_{method}", image.{method}({w}, {h}));'
                    )
    lines.append("}")
    return "\n".join(lines)


def generic_witnesses():
    """Only the arithmetic used by the direct generic call is reachable."""
    lines = [pixel_witnesses()]
    for wide in ("u32", "f64"):
        zero = "0u32" if wide == "u32" else "0.0f64"
        lines.append(f"""
impl BaTrait_num_traits_Bounded for {wide} {{
}}
impl BaTrait_num_traits_Zero for {wide} {{
    fn is_zero(v: Self) -> bool {{ v == {zero} }}
}}
impl BaTrait_num_traits_ToPrimitive for {wide} {{
    fn to_f32(v: Self) -> Option<f32> {{ .Some(v.to_f32()) }}
}}
impl BaTrait_num_traits_NumCast for {wide} {{
    fn baNumCastSelf(v: Self) -> Option<Self> {{ .Some(v) }}
    fn baNumCastFromF64(v: f64) -> Option<Self> {{ BaTrait_traits_Primitive.baNumCastFromF64<{wide}>(v) }}
}}""")
    for scalar, wide in (("u8", "u32"), ("u16", "u32"), ("f32", "f64")):
        zero = "0u32" if wide == "u32" else "0.0f64"
        count = (
            "if n <= 4294967295u64 { .Some(n.to_u32()) } else { .None }"
            if wide == "u32" else ".Some(n.to_f64())"
        )
        lines.append(f"""
impl BaTrait_num_traits_Bounded for {scalar} {{
}}
impl BaTrait_primitive_sealed_NearestFrom<f32> for {scalar} {{
    fn nearest_from_T(move v: f32) -> Self {{ {scalar}_nearest_from(v) }}
}}
impl BaTrait_traits_Enlargeable<{wide}> for {scalar} {{
    fn larger_zero() -> {wide} {{ {zero} }}
    fn larger_from_u64(move n: u64) -> Option<{wide}> {{ {count} }}
    fn larger_from_i32(move n: i32) -> Option<{wide}> {{ BaTrait_traits_Primitive.baNumCastFromI32<{wide}>(n) }}
    fn larger_from_Self(move n: Self) -> Option<{wide}> {{ .Some(n.to_{wide}()) }}
    fn larger_add_assign(mut a: {wide}, move b: {wide}) -> () {{ a += b }}
    fn larger_add(move a: {wide}, move b: {wide}) -> {wide} {{ a + b }}
    fn larger_div(move a: {wide}, move b: {wide}) -> {wide} {{ a / b }}
    fn larger_to_f32(v: {wide}) -> Option<f32> {{ .Some(v.to_f32()) }}
    fn clamp_from(move v: {wide}) -> Self {{ clamp_from__{scalar}(v) }}
}}""")
    return "\n".join(lines)


def blood_case(variant, source, expected):
    key, name, pixel, suffix = variant
    width, height, targets = source
    constructor = (
        "images__buffer__ImageBuffer_P__std__vec__Vec__P_as_traits__Pixel___Subpixel___new__color__"
        + pixel + "_"
    )
    lines = [
        f'test "thumbnail {key} {width}" {{',
        f"    let original = DynamicImage.{name} {{ field0: {constructor}({width}u32, {height}u32) }}",
        f"    for y in 0u32..{height}u32 {{",
        f"        for x in 0u32..{width}u32 {{",
        f"            {DYNAMIC}put_pixel(mut original, x, y, Rgba<u8> {{ field0: ["
        "((x * 37 + y * 91) % 256).to_u8(), ((x * 53 + y * 17) % 256).to_u8(), "
        "((x * 11 + y * 71) % 256).to_u8(), ((x * 29 + y * 43) % 256).to_u8()] })",
        "        }",
        "    }",
    ]
    for w, h in targets:
        for method in ("thumbnail", "thumbnail_exact"):
            out = f"out_{w}_{h}_{method}"
            out_width, out_height, raw = expected[f"{key}_{width}_{w}_{h}_{method}"].split(" ", 2)
            data = ", ".join(value + suffix for value in raw[1:-1].split(", "))
            lines += [
                f"    let {out} = {DYNAMIC}{method}(original, {w}u32, {h}u32)",
                f"    assert match {out} {{ .{name} {{ field0: image }} => "
                f"image.width == {out_width}u32 && image.height == {out_height}u32 "
                f"&& image.data == [{data}], _ => false }}",
            ]
            if method == "thumbnail_exact":
                item = f"{pixel.split('_')[0]}<{suffix}>"
                wide = "f64" if suffix == "f32" else "u32"
                buffer = f"ImageBuffer<{item}, Vec<{suffix}>>"
                lines += [
                    f"    let generic_{w}_{h} = match original {{ .{name} {{ field0: image }} => "
                    f"thumbnail<{buffer}, {item}, {wide}, {suffix}>(image, {w}u32, {h}u32), _ => {{ assert false }} }}",
                    f"    assert generic_{w}_{h}.width == {w}u32 && generic_{w}_{h}.height == {h}u32",
                    f"    assert generic_{w}_{h}.data == [{data}]",
                ]
    return "\n".join(lines + ["}"])


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageThumbnail(unittest.TestCase):
    def test_thumbnails_match_rust(self):
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=IMAGE, text=True)
        self.assertEqual(head.strip(), pinned["image-rs/image"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                '[package]\nname = "image-thumbnail-oracle"\nversion = "0.1.0"\nedition = "2021"\n\n'
                f'[dependencies]\nimage = {{ path = "{IMAGE.resolve().as_posix()}", default-features = false }}\n'
            )
            (oracle / "src/main.rs").write_text(rust_oracle())
            run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=oracle, capture_output=True, text=True,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            expected = dict(line.split(" ", 1) for line in run.stdout.splitlines())
            self.assertEqual(
                len(expected), len(VARIANTS) * 2 * sum(len(targets) for _, _, targets in SIZES)
            )
            port = root / "port"
            result = subprocess.run([*CLI, IMAGE / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for method in ("thumbnail", "thumbnail_exact"):
                self.assertIsNone(items[f"images::dynimage::DynamicImage::{method}"]["todo"], method)
            for method in ("thumbnail", "thumbnail_sample_block"):
                self.assertIsNone(items[f"imageops::sample::{method}"]["todo"], method)
            cases = [blood_case(variant, size, expected) for variant in VARIANTS for size in SIZES]
            (port / "thumbnail_oracle.blood").write_text(
                "namespace baport\n\n" + complete((port / "port.blood").read_text(), generic_witnesses())
                + "\n\n" + "\n\n".join(cases) + "\n"
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "--db", str(root / "db"), "test", "--engine", "native", "thumbnail_oracle.blood"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-6000:])
            count = len(cases)
            self.assertIn(
                f"picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0", output
            )


if __name__ == "__main__":
    unittest.main()
