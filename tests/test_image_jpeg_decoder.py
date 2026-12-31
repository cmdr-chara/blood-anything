"""Compare the pinned JPEG wrapper's cache, retry and metadata projections."""
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

from test_image_enum_dispatch import META
from test_image_jpeg_errors import check_errors
from test_image_resize_dimensions import CLI, IMAGE, TOOLCHAIN, installed


PREFIX = "codecs__jpeg__decoder__JpegDecoder_R__"
COLORS = ("Luma", "RGB", "RGBA", "LumaA", "CMYK")


def oracle(root, source):
    # Compile the exact wrapper methods against a stateful dependency. Its
    # first header decode can fail. The next one must resume on the same field.
    methods = [re.search(rf"    fn {name}\(.*?\n    }}", source, re.S)[0]
               for name in ("ensure_headers", "prepare_image", *META)]
    code = """
#![allow(dead_code)]
type ImageResult<T> = Result<T, ImageError>;
#[derive(Clone,Copy,Debug)] enum ZuneColorSpace { RGB, RGBA, Luma, LumaA, CMYK }
struct HeaderData { orig_color_space: ZuneColorSpace, width: u16, height: u16 }
struct Options(ZuneColorSpace);
impl Options {
    fn jpeg_set_out_colorspace(&self, value: ZuneColorSpace) -> Self { Self(value) }
}
struct ImageError(u8);
impl ImageError { fn from_jpeg(code: u8) -> Self { Self(code) } }
struct ColorType;
impl ColorType {
    fn from_jpeg(color: ZuneColorSpace) -> u8 {
        use ZuneColorSpace::*;
        match color { Luma => 1, LumaA => 2, RGBA => 4, _ => 3 }
    }
}
struct DecoderPreparedImage(u32, u32, u8);
impl DecoderPreparedImage {
    fn new(w: u32, h: u32, c: u8) -> Self { Self(w, h, c) }
}
mod zune_jpeg {
    use super::*;
    pub struct JpegDecoder<R> {
        pub mode: R, pub color: ZuneColorSpace, pub options: Options,
        pub reads: u8, pub writes: u8, pub blocks: [Vec<u8>; 4],
    }
    impl JpegDecoder<u8> {
        pub fn decode_headers(&mut self) -> Result<(), u8> {
            self.reads += 1;
            if self.reads == 1 && self.mode > 0 { Err(self.mode) } else { Ok(()) }
        }
        pub fn dimensions(&self) -> Option<(usize, usize)> { Some((65535, 29)) }
        pub fn input_colorspace(&self) -> Option<ZuneColorSpace> { Some(self.color) }
        pub fn set_options(&mut self, value: Options) { self.options = value; self.writes += 1; }
        pub fn options(&self) -> &Options { &self.options }
        pub fn icc_profile(&self) -> Option<Vec<u8>> { Some(self.blocks[0].clone()) }
        pub fn exif(&self) -> Option<&Vec<u8>> { Some(&self.blocks[1]) }
        pub fn xmp(&self) -> Option<&Vec<u8>> { None }
        pub fn iptc(&self) -> Option<&Vec<u8>> { Some(&self.blocks[3]) }
    }
}
type R = u8;
struct Adapter { decoder: zune_jpeg::JpegDecoder<R>, header: Option<HeaderData> }
impl Adapter {
""" + "\n".join(methods) + """
}
fn main() {
    use ZuneColorSpace::*;
    for (i,color) in [Luma, RGB, RGBA, LumaA, CMYK].into_iter().enumerate() {
        let mut d = Adapter { header: None, decoder: zune_jpeg::JpegDecoder {
            mode: (i % 4) as u8, color, options: Options(CMYK), reads: 0, writes: 0,
            blocks: [vec![11, 51], vec![22, 52], vec![], vec![44, 54]],
        }};
        for op in [Adapter::icc_profile, Adapter::exif_metadata, Adapter::xmp_metadata,
                   Adapter::iptc_metadata, Adapter::icc_profile, Adapter::exif_metadata] {
            let code = match op(&mut d) {
                Ok(Some(data)) => data[0] as i32 * 100 + data[1] as i32,
                Ok(None) => 0,
                Err(ImageError(n)) => -(n as i32),
            };
            println!("{code} {} {} {:?} {}", d.decoder.reads, d.decoder.writes,
                     d.decoder.options.0, d.header.is_some());
        }
        let Ok(DecoderPreparedImage(w,h,c)) = d.prepare_image() else { panic!() };
        println!("{w} {h} {c} {} {}", d.decoder.reads, d.decoder.writes);
    }
}
"""
    (root / "main.rs").write_text(code)
    subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", "main.rs"],
                   cwd=root, check=True)
    return subprocess.check_output([root / "main"], text=True).splitlines()


