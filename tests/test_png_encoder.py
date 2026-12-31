"""Exercise the image PNG adapter with a stateful, method-by-method provider."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

from test_pnm_bwbit_forwarding import CLI, IMAGE, TOOLCHAIN, installed

PREFIX = "codecs__png__PngEncoder_W__"
FRAME = "codecs__ico__encoder__IcoFrame__a__as_png"
ICO = "codecs__ico__encoder__IcoEncoder_W__write_image"


def oracle(root):
    (root / "src").mkdir(parents=True)
    shutil.copy(Path(__file__).with_name("png_encoder_oracle.rs"), root / "src/main.rs")
    (root / "Cargo.toml").write_text(f"""
[package]
name = "png-encoder-probe"
version = "0.1.0"
edition = "2021"
[workspace]
[dependencies]
image = {{ path = "{IMAGE}", default-features = false, features = ["png", "ico"] }}
png = "0.18"
""")
    shutil.copy(IMAGE / "Cargo.lock", root / "Cargo.lock")
    return subprocess.check_output(
        ["cargo", "+" + TOOLCHAIN, "run", "--quiet", "--offline"], cwd=root, text=True,
    ).splitlines()


def negative_cases(source):
    start = source.index("    fn encode_inner(")
    original = source[start:source.index("\n}", start)]
    # Only the dependency primitives may cross the boundary. An intervening
    # statement, a local trait or an indirect writer must remain visible.
    yield "hidden_effect", original.replace(
        "encoder.set_color(ct);", 'std::hint::black_box(width); encoder.set_color(ct);')
    yield "local_setter", original.replace(
        "encoder.set_color(ct);", "encoder.local_color(ct);")
    yield "through_alias", original.replace(
        "let mut encoder =", "let sink = self.w; let mut encoder =").replace(
        "with_info(self.w, info)", "with_info(sink, info)")
    yield "indirect_data", original.replace(
        "write_image_data(data)", "write_image_data(&data[1..])")


def with_negatives(path):
    source = path.read_text()
    cases = list(negative_cases(source))
    with path.open("a") as out:
        out.write("""
