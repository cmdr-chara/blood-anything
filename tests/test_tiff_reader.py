"""Differential checks for optional TIFF readers and checked loan forwarding."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_pnm_bwbit_forwarding import CLI, IMAGE, TOOLCHAIN, installed

PREFIX = "codecs__tiff__TiffDecoder_R__"
METHODS = ("peek_info", "reset_info_from_current_image", "redistribute_limits",
           "prepare_image", "set_limits", "icc_profile", "more_images", "xmp_metadata", "new",
           "interleave_planes", "load_length", "sample_bytes")


def oracle(root):
    (root / "src").mkdir(parents=True)
    shutil.copy(Path(__file__).with_name("tiff_reader_oracle.rs"), root / "src/main.rs")
    (root / "Cargo.toml").write_text(f"""
[package]
name = "tiff-probe"
version = "0.1.0"
edition = "2021"
[workspace]
[dependencies]
image = {{ path = "{IMAGE}", default-features = false, features = ["tiff"] }}
tiff = "0.11"
""")
    shutil.copy(IMAGE / "Cargo.lock", root / "Cargo.lock")
    return subprocess.check_output(
        ["cargo", "+" + TOOLCHAIN, "run", "--quiet", "--offline"], cwd=root, text=True,
    ).splitlines()


EXTRA_METHODS = r"""
impl<R: BufRead + Seek> TiffDecoder<R> {
    fn uninstalled(r: R) -> Result<TiffDecoder<R>, ImageError> {
        let _inner = Decoder::new(r).map_err(ImageError::from_tiff_decode)?;
        Ok(TiffDecoder {
            info: ImageState::Initial,
            limits: tiff::decoder::Limits::default(),
            inner: None,
            buffer: DecodingResult::U8(vec![]),
        })
    }

    fn destructure_tag(&mut self) -> ImageResult<Option<Tag>> {
        let Some(reader) = &mut self.inner else { return Ok(None) };
        match reader.get_tag(TAG_XML_PACKET) {
            Ok(_) => Ok(None),
            Err(tiff::TiffError::FormatError(tiff::TiffFormatError::RequiredTagNotFound(tag))) => Ok(Some(tag)),
            Err(e) => Err(ImageError::from_tiff_decode(e)),
        }
    }

    fn load_length(&mut self) -> ImageResult<usize> {
        let Some(reader) = &mut self.inner else { return Ok(0) };
        let layout = reader.read_image_to_buffer(&mut self.buffer)
            .map_err(ImageError::from_tiff_decode)?;
        if self.buffer.as_buffer(0).as_bytes().len() < layout.complete_len {
            return Err(ImageError::Limits(LimitError::from_kind(
                LimitErrorKind::InsufficientMemory,
            )));
        }
        Ok(layout.planes)
    }

    fn sample_bytes(&mut self, samples: &Vec<i16>, words: [u16; 3], out: &mut [u8]) -> [u8; 6] {
        let Some(reader) = &mut self.inner else { return [0; 6] };
        if reader.more_images() {
            out.copy_from_slice(bytemuck::cast_slice(samples));
        }
        bytemuck::cast(words)
    }

    fn redirected(&mut self, buffer: &mut DecodingResult) -> ImageResult<usize> {
        let Some(reader) = &mut self.inner else { return Ok(0) };
        let layout = reader.read_image_to_buffer(buffer).map_err(ImageError::from_tiff_decode)?;
        Ok(layout.planes)
    }

    fn bytes_twice(&mut self, width: usize) -> usize {
        let loan = self.buffer.as_buffer(0);
        let planes = loan.as_bytes().chunks_exact(width).collect::<Vec<_>>();
        planes.len() + loan.as_bytes().len()
    }

    fn escapes(&mut self) -> Option<&mut Decoder<R>> {
        self.inner.as_mut()
    }

    fn moved_alias(&mut self) -> Option<bool> {
        let Some(reader) = &mut self.inner else { return None };
        let alias = reader;
        Some(alias.more_images())
    }

