"""Check CICP callbacks, color conversions and encoder compatibility against image."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from witness_stubs import complete

from test_image_cicp_subpixel_cast import SUBPIXEL_WITNESSES
from test_image_dynamic_transforms import VARIANTS, DYNAMIC
from test_image_projected_pixels import wide_alpha_pixel
from test_image_resize_dimensions import CLI, IMAGE, installed


def prepare_oracle(root):
    # Instrument a separate checkout so rustc always translates the pinned source.
    patched = root / "image"
    shutil.copytree(IMAGE / "src", patched / "src")
    for name in ("Cargo.toml", "Cargo.lock", "README.md", "LICENSE-APACHE", "LICENSE-MIT"):
        if (IMAGE / name).is_file():
            shutil.copy(IMAGE / name, patched / name)
    src = patched / "src"
    metadata = src / "metadata.rs"
    metadata.write_text(metadata.read_text().replace("pub(crate) mod cicp", "pub mod cicp", 1))
    cicp = src / "metadata/cicp.rs"
    # Record the external matrix operation's exact inputs and output. Blood
    # must select the same primaries, white point and luminance row.
    compute = "let matrix = primaries.transform_to_xyz(whitepoint);"
    trace = """
        let args = [primaries.red.x, primaries.red.y, primaries.green.x, primaries.green.y,
                    primaries.blue.x, primaries.blue.y, whitepoint.x, whitepoint.y];
        println!("matrix={:?}|{:?}|{:?}", self.primaries, args.map(f32::to_bits),
                 matrix.v.map(|r| r.map(f32::to_bits)));
"""
    cicp.write_text(cicp.read_text().replace(compute, compute + trace, 1))
    for module, probe in [(cicp, "image_cicp_oracle.rs"), (src / "io/encoder.rs", "image_encoder_oracle.rs")]:
        with module.open("a") as out:
            out.write("\n" + Path(__file__).with_name(probe).read_text())
    with (src / "lib.rs").open("a") as out:
        out.write("\npub use io::encoder::probe_encoder;\n")
    (root / "Cargo.toml").write_text("""