trait OtherSetter {
    fn local_color(&mut self, value: png::ColorType);
}
impl<W: Write> OtherSetter for png::Encoder<'_, W> {
    fn local_color(&mut self, _: png::ColorType) { panic!() }
}
impl<W: Write> PngEncoder<W> {
""")
        for name, body in cases:
            out.write(body.replace("fn encode_inner(", "fn " + name + "(") + "\n")
        out.write("}\n")
    return [name for name, _ in cases]


PROVIDER = r"""namespace baport

priv struct Destination { n: u64 }
impl BaPngSink for Destination {
    fn token(move sink: Self) -> u64 { sink.n }
}

priv layer Reserve: BaVecReserve_u8 {
    fn exact(mut bytes: Vec<u8>, size: u64, align: u64, additional: u64) -> std.Result<(), Ext_std__collections__TryReserveError> {
        assert bytes.len() == 0 && size == 1 && align == 1
        assert additional > 0 && additional % 2 == 0
        .Ok(())
    }
}
priv layer Info: BaPngInfo {
    fn with_size(w: u32, h: u32) -> Ext_png__Info {
        Ext_png__Info {
            width: w, height: h, bit_depth: .Eight, color_type: .Grayscale, interlaced: false,
            sbit: .None, trns: .None, pixel_dims: .None, palette: .None,
            gama_chunk: .None, chrm_chunk: .None, bkgd: .None, frame_control: .None,
            animation_control: .None, source_gamma: .None, source_chromaticities: .None,
            srgb: .None, icc_profile: .None, coding_independent_code_points: .None,
            mastering_display_color_volume: .None, content_light_level: .None, exif_metadata: .None,
            uncompressed_latin1_text: [], compressed_latin1_text: [], utf8_text: []
        }
    }
}
priv layer Stream: BaPngStream {
    fn with_info(move sink: u64, move info: Ext_png__Info) -> std.Result<u64, Ext_png__EncodingError> {
        assert info.height == 1
        assert info.width == (if sink == 9 { 0u32 } else { 2u32 })
        if sink == 3 {
            assert match info.icc_profile { .Some(.Borrowed { field0: b }) => b == [1u8, 2, 3], _ => false }
            assert match info.exif_metadata { .Some(.Borrowed { field0: b }) => b == [4u8, 5], _ => false }
            return .Ok(300)
        }
        assert match info.icc_profile { .None => true, _ => false }
        assert match info.exif_metadata { .None => true, _ => false }
        .Ok(sink * 100 + 1)
    }
    fn add_itxt_chunk(mut token: u64, move key: str, move text: str) -> std.Result<(), Ext_png__EncodingError> {
        assert token == 300 && key == "XML:com.adobe.xmp" && text == "café"
        token += 1
        .Ok(())
    }
    fn drop_encoder(move token: u64) { assert false }
    fn set_color(mut token: u64, value: Ext_png__ColorType) {
        assert token % 100 == 1
        COLOR
        token += 1
    }
    fn set_depth(mut token: u64, value: Ext_png__BitDepth) {
        assert token % 100 == 2
        DEPTH
        token += 1
    }
    fn set_compression(mut token: u64, value: Ext_png__Compression) {
        assert token % 100 == 3
        COMPRESSION
        token += 1
    }
    fn set_deflate_compression(mut token: u64, value: Ext_png__DeflateCompression) {
        assert token == 504 || token == 604
        assert match value { .Level { field0: n } => (token == 504 && n == 1) || (token == 604 && n == 9), _ => false }
        token += 1
    }
    fn set_filter(mut token: u64, value: Ext_png__Filter) {
        assert token % 100 == (if token / 100 == 5 || token / 100 == 6 { 5u64 } else { 4u64 })
        FILTER
        token = token / 100 * 100 + 6
    }
    fn write_header(move token: u64) -> std.Result<u64, Ext_png__EncodingError> {
        assert token % 100 == 6
        if token == 806 { return .Err(.IoError { field0: BaIoError { kind: .BrokenPipe, message: "broken pipe" } }) }
        if token == 906 { return .Err(.Format { field0: Ext_png__encoder__FormatError { inner: .ZeroWidth } }) }
        .Ok(token + 1)
    }
    fn write_image_data(mut token: u64, data: [u8]) -> std.Result<(), Ext_png__EncodingError> {
        assert token % 100 == 7
        if token == 1007 { return .Err(.LimitsExceeded) }
        DATA
        token += 1
        .Ok(())
    }
    fn drop_writer(move token: u64) { assert token == 1007 }
    fn finish(move token: u64) -> std.Result<(), Ext_png__EncodingError> {
        assert token % 100 == 8
        .Ok(())
    }
}
priv layer Buffer: BaPngBuffer {
    fn lend(mut bytes: Vec<u8>) -> u64 { assert bytes.len() == 0; 0 }
    fn restore(token: u64, mut bytes: Vec<u8>) {
        assert token == 0
        let png: Vec<u8> = ICO_BYTES
        for b in png { bytes.push(b) }
    }
}
test "ICO takes ownership of the bytes written through the temporary loan" {
    provide { Info, Stream, Reserve, Buffer } {
        let f = try FRAME([5u8, 22], 2, 1, .L8)
        let expected: Vec<u8> = ICO_BYTES
        assert match f {
            .Ok(frame) => frame.width == 2 && frame.height == 1 && match frame.encoded_image {
                .Owned { field0: b } => b == expected, _ => false
            }, _ => false
        }
    }
}
"""


def checks(rows):
    by_method = {name: [] for name in ("COLOR", "DEPTH", "COMPRESSION", "FILTER", "DATA")}
    tests = []
    ico = next(row.split("|")[1] for row in rows if row.startswith("ico|"))
    for n, row in enumerate(r for r in rows if not r.startswith("ico|")):
        pixel, comp, filter_type, data, color, depth, decoded = row.split("|")
        compression = {"Uncompressed": "NoCompression", "Level(0)": "NoCompression",
                       "Balanced": "Balanced", "Best": "High"}.get(comp, "Fast")
        for name, variant in zip(by_method, [color, depth, compression, filter_type]):
            by_method[name].append(
                f"if token / 100 == {n} {{ assert match value {{ .{variant} => true, _ => false }} }}")
        by_method["DATA"].append(f"if token / 100 == {n} {{ let expected: Vec<u8> = {decoded}; "
                                  "assert data.len() == expected.len(); "
                                  "for i in 0u64..data.len() { assert data[i] == expected[i] } }")
        comp = re.sub(r"Level\((\d+)\)", r"Level { field0: \1 }", comp)
        metadata = ""
        if n == 3:
            metadata = f"""
        assert (try {PREFIX}set_icc_profile<Destination>(mut enc, move [1u8, 2, 3])) is .Ok(_)
        assert (try {PREFIX}set_exif_metadata<Destination>(mut enc, move [4u8, 5])) is .Ok(_)
        assert (try {PREFIX}set_xmp_metadata<Destination>(mut enc, move [99u8, 97, 102, 195, 169])) is .Ok(_)
"""
        tests.append(f"""
test "png {pixel}" {{
    provide {{ Info, Stream, Reserve }} {{
        let enc = {PREFIX}new_with_quality<Destination>(move Destination {{ n: {n} }}, .{comp}, .{filter_type})
        {metadata}
        let result = try {PREFIX}write_image<Destination>(move enc, {data}, 2, 1, .{pixel})
        assert match result {{ .Ok(()) => true, _ => false }}
    }}
}}""")
    for n, width, pixel, data, pattern in [
        (8, 2, "L8", "[1, 2]", ".IoError { field0: io } => io.kind == .BrokenPipe"),
        (9, 0, "L8", "[]", ".Encoding { field0: e } => match e.underlying { "
         ".Some(.AsBox_Ext_png__EncodingError { value: box_value }) => true, _ => false }"),
        (10, 2, "L8", "[1, 2]", ".Limits { field0: l } => match l.kind { .InsufficientMemory => true, _ => false }"),
        (11, 2, "L32F", "[0,0,0,0,0,0,0,0]", ".Unsupported { field0: e } => match e.kind { "
         ".Color { field0: .L32F } => true, _ => false }"),
    ]:
        tests.append(f"""
test "png failure {n}" {{
    provide {{ Info, Stream, Reserve }} {{
        let enc = {PREFIX}new<Destination>(move Destination {{ n: {n} }})
        let result = try {PREFIX}write_image<Destination>(move enc, {data}, {width}, 1, .{pixel})
        assert match result {{ .Err(error) => match error.value {{ {pattern}, _ => false }}, _ => false }}
    }}
}}""")
    provider = PROVIDER.replace("FRAME", FRAME).replace("ICO_BYTES", ico)
    for name, cases in by_method.items():
        provider = provider.replace(name, "\n        ".join(cases))
    return provider + "\n".join(tests)


@unittest.skipUnless(installed(), "requires pinned image, rustc and native Blood")
class PngEncoder(unittest.TestCase):
    def test_encoder_and_ico_loan(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            rows = oracle(root / "oracle")
            self.assertEqual(len(rows), 9)
            source = root / "image"
            for folder in ("src", "benches", "examples"):
                shutil.copytree(IMAGE / folder, source / folder)
            for name in ("Cargo.toml", "Cargo.lock", "README.md", "LICENSE-APACHE", "LICENSE-MIT"):
                if (IMAGE / name).is_file():
                    shutil.copy(IMAGE / name, source / name)
            manifest = source / "Cargo.toml"
            manifest.write_text(manifest.read_text().replace(
                'default = ["rayon", "default-formats"]', 'default = ["ico", "png"]'
            ))
            negatives = with_negatives(source / "src/codecs/png.rs")
            port = root / "port"
            subprocess.run([*CLI, manifest, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            funcs = {f["name"]: f for f in report["functions"]}
            for name in [PREFIX + "encode_inner", PREFIX + "write_image", "error__ImageError_from_png_enc", FRAME, ICO]:
                self.assertIsNone(funcs[name]["todo"], funcs[name])
            for name in negatives:
                self.assertTrue(funcs[PREFIX + name]["todo"], name)
            self.assertIn(PREFIX + "write_image", funcs[FRAME]["calls"])
            self.assertIn("BaPngBuffer", funcs[FRAME]["needs"])
            self.assertIn("error__ImageError_from_png_enc", funcs[PREFIX + "encode_inner"]["calls"])
            (port / "png_encoder_test.blood").write_text(checks(rows))
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db", "png_encoder_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                capture_output=True, text=True,
            )
            output = run.stdout + run.stderr
            self.assertEqual(run.returncode, 0, output[:4000])
            self.assertIn("executed=13 passed=13 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