    fn captured(&mut self) -> Option<bool> {
        let Some(reader) = &mut self.inner else { return None };
        Some((|| reader.more_images())())
    }

    fn removed(&mut self) -> Option<bool> {
        let reader = self.inner.take()?;
        Some(reader.more_images())
    }
}
"""


def expected_bytes(data):
    array = json.loads(data)
    if not array:
        return ".Ok(.None) => true"
    return ".Ok(.Some(b)) => b.len() == 1 && " + " && ".join(
        f"b[{index}] == {value}" for index, value in enumerate(array)
    )


PROVIDERS = r"""namespace baport
priv layer TiffText: BaDisplay_Ext_tiff__TiffUnsupportedError {
    fn render(e: Ext_tiff__TiffUnsupportedError) -> str {
        assert e is .UnknownCompressionMethod
        "unknown compression method".clone()
    }
}
priv layer TiffColorText: BaDebug_Ext_tiff__ColorType {
    fn render(c: Ext_tiff__ColorType) -> str {
        assert c is .RGB { field0: 12 }
        "RGB(12)".clone()
    }
}
priv layer TiffSampleText: BaDebug_Ext_tiff__tags__SampleFormat {
    fn render(s: Ext_tiff__tags__SampleFormat) -> str {
        assert s is .Uint
        "Uint".clone()
    }
}
priv layer TiffOpen: BaReader_Ext_tiff__decoder__Decoder___R___new {
    fn invoke(move raw: u64) -> std.Result<u64, Ext_tiff__TiffError> {
        if raw == 99 { return .Err(.FormatError { field0: .TiffSignatureInvalid }) }
        assert raw >= 100
        .Ok(raw - 100)
    }
}
priv layer TiffXmp: BaReader_Ext_tiff__decoder__Decoder___R___get_tag {
    fn invoke(n: u64, tag: Ext_tiff__tags__Tag) -> std.Result<Ext_tiff__decoder__ifd__Value, Ext_tiff__TiffError> {
        assert tag is .Unknown { field0: 700 }
        if n == 98 { return .Err(.FormatError { field0: .InvalidTag }) }
        if n == 99 { return .Err(.LimitsExceeded) }
        if n == 97 { return .Ok(.Short { field0: 300 }) }
        if n % 10 % 4 < 2 { return .Err(.FormatError { field0: .RequiredTagNotFound { field0: tag } }) }
        .Ok(.Byte { field0: (n % 10 + 20).to_u8() })
    }
}
priv layer TiffBytes: BaReader_Ext_tiff__decoder__ifd__Value__into_u8_vec {
    fn invoke(move v: Ext_tiff__decoder__ifd__Value) -> std.Result<Vec<u8>, Ext_tiff__TiffError> {
        match v {
            .Byte { field0: b } => .Ok(move [b]),
            _ => .Err(.FormatError { field0: .InvalidTypeForTag })
        }
    }
}
priv layer TiffIcc: BaReader_Ext_tiff__decoder__Decoder___R___get_tag_u8_vec {
    fn invoke(n: u64, tag: Ext_tiff__tags__Tag) -> std.Result<Vec<u8>, Ext_tiff__TiffError> {
        assert tag is .IccProfile
        if n % 2 == 0 { return .Err(.FormatError { field0: .RequiredTagNotFound { field0: tag } }) }
        .Ok(move [(n % 10).to_u8()])
    }
}
priv layer TiffMore: BaReader_Ext_tiff__decoder__Decoder___R___more_images {
    fn invoke(n: u64) -> bool { n % 10 >= 4 }
}
fn initialLimits() -> Ext_tiff__decoder__Limits {
    Ext_tiff__decoder__Limits {
        decoding_buffer_size: 268435456, intermediate_buffer_size: 134217728, ifd_value_size: 1048576
    }
}
priv layer TiffDefault: BaReader_Ext_tiff__decoder__Limits_default {
    fn invoke() -> Ext_tiff__decoder__Limits { initialLimits() }
}
priv layer TiffReplace: BaReader_Ext_tiff__decoder__Decoder___R___with_limits {
    fn invoke(n: u64, move l: Ext_tiff__decoder__Limits) -> u64 {
        assert l.decoding_buffer_size == 6 && l.intermediate_buffer_size == 4090 && l.ifd_value_size == 4090
        n + 10
    }
}
priv layer TiffNext: BaReader_Ext_tiff__decoder__Decoder___R___next_image {
    fn invoke(n: u64) -> std.Result<(), Ext_tiff__TiffError> {
        if n == 98 { return .Err(.UnsupportedError { field0: .UnknownCompressionMethod }) }
        if n == 99 { return .Err(.LimitsExceeded) }
        if n % 10 < 4 { return .Err(.FormatError { field0: .ImageFileDirectoryNotFound }) }
        .Ok(())
    }
}
priv layer TiffSize: BaReader_Ext_tiff__decoder__Decoder___R___dimensions {
    fn invoke(n: u64) -> std.Result<(u32, u32), Ext_tiff__TiffError> {
        if n >= 10 && n < 20 { return .Ok((1u32, 3u32)) }
        .Ok((2u32, 1u32))
    }
}
priv layer TiffColor: BaReader_Ext_tiff__decoder__Decoder___R___colortype {
    fn invoke(n: u64) -> std.Result<Ext_tiff__ColorType, Ext_tiff__TiffError> {
        if n >= 10 && n < 20 { return .Ok(.Gray { field0: 16 }) }
        if n == 91 { return .Ok(.RGB { field0: 12 }) }
        if n >= 92 && n <= 94 { return .Ok(.YCbCr { field0: 8 }) }
        .Ok(.RGB { field0: 8 })
    }
}
fn planeLayout() -> Ext_tiff__decoder__BufferLayoutPreference {
    Ext_tiff__decoder__BufferLayoutPreference {
        len: 2, sample_format: .Uint, sample_type: .Some(.U8), row_stride: .Some(2),
        planes: 3, plane_stride: .Some(2), complete_len: 6
    }
}
priv layer TiffRead: BaReader_Ext_tiff__decoder__Decoder___R___read_image_to_buffer {
    fn invoke(n: u64, mut buffer: Ext_tiff__decoder__DecodingResult) -> std.Result<Ext_tiff__decoder__BufferLayoutPreference, Ext_tiff__TiffError> {
        buffer = .U8 { field0: [1, 4, 2] }
        if n == 98 { return .Err(.FormatError { field0: .InvalidTag }) }
        if n != 99 { buffer = .U8 { field0: [1, 4, 2, 5, 3, 6] } }
        .Ok(planeLayout())
    }
}
priv layer TiffSnapshot: BaReader_Ext_tiff__decoder__DecodingResult__as_buffer__as_bytes {
    fn invoke(buffer: Ext_tiff__decoder__DecodingResult, start: u64) -> Vec<u8> {
        assert start == 0
        match buffer {
            .U8 { field0: b } => b.clone(),
            _ => { assert false }
        }
    }
}
priv layer TiffLayout: BaReader_Ext_tiff__decoder__Decoder___R___image_buffer_layout {
    fn invoke(n: u64) -> std.Result<Ext_tiff__decoder__BufferLayoutPreference, Ext_tiff__TiffError> {
        .Ok(Ext_tiff__decoder__BufferLayoutPreference {
            len: 6, sample_format: .Uint, sample_type: .None, row_stride: .None,
            planes: 1, plane_stride: .None, complete_len: 6
        })
    }
}
priv layer TiffFind: BaReader_Ext_tiff__decoder__Decoder___R___find_tag {
    fn invoke(n: u64, tag: Ext_tiff__tags__Tag) -> std.Result<Option<Ext_tiff__decoder__ifd__Value>, Ext_tiff__TiffError> {
        assert n >= 92 && n <= 94
        if tag is .Compression {
            if n == 92 { return .Ok(.Some(.Short { field0: 7 })) }
            return .Ok(.None)
        }
        if tag is .Unknown { field0: id } {
            if id == 530 {
                assert n != 92
                if n == 94 { return .Ok(.None) }
                return .Ok(.Some(.List { field0: [.Short { field0: 1 }, .Short { field0: 1 }] }))
            }
            assert id == 529
            let denom: u32 = if n == 93 { 0 } else { 4 }
            return .Ok(.Some(.List { field0: [
                .Rational { field0: 1, field1: 4 },
                .Rational { field0: 1, field1: 2 },
                .Rational { field0: 1, field1: denom }
            ] }))
        }
        assert false
    }
}
priv layer TiffShort: BaReader_Ext_tiff__decoder__ifd__Value__into_u16 {
    fn invoke(move v: Ext_tiff__decoder__ifd__Value) -> std.Result<u16, Ext_tiff__TiffError> {
        match v {
            .Short { field0: b } => .Ok(b),
            _ => { assert false }
        }
    }
}
priv layer TiffShorts: BaReader_Ext_tiff__decoder__ifd__Value__into_u16_vec {
    fn invoke(move v: Ext_tiff__decoder__ifd__Value) -> std.Result<Vec<u16>, Ext_tiff__TiffError> {
        let data: Vec<u16> = []
        match v {
            .List { field0: l } => {
                for i in 0u64..l.len() {
                    match l[i] {
                        .Short { field0: b } => data.push(b),
                        _ => { assert false }
                    }
                }
            },
            _ => { assert false }
        }
        .Ok(move data)
    }
}
fn freshTiff(n: u64) -> BaOptional_Ext_codecs__tiff__TiffDecoder {
    BaOptional_Ext_codecs__tiff__TiffDecoder {
        state: TiffDecoderView { info: .Initial, limits: initialLimits(), buffer: .U8 { field0: [] } },
        reader: .Some(n)
    }
}
"""

LAYERS = """TiffText, TiffColorText, TiffSampleText, TiffIcc,
    TiffMore, TiffDefault, TiffReplace, TiffNext, TiffSize, TiffColor, TiffLayout,
    TiffFind, TiffShort, TiffShorts, TiffOpen, TiffXmp, TiffBytes, TiffRead, TiffSnapshot"""


def cases(rows):
    yield PROVIDERS
    planar, signed, words, *rows = rows
    check = " && ".join(f"out[{i}] == {v}" for i, v in enumerate(json.loads(planar)))
    signed_check = " && ".join(f"out[{i}] == {v}" for i, v in enumerate(json.loads(signed)))
    words_check = " && ".join(f"raw[{i}] == {v}" for i, v in enumerate(json.loads(words)))
    yield f"""
