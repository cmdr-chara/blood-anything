"""Replay pic-scale-safe calls at the Blood boundary and check against pinned image."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

from witness_stubs import complete

from test_image_dynamic_transforms import VARIANTS, DYNAMIC
from test_image_resize_dimensions import CLI, IMAGE, ROOT, TOOLCHAIN, installed

COLOR = 'CicpRgb { primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }'
RESIZERS = [
    "plane8", "plane8_with_alpha", "rgb8", "rgba8",
    "plane16", "plane16_with_alpha", "rgb16", "rgba16",
    "plane_f32", "luma_alpha_f32", "rgb_f32", "rgba_f32",
]
ALPHA = {"plane8_with_alpha": "la8", "plane16_with_alpha": "la16",
         "luma_alpha_f32": "luma_alpha_f32", "rgba8": "rgba8",
         "rgba16": "rgba16", "rgba_f32": "rgba_f32"}


def vector(values, ty):
    return "[" + ", ".join(f"{v}{ty}" for v in values) + "]"


def check_source(values, ty):
    return [f"assert source.len() == {len(values)}"] + [
        f"assert source[{i}] == {v}{ty}" for i, v in enumerate(values)
    ]


def probes(port, output):
    records = [line.split("|") for line in output.splitlines()]
    operations = {}
    tests = []
    for (_, variant, pixel, ty), method, record in zip(VARIANTS, RESIZERS, records[:12], strict=True):
        assert record[0] == variant
        raw, prepared, resized, final = map(json.loads, record[1:])
        depth = ["assert arg2 == 16u32"] if ty == "u16" else []
        filter_arg = "arg3" if depth else "arg2"
        operations["resize_" + method] = [
            "assert arg0.width == 2 && arg0.height == 2",
            *depth, *check_source(prepared, ty),
            f"assert match {filter_arg} {{ .Bilinear => true, _ => false }}",
            'if arg1.width == 7 { return .Err("invalid size") }',
            "assert arg1.width == 1 && arg1.height == 1",
            f"let result: Vec<{ty}> = {vector(resized, ty)}", ".Ok(result)",
        ]
        if method in ALPHA:
            for action, before, after in [("premultiply", raw, prepared), ("unpremultiply", resized, final)]:
                operations[action + "_" + ALPHA[method]] = (
                    (["assert arg0 == 16u32"] if depth else []) + check_source(before, ty)
                    + [f"source[{i}] = {v}{ty}" for i, v in enumerate(after)]
                )
        buffer = f"ImageBuffer<{pixel.split('_')[0]}<{ty}>, Vec<{ty}>>"
        tests.append(f"""
test "resize {variant}" {{
    let img = {buffer} {{ width: 2, height: 2, _phantom: (), color: {COLOR}, data: {vector(raw, ty)} }}
    let picture = DynamicImage.{variant} {{ field0: img }}
    provide {{ PROVIDERS }} {{
        {DYNAMIC}resize_exact(mut picture, 2, 2, .Triangle)
        {DYNAMIC}resize(mut picture, 1, 3, .Triangle)
    }}
    assert match picture {{ .{variant} {{ field0: out }} =>
        out.width == 1 && out.height == 1 && out.data == {vector(final, ty)}, _ => false }}
}}""")
        if method == "plane8_with_alpha":
            tests.append(f"""
test "preserve premultiplied data on dependency error" {{
    let img = {buffer} {{ width: 2, height: 2, _phantom: (), color: {COLOR}, data: {vector(raw, ty)} }}
    let picture = DynamicImage.{variant} {{ field0: img }}
    let result = provide {{ PROVIDERS }} {{ try resize_impl(mut picture, 7, 1, .Triangle) }}
    assert match result {{ .Err(e) => e.value == "invalid size", _ => false }}
    assert match picture {{ .{variant} {{ field0: out }} =>
        out.width == 2 && out.height == 2 && out.data == {vector(prepared, ty)}, _ => false }}
}}""")
    pixels = {variant: (pixel.split("_")[0], ty) for _, variant, pixel, ty in VARIANTS}
    for i, (variant, width, height, raw, expected) in enumerate(records[12:]):
        pixel, ty = pixels[variant]
        values = vector(json.loads(raw), ty)
        tests.append(f"""
test "integer alpha {i}" {{
    let img = ImageBuffer<{pixel}<{ty}>, Vec<{ty}>> {{
        width: {width}, height: {height}, _phantom: (), color: {COLOR}, data: {values}
    }}
    let picture = DynamicImage.{variant} {{ field0: img }}
    assert has_constant_alpha(picture) == {expected}
    assert match picture {{ .{variant} {{ field0: out }} => out.data == {values}, _ => false }}
}}""")
    assert len(tests) == 37
    layers = ["namespace baport"]
    for name, lines in operations.items():
        service = "BaSliceCall_Ext_pic_scale_safe__" + name
        signature = re.search(r"pub service " + service + r" \{\n    (fn invoke[^;]+);", port)[1]
        signature = signature.removesuffix(" from {}")
        body = "\n        ".join(lines)
        layers.append(f"layer Check_{name}: {service} {{\n    {signature} {{\n        {body}\n    }}\n}}")
    providers = ", ".join("Check_" + name for name in operations)
    return "\n".join(layers + tests).replace("PROVIDERS", providers)


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ResizeServices(unittest.TestCase):
    def test_resize(self):
        head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=IMAGE, text=True)
        self.assertEqual(head.strip(), json.loads((ROOT / "benchmarks/sources.json").read_text())["image-rs/image"])
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            shutil.copy(Path(__file__).with_name("image_resize_oracle.rs"), root / "src/main.rs")
            source = (IMAGE / "src/imageops/resize.rs").read_text()
            start = source.index("fn has_constant_alpha_integer<")
            (root / "src/alpha.rs").write_text(source[start:source.index("\n}", start) + 2])
            (root / "Cargo.toml").write_text(f"""
[package]
name = "resize-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
image = {{ path = {json.dumps(str(IMAGE.resolve()))}, default-features = false }}
pic-scale-safe = "0.1.5"
""")
            oracle = subprocess.check_output(["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], cwd=root, text=True)
            port = root / "port"
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            (port / "resize_test.blood").write_text(complete((port / "port.blood").read_text(), probes((port / "port.blood").read_text(), oracle)))
            (port / "generic_test.blood").write_text(complete((port / "port.blood").read_text(), Path(__file__).with_name("image_resize_generic.blood").read_text()))
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db"],
                cwd=port, text=True, capture_output=True, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=38 passed=38 failed=0 skipped=0 refused=0", result.stdout + result.stderr)