[package]
name = "image-color-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = { path = "image", default-features = false, features = ["bmp","jpeg","png","tga","webp"] }
""")
    (root / "src").mkdir()
    (root / "src/main.rs").write_text(dynamic_probe())


channels = {"Rgb": 3, "Luma": 1, "Rgba": 4, "LumaA": 2}


def dynamic_probe():
    lines = ["use image::{DynamicImage,ImageBuffer};", "fn main(){ image::metadata::cicp::probe();"]
    for src, variant, pixel, dtype in VARIANTS:
        count = channels[pixel.split("_")[0]] * 6
        sample = {"u8": "(n*47) as u8", "u16": "(n*5039) as u16", "f32": "(n*47%256) as f32 / 256.0"}[dtype]
        lines.append(f"let data:Vec<{dtype}>=(0..{count}).map(|n| {sample}).collect();")
        lines.append(f'println!("input={src} {{data:?}}");')
        lines.append(f"let image=DynamicImage::{variant}(ImageBuffer::from_raw(3,2,data).unwrap());")
        lines.append("image::probe_encoder(&image);")
        lines.extend(alpha_probe(src, dtype))
        for dst, _, _, ty in VARIANTS:
            name = dst.replace("lumaa", "luma_alpha")
            for mode in ["to", "into"]:
                method = mode + "_" + name
                target = "image.clone()" if mode == "into" else "image"
                lines.append(f"let out={target}.{method}();")
                lines.append("let v=out.into_raw();")
                payload = "v.iter().map(|x|x.to_bits()).collect::<Vec<_>>()" if ty == "f32" else "v"
                lines.append(f'println!("out={src} {dst} {method} {{}} {{:?}}", v.capacity(), {payload});')
    return "\n".join(lines + ["}"])


def layout_cases(cases, rows):
    matrix = {}

    for row in rows:
        kind, data = row.split("=", 1)
        if kind == "matrix":
            name, args, values = data.split("|")
            matrix[name] = json.loads(args), json.loads(values)
        elif kind == "luma":
            name, expected = data.split("|")
            if name == "Unspecified":
                check = "result.is_none()"
            else:
                bits = json.loads(expected[5:-1])
                predicate = " && ".join(f"y[{i}].to_bits() == {v}u32" for i, v in enumerate(bits))
                check = "match result { .Some(y) => " + predicate + ", _ => false }"
            cases.append(f"""test "luminance {name}" {{
        let color = CicpRgb {{ primaries: .{name}, transfer: .SRgb, luminance: .NonConstant }}
        provide {{ Oracle{name} }} {{
            let result = metadata__cicp__CicpRgb_derived_luminance(color)
            assert {check}
        }}
    }}""")
        elif kind == "cast":
            header, values = data.split("|")
            name, src, dst, n, calls, cap = header.split()
            length = int(n) * dict(Rgb=3, Rgba=4, Luma=1, LumaAlpha=2)[src]
            cases.append(f"""test "layout {name} {src} {dst} {n}" {{
        let color = CicpRgb {{ primaries: .{name}, transfer: .SRgb, luminance: .NonConstant }}
        let input: Vec<u8> = []
        while input.len() < {length} {{ input.push(((input.len() * 47u64) % 256u64).to_u8()) }}
        let calls = 0u32
        provide {{ Oracle{name} }} {{
            let output = metadata__cicp__CicpRgb_cast_pixels_by_layout<u8, u16>(color, input[..], {{ () -> [f32; 3] => {{ calls += 1u32; [0.25f32, 0.5f32, 0.25f32] }} }}, .{src}, .{dst})
            let expected: Vec<u16> = {values}
            assert output.cap() == {cap} && output == expected && calls == {calls}u32
        }}
    }}""")
    for name, (args, values) in [*matrix.items(), ("Unspecified", matrix["SRgb"])]:
        tests = ["assert false"] if name == "Unspecified" else []
        for arg, v in zip(
            ["source." + color + "." + axis for color in ["red", "green", "blue"] for axis in "xy"]
            + ["value.x", "value.y"],
            args,
        ):
            tests.append(f"assert {arg}.to_bits() == {v}u32")
        result = (
            "["
            + ", ".join("[" + ", ".join(f"f32.from_bits({v}u32)" for v in row) + "]" for row in values)
            + "]"
        )
        cases.append(f"""layer Oracle{name}: BaNumeric_Ext_moxcms__ColorPrimaries__transform_to_xyz_Ext_moxcms__Chromaticity {{
        fn invoke(source: Ext_moxcms__ColorPrimaries, value: Ext_moxcms__Chromaticity) -> Ext_moxcms__Matrix3f {{
            {chr(10).join(tests)}
            Ext_moxcms__Matrix3f {{ v: {result} }}
        }}
    }}""")
    for pixel, width in [("Rgb", 3), ("LumaA", 2)]:
        cases.append(
            wide_alpha_pixel(pixel, width, "u8" if pixel == "Rgb" else "u16").replace(
                "true }", "false }" if pixel == "Rgb" else "true }"
            )
        )
    for row in rows:
        if not row.startswith("cast=SRgb Rgb LumaAlpha "):
            continue
        data, values = row.split("|")
        _, _, _, n, _, cap = data.split()
        cases.append(f"""test "generic {n}" {{
        let color = CicpRgb {{ primaries: .SRgb, transfer: .Linear, luminance: .NonConstant }}
        let input: Vec<u8> = []
        while input.len() < {int(n) * 3} {{ input.push(((input.len() * 47u64) % 256u64).to_u8()) }}
        provide {{ OracleSRgb }} {{
            let expected: Vec<u16> = {values}
            let output = metadata__cicp__CicpRgb_cast_pixels<u8, u8, Rgb<u8>, u16, u16, LumaA<u16>>(color, input[..], {{ () -> [f32; 3] => {{ assert false }} }})
            assert output.cap() == {cap} && output == expected
            input.push(41u8)
            let image = ImageBuffer<Rgb<u8>, Vec<u8>> {{ width: {n}u32, height: 1u32, color: color, _phantom: (), data: input }}
            let other = images__buffer__ImageBuffer_SelfPixel__C__cast_in_color_space<Vec<u8>, u8, u8, Rgb<u8>, u16, u16, LumaA<u16>>(image)
            assert other.width == {n}u32 && other.height == 1u32
            assert other.data == expected && other.data.cap() == {cap}
            assert match other.color.transfer {{ .Linear => true, _ => false }}
            assert image.data.len() == {int(n) * 3 + 1}
        }}
    }}""")


TYPES = {key: (variant, pixel, ty) for key, variant, pixel, ty in VARIANTS}


def alpha_probe(src, dtype):
    lines = []
    for mask, w in [("luma8", 3), ("luma16", 3), ("luma32f", 3), ("luma8", 2), ("rgb8", 3)]:
        variant, pixel, ty = TYPES[mask]
        count = channels[pixel.split("_")[0]] * w * 2
        samples = {"u8": "(n*43) as u8", "u16": "(n*12345) as u16", "f32": "(n*43) as f32 / 256.0"}[ty]
        lines.append(f"""
        let raw: Vec<{ty}> = (0..{count}).map(|n| {samples}).collect();
        let mask = DynamicImage::{variant}(ImageBuffer::from_raw({w}, 2, raw.clone()).unwrap());
        let mut dst = image.clone();
        let status = match dst.set_alpha_channel(&mask) {{
            Ok(()) => "Ok".to_owned(),
            Err(image::ImageError::Parameter(e)) => format!("{{:?}}",e.kind()),
            Err(e) => panic!("{{e}}"),
        }};
        """)
        if dtype == "f32":
            data = "dst.as_bytes().chunks_exact(4).map(|p| u32::from_ne_bytes(p.try_into().unwrap())).collect::<Vec<_>>()"
        elif dtype == "u16":
            data = "dst.as_bytes().chunks_exact(2).map(|p| u16::from_ne_bytes(p.try_into().unwrap())).collect::<Vec<_>>()"
        else:
            data = "dst.as_bytes()"
        lines.append(f'println!("alpha={src} {mask} {w} {{status}}|{{raw:?}}|{{:?}}", {data});')
    return lines


def alpha_cases(cases, rows):
    inputs = {}
    for row in rows:
        if row.startswith("input="):
            key, raw = row[6:].split(" ", 1)
            inputs[key] = raw
        if not row.startswith("alpha="):
            continue
        header, mask_data, data = row[6:].split("|")
        src, mask, width, status = header.split()
        variant, pixel, ty = TYPES[src]
        mask_variant, mask_pixel, mt = TYPES[mask]
        dst = variant
        check = "assert result.is_ok()"
        if status == "Ok":
            dst = variant.replace("ImageLuma", "ImageLumaA") if pixel.startswith("Luma_") else variant
            if pixel.startswith("Rgb_"):
                dst = variant.replace("ImageRgb", "ImageRgba")
        else:
            pattern = "NotAValidMask { field0: .Rgb8 }" if status == "NotAValidMask(Rgb8)" else status
            check = f"""assert match result {{
                .Err(err) => match err.value {{
                    .Parameter {{ field0: p }} => match p.kind {{ .{pattern} => true, _ => false }},
                    _ => false
                }},
                _ => false
            }}"""
        bits = "u32" if ty == "f32" else ty
        suffix = ".to_bits()" if ty == "f32" else ""
        cases.append(f"""test "dynamic alpha {header}" {{
        let color = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}
        let source = ImageBuffer<{pixel.replace("_", "<")}>, Vec<{ty}>> {{ width: 3u32, height: 2u32, color: color, _phantom: (), data: {inputs[src]} }}
        let dst = DynamicImage.{variant} {{ field0: source }}
        let channel = ImageBuffer<{mask_pixel.replace("_", "<")}>, Vec<{mt}>> {{ width: {width}u32, height: 2u32, color: color, _phantom: (), data: {mask_data} }}
        let mask = DynamicImage.{mask_variant} {{ field0: channel }}
        provide {{ OracleSRgb, Reserve_u8, Reserve_u16, Reserve_f32 }} {{
            let result = try {DYNAMIC}set_alpha_channel(mut dst, mask)
            {check}
            let expected: Vec<{bits}> = {data}
            match dst {{
                .{dst} {{ field0: img }} => {{
                    assert img.width == 3u32 && img.height == 2u32 && img.data.len() == expected.len()
                    for i in 0u64..expected.len() {{ assert img.data[i]{suffix} == expected[i] }}
                }},
                _ => {{ assert false }}
            }}
            let original: Vec<{mt}> = {mask_data}
            assert match mask {{ .{mask_variant} {{ field0: img }} => img.data == original, _ => false }}
        }}
    }}""")


def dynamic_cases(cases, rows):
    for ty, size in [("u8", 1), ("u16", 2), ("f32", 4)]:
        cases.append(f"""layer Reserve_{ty}: BaVecReserve_{ty} {{
        fn exact(mut source: Vec<{ty}>, size: u64, align: u64, additional: u64) -> std.Result<(), Ext_std__collections__TryReserveError> {{
            assert source.len() == 0 && source.cap() == 0
            assert size == {size} && align == {size}
            let items = std.buf.filled<{ty}>(additional, {"0.0" if ty == "f32" else "0"}{ty})
            items.truncate(0)
            source = std.Vec<{ty}> {{ items: items }}
            .Ok(())
        }}
    }}""")

    inputs = {}
    for row in rows:
        kind, data = row.split("=")
        if kind not in ("out", "input"):
            continue
        if kind == "input":
            src, raw = data.split(" ", 1)
            inputs[src] = raw
            continue
        src, dst, method, cap, values = data.split(" ", 4)
        variant, pixel, ty = TYPES[src]
        to, pixel2, ty2 = TYPES[dst]
        raw = inputs[src]
        target = DYNAMIC + method
        check = "output.data == expected"
        expected = f"let expected: Vec<{ty2}> = {values}"
        if ty2 == "f32":
            expected = f"let expected: Vec<u32> = {values}"
            check = "output.data.len() == expected.len()\n        for i in 0u64..expected.len() { assert output.data[i].to_bits() == expected[i] }"
        fn = f"images__buffer__ImageBuffer_color__{pixel2}___std__vec__Vec_{ty2}___from"
        consume = method.startswith("into")
        for op in [target, fn] if consume else [target]:
            cases.append(f'''test "{src} {method} {op}" {{
        let color = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}
        let raw: Vec<{ty}> = {raw}
        let items = std.buf.filled<{ty}>(raw.len(), {"0.0" if ty == "f32" else "0"}{ty})
        for i in 0u64..raw.len() {{ items[i] = raw[i] }}
        let image = ImageBuffer<{pixel.replace("_", "<")}>, Vec<{ty}>> {{ width: 3u32, height: 2u32, color: color, _phantom: (), data: std.Vec<{ty}> {{ items: items }} }}
        let original = DynamicImage.{variant} {{ field0: image }}
        provide {{ OracleSRgb, Reserve_{ty2} }} {{
            let output = {op}({"move " if consume else ""}original)
            {expected}
            assert output.width == 3u32 && output.height == 2u32 && output.data.cap() == {cap}
            assert {check}
        }}
    }}''')


def encoder_cases(cases, rows):
    # make_compatible_img reads only the image, so the writer and tables
    # can be inert values in the generic encoder records.
    encoders = {
        "bmp": ("bmp__encoder__Bmp", "BmpEncoder<u8> { writer: 0u8 }"),
        "png": (
            "png__Png",
            "PngEncoder<u8> { w: 0u8, compression: .Fast, filter: .Adaptive, icc_profile: [], exif_metadata: [], xmp_metadata: .None }",
        ),
        "tga": ("tga__encoder__Tga", "TgaEncoder<u8> { writer: 0u8, use_rle: true }"),
        "webp": (
            "webp__encoder__WebP",
            """WebPEncoder<u8> { inner: Ext_image_webp__WebPEncoder<u8> {
            writer: 0u8, icc_profile: [], exif_metadata: [], xmp_metadata: [],
            params: Ext_image_webp__EncoderParams { use_predictor_transform: true, use_lossy: false, lossy_quality: 75u8 }
        } }""",
        ),
        "jpeg": (
            "jpeg__encoder__Jpeg",
            """JpegEncoder<u8> { encoder: Ext_jpeg_encoder__Encoder<u8> {
            writer: Ext_jpeg_encoder__writer__JfifWriter<u8> { w: 0u8, bit_buffer: 0u64, free_bits: 64i8 },
            density: Ext_jpeg_encoder__PixelDensity { density: (1u16,1u16), unit: .PixelAspectRatio },
            quality: 75u8, components: [], quantization_tables: [.Default, .Default],
            huffman_tables: [(empty_table(), empty_table()), (empty_table(), empty_table())],
            sampling_factor: .F_2_2, chroma_subsampling_method: .Nearest, progressive_scans: .None,
            restart_interval: .None, optimize_huffman_table: false, app_segments: []
        } }""",
        ),
    }
    cases.append("""priv fn empty_table() -> Ext_jpeg_encoder__huffman__HuffmanTable {
        Ext_jpeg_encoder__huffman__HuffmanTable { lookup_table: [(0u8,0u16); 256], length: [0u8; 16], values: [] }
    }""")
    for row in rows:
        if row.startswith("input="):
            src, raw = row[6:].split(" ", 1)
            variant, pixel, ty = TYPES[src]
        if not row.startswith("encoder="):
            continue
        codec, dst, values = row[8:].split(" ", 2)
        reserve = "u16" if codec == "png" else "u8"
        if codec == "shared":
            call = "dynimage_conversion_8bit(original)"
        else:
            prefix, receiver = encoders[codec]
            call = f"codecs__{prefix}Encoder_W__make_compatible_img<u8>({receiver}, MethodSealedToImage {{ }}, original)"
        assertion = "assert output.is_none()"
        if dst != "none":
            to, _, elem = TYPES[dst]
            assertion = f"""let expected: Vec<{elem}> = {values}
            assert match output {{
                .Some(.{to} {{ field0: result }}) => result.width == 3u32 && result.height == 2u32 && result.data == expected,
                _ => false
            }}"""
        cases.append(f"""test "encoder {codec} {src}" {{
        let color = CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}
        let image = ImageBuffer<{pixel.replace("_", "<")}>, Vec<{ty}>> {{ width: 3u32, height: 2u32, color: color, _phantom: (), data: {raw} }}
        let original = DynamicImage.{variant} {{ field0: image }}
        provide {{ OracleSRgb, Reserve_{reserve} }} {{
            let output = {call}
            {assertion}
        }}
    }}""")


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageColorConversions(unittest.TestCase):
    def test_color_and_capacity(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            prepare_oracle(root)
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            rows = oracle.stdout.splitlines()
            cases = ["namespace baport", SUBPIXEL_WITNESSES]
            layout_cases(cases, rows)
            dynamic_cases(cases, rows)
            encoder_cases(cases, rows)
            alpha_cases(cases, rows)
            port = root / "port"
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, capture_output=True, text=True)
            (port / "color_test.blood").write_text(complete((port / "port.blood").read_text(), "\n".join(cases)))
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "color_test.blood"],
                cwd=port,
                env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=708 passed=708 failed=0 skipped=0 refused=0", result.stdout)