test "planar RGB and partial reads" {{
    provide {{ {LAYERS} }} {{
        let d = freshTiff(8)
        let loaded = try {PREFIX}load_length<u8>(mut d)
        assert match loaded {{ .Ok(3) => true, _ => false }}
        let out: Vec<u8> = [0, 0, 0, 0, 0, 0]
        let info = ImageInfo {{ dimensions: (2, 1), color_type: .Rgb8, original_color_type: .Rgb8, ycbcr_coefficients: [0.0f32, 0.0f32, 0.0f32] }}
        let ok = try {PREFIX}interleave_planes<u8>(mut d.state, info, move planeLayout(), mut out[..])
        assert match ok {{ .Ok(_) => true, _ => false }}
        assert {check}
        let samples: Vec<i16> = [-32767, -1, 1234]
        let words: [u16; 3] = [65535, 32768, 769]
        let raw = {PREFIX}sample_bytes<u8>(mut d, samples, words, mut out[..])
        assert {signed_check}
        assert {words_check}
        d.reader = .Some(98)
        let failed = try {PREFIX}load_length<u8>(mut d)
        assert match failed {{ .Err(e) => match e.value {{ .Decoding {{ field0: _ }} => true, _ => false }}, _ => false }}
        assert match d.state.buffer {{ .U8 {{ field0: b }} => b.len() == 3, _ => false }}
        d.reader = .Some(99)
        let short = try {PREFIX}load_length<u8>(mut d)
        assert match short {{ .Err(e) => match e.value {{ .Limits {{ field0: _ }} => true, _ => false }}, _ => false }}
        let fewer = try {PREFIX}interleave_planes<u8>(mut d.state, info, move planeLayout(), mut out[..])
        assert match fewer {{ .Err(e) => match e.value {{ .Decoding {{ field0: _ }} => true, _ => false }}, _ => false }}
        assert {signed_check}
    }}
}}"""
    for row in rows:
        meta, icc, xmp = row.split("|")
        n, width, height, color, more = meta.split()
        advance = (
            ".Ok(v) => v.layout.width == 1 && v.layout.height == 3 && (v.layout.color is .L16)"
            if int(n) >= 4 else ".Err(e) => match e.value { .Decoding { field0: _ } => true, _ => false }"
        )
        yield f"""