def fixture(rows):
    yield """namespace baport
struct Probe {
    mode: u8, color: Ext_zune_core__colorspace__ColorSpace,
    requested: Ext_zune_core__colorspace__ColorSpace, reads: u8, writes: u8
}
priv layer Render: BaDebug_Ext_zune_jpeg__errors__UnsupportedSchemes {
    fn render(value: Ext_zune_jpeg__errors__UnsupportedSchemes) -> str {
        assert value is .LosslessHuffman
        "lossless".clone()
    }
}
impl BaField_Ext_zune_jpeg__JpegDecoder for Probe {
    fn decode_headers(mut p: Probe) -> std.Result<(), Ext_zune_jpeg__errors__DecodeErrors> {
        p.reads += 1
        if p.reads == 1 {
            if p.mode == 1 { return .Err(.LargeDimensions { field0: 995 }) }
            if p.mode == 2 { return .Err(.Unsupported { field0: .LosslessHuffman }) }
            if p.mode == 3 { return .Err(.IllegalMagicBytes { field0: 71 }) }
        }
        .Ok(())
    }
    fn dimensions(p: Probe) -> Option<(u64, u64)> { .Some((65535u64, 29u64)) }
    fn input_colorspace(p: Probe) -> Option<Ext_zune_core__colorspace__ColorSpace> { .Some(p.color) }
    fn set_options_via_options_jpeg_set_out_colorspace(mut p: Probe,
            value: Ext_zune_core__colorspace__ColorSpace) -> () {
        p.writes += 1
        p.requested = value
    }
    fn icc_profile(p: Probe) -> Option<Vec<u8>> { .Some(move [11u8, 51u8]) }
    fn exif(p: Probe) -> Option<Vec<u8>> { .Some(move [22u8, 52u8]) }
    fn xmp(p: Probe) -> Option<Vec<u8>> { .None }
    fn iptc(p: Probe) -> Option<Vec<u8>> { .Some(move [44u8, 54u8]) }
    fn decode_into(mut p: Probe, mut data: [u8]) -> std.Result<(), Ext_zune_jpeg__errors__DecodeErrors> {
        data[0] = 87u8
        if p.mode == 2 { return .Err(.FormatStatic { field0: "read" }) }
        .Ok(())
    }
}
fn code(r: std.Result<Option<Vec<u8>>, BaError0>) -> i32 {
    match r {
        .Ok(.Some(bytes)) => {
            assert bytes.len() == 2
            bytes[0].to_i32() * 100 + bytes[1].to_i32()
        },
        .Ok(.None) => 0,
        .Err(err) => match err.value {
            .Limits { field0: e } => { assert e.kind is .DimensionError; -1 },
            .Unsupported { field0: e } => {
                assert match e.kind { .GenericFeature { field0: desc } => desc == "lossless", _ => false }
                -2
            },
            .Decoding { field0: e } => {
                assert match e.underlying {
                    .Some(.AsExt_zune_jpeg__errors__DecodeErrors { value: .IllegalMagicBytes { field0: v } }) => v == 71,
                    _ => false
                }
                -3
            },
            _ => { assert false }
        }
    }
}"""
    rows = iter(rows)
    for i, color in enumerate(COLORS):
        yield f"""
test "split JPEG loan {color}" {{
    provide {{ Render }} {{
        let d = BaSplit_Ext_codecs__jpeg__decoder__JpegDecoder<Probe> {{
            decoder: Probe {{ mode: {i % 4}, color: .{color}, requested: .CMYK, reads: 0, writes: 0 }},
            header: .None, limits: io__limits__Limits_no_limits()
        }}"""
        for name in (*META, *META[:2]):
            value, reads, writes, requested, cached = next(rows).split()
            yield f"""        assert code(try {PREFIX}{name}<Probe>(mut d)) == {value}
        assert d.decoder.reads == {reads} && d.decoder.writes == {writes}
        assert d.decoder.requested is .{requested}
        assert d.header.is_some() == {cached}"""
        width, height, channels, reads, writes = next(rows).split()
        color_type = ("L8", "La8", "Rgb8", "Rgba8")[int(channels) - 1]
        yield f"""        let prep = try {PREFIX}prepare_image<Probe>(mut d)
        assert match prep {{
            .Ok(image) => image.layout.width == {width} && image.layout.height == {height} && (image.layout.color is .{color_type}),
            _ => false
        }}
        assert d.decoder.reads == {reads} && d.decoder.writes == {writes}
        let allow = Limits {{ max_image_width: .Some(65535), max_image_height: .Some(29), max_alloc: .None }}
        let deny = Limits {{ max_image_width: .Some(65534), max_image_height: .None, max_alloc: .None }}
        assert (try {PREFIX}set_limits<Probe>(mut d, move allow)).is_err() == false
        assert (try {PREFIX}set_limits<Probe>(mut d, move deny)).is_err()
        assert d.limits.max_image_width == .Some(65535)
        let data: [u8; 2] = [1u8, 2u8]
        assert (try {PREFIX}read_image<Probe>(mut d, mut data[..])).is_err()
        assert data[0] == 1u8
        d.header = .Some(HeaderData {{ orig_color_space: .Luma, width: 2, height: 1 }})
        assert (try {PREFIX}read_image<Probe>(mut d, mut data[..])).is_err() == {str(i % 4 == 2).lower()}
        assert data[0] == 87u8 && data[1] == 2u8
        assert d.decoder.reads == {reads} && d.decoder.writes == {writes}
    }}
}}"""