test "optional TIFF reader {n}" {{
    provide {{ {LAYERS} }} {{
        let raw: u64 = {100 + int(n)}
        let made = try {PREFIX}new<u8>(move raw)
        let d = match move made {{ .Ok(value) => move value, _ => {{ assert false }} }}
        assert d.state.info is .Initial
        assert match d.reader {{ .Some(token) => token == {n}, _ => false }}
        assert match d.state.buffer {{ .U8 {{ field0: b }} => b.len() == 0, _ => false }}
        let allow = Limits {{ max_image_width: .None, max_image_height: .None, max_alloc: .Some(4096) }}
        let deny = Limits {{ max_image_width: .Some(1), max_image_height: .None, max_alloc: .None }}
        let set = try {PREFIX}set_limits<u8>(mut d, move allow)
        assert match set {{ .Ok(_) => true, _ => false }}
        for i in 0u64..2u64 {{
            let prep = try {PREFIX}prepare_image<u8>(mut d)
            assert match prep {{
                .Ok(v) => v.layout.width == {width} && v.layout.height == {height} && (v.layout.color is .{color}),
                _ => false
            }}
        }}
        let limited = try {PREFIX}set_limits<u8>(mut d, move deny)
        assert match limited {{ .Err(e) => match e.value {{ .Limits {{ field0: _ }} => true, _ => false }}, _ => false }}
        assert match d.reader {{ .Some(token) => token == {10+int(n)}, _ => false }}
        let profile = try {PREFIX}icc_profile<u8>(mut d)
        assert match profile {{ {expected_bytes(icc)}, _ => false }}
        let packet = try {PREFIX}xmp_metadata<u8>(mut d)
        assert match packet {{ {expected_bytes(xmp)}, _ => false }}
        assert {PREFIX}more_images<u8>(d) is .{more}
        d.state.info = .Consumed
        let advanced = try {PREFIX}prepare_image<u8>(mut d)
        assert match advanced {{ {advance}, _ => false }}
    }}
}}"""
    yield f"""