@unittest.skipUnless(installed(), "requires pinned image and native Blood")
class ImageJpegDecoder(unittest.TestCase):
    def test_split_loan(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = (IMAGE / "src/codecs/jpeg/decoder.rs").read_text()
            rows = oracle(root, source)
            self.assertEqual(len(rows), len(COLORS) * 7)
            port = root / "port"
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            check_errors(self, root, port)
            funcs = {f["name"]: f for f in report["functions"]}
            for name in ("ensure_headers", "prepare_image", *META, "set_limits", "read_image"):
                self.assertIsNone(funcs[PREFIX + name]["todo"], name)
            (port / "jpeg_test.blood").write_text("\n".join(fixture(rows)))
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "jpeg_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                capture_output=True, text=True,
            )
            self.assertEqual(run.returncode, 0, run.stderr + run.stdout)
            self.assertIn(f"executed={len(COLORS)} passed={len(COLORS)} failed=0 skipped=0 refused=0",
                          run.stdout)

    def test_reject_escaped_and_redirected_loans(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "alias.rs"
            source.write_text("""
use std::io::BufReader;
struct Header { width: u32 }
pub struct Adapter<R> { decoder: BufReader<R>, header: Option<Header> }
impl<R: std::io::Read> Adapter<R> {
    fn ensure(&mut self) -> Result<(&mut BufReader<R>, &Header), u32> {
        let header = self.header.as_ref().unwrap();
        Ok((&mut self.decoder, header))
    }
    pub fn escape(&mut self) -> Result<&mut BufReader<R>, u32> {
        let (decoder, _) = self.ensure()?;
        Ok(decoder)
    }
    pub fn indirect(&mut self) -> Result<usize, u32> {
        let (decoder, _) = self.ensure()?;
        let alias = decoder;
        Ok(alias.capacity())
    }
    pub fn stored(&mut self) -> Result<u32, u32> {
        let pair = self.ensure()?;
        Ok(pair.1.width)
    }
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            funcs = {f["rust"].split("::")[-1]: f for f in report["functions"]}
            for name in ("escape", "indirect", "stored"):
                self.assertTrue(funcs[name]["todo"], name)