test "TIFF missing slot and dependency failures" {{
    let d = freshTiff(91)
    provide {{ {LAYERS} }} {{
        let raw: u64 = 99
        let bad = try {PREFIX}new<u8>(move raw)
        assert match bad {{ .Err(e) => match e.value {{ .Decoding {{ field0: _ }} => true, _ => false }}, _ => false }}
        let unsupported = try {PREFIX}prepare_image<u8>(mut d)
        assert match unsupported {{ .Err(e) => match e.value {{ .Unsupported {{ field0: _ }} => true, _ => false }}, _ => false }}
        d.reader = .Some(93)
        let rational = try {PREFIX}prepare_image<u8>(mut d)
        assert match rational {{ .Err(e) => match e.value {{ .Decoding {{ field0: _ }} => true, _ => false }}, _ => false }}
        d.reader = .Some(94)
        let sampling = try {PREFIX}prepare_image<u8>(mut d)
        assert match sampling {{ .Err(e) => match e.value {{ .Unsupported {{ field0: _ }} => true, _ => false }}, _ => false }}
        d.reader = .Some(92)
        let allow = Limits {{ max_image_width: .None, max_image_height: .None, max_alloc: .Some(4096) }}
        let set = try {PREFIX}set_limits<u8>(mut d, move allow)
        assert match set {{ .Ok(_) => true, _ => false }}
        let valid = try {PREFIX}prepare_image<u8>(mut d)
        assert match valid {{ .Ok(v) => v.layout.color is .Rgb8, _ => false }}
        assert match d.state.info {{
            .At {{ field0: v }} => v.ycbcr_coefficients[0] == 0.25f32 && v.ycbcr_coefficients[1] == 0.5f32 && v.ycbcr_coefficients[2] == 0.25f32,
            _ => false
        }}
        d.state.info = .Consumed
        d.reader = .Some(98)
        let tag = try {PREFIX}prepare_image<u8>(mut d)
        assert match tag {{ .Err(e) => match e.value {{ .Unsupported {{ field0: _ }} => true, _ => false }}, _ => false }}
        d.reader = .Some(99)
        let limit = try {PREFIX}prepare_image<u8>(mut d)
        assert match limit {{ .Err(e) => match e.value {{ .Limits {{ field0: _ }} => true, _ => false }}, _ => false }}
        let xmpLimit = try {PREFIX}xmp_metadata<u8>(mut d)
        assert match xmpLimit {{ .Err(e) => match e.value {{ .Limits {{ field0: _ }} => true, _ => false }}, _ => false }}
        for i in 97u64..99u64 {{
            d.reader = .Some(i)
            let invalid = try {PREFIX}xmp_metadata<u8>(mut d)
            assert match invalid {{ .Err(e) => match e.value {{ .Decoding {{ field0: _ }} => true, _ => false }}, _ => false }}
        }}
        d.reader = .None
        let xmpEmpty = try {PREFIX}xmp_metadata<u8>(mut d)
        assert match xmpEmpty {{ .Ok(.None) => true, _ => false }}
        assert {PREFIX}more_images<u8>(d) is .None
        let profile = try {PREFIX}icc_profile<u8>(mut d)
        assert match profile {{ .Ok(.None) => true, _ => false }}
        let failed = try {PREFIX}prepare_image<u8>(mut d)
        assert match failed {{
            .Err(e) => match e.value {{ .Parameter {{ field0: p }} => p.kind is .FailedAlready, _ => false }},
            _ => false
        }}
    }}
}}"""


@unittest.skipUnless(installed(), "requires pinned image, rustc and native Blood")
class TiffReader(unittest.TestCase):
    def test_metadata_and_limits(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = oracle(root / "oracle")
            self.assertEqual(len(rows), 11)
            source = root / "image"
            for folder in ("src", "benches", "examples"):
                shutil.copytree(IMAGE / folder, source / folder)
            for name in ("Cargo.toml", "Cargo.lock", "README.md", "LICENSE-APACHE", "LICENSE-MIT"):
                if (IMAGE / name).is_file():
                    shutil.copy(IMAGE / name, source / name)
            manifest = source / "Cargo.toml"
            manifest.write_text(manifest.read_text().replace(
                'default = ["rayon", "default-formats"]', 'default = ["tiff"]'
            ))
            with (source / "src/codecs/tiff.rs").open("a") as out:
                out.write(EXTRA_METHODS)
            port = root / "port"
            subprocess.run([*CLI, source / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            funcs = {item["name"]: item for item in report["functions"]}
            for name in METHODS:
                self.assertIsNone(funcs[PREFIX + name]["todo"], name)
            for name in ("escapes", "moved_alias", "captured", "removed", "uninstalled", "destructure_tag",
                         "redirected", "bytes_twice"):
                self.assertTrue(funcs[PREFIX + name]["todo"], name)
            (port / "tiff_reader_test.blood").write_text("\n".join(cases(rows)))
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db", "tiff_reader_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                capture_output=True, text=True,
            )
            output = run.stdout + run.stderr
            self.assertEqual(run.returncode, 0, output[:4000])
            self.assertIn("executed=10 passed=10 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
