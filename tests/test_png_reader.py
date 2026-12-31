"""Differential checks for fallible loans from the pinned PNG adapter."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_pnm_bwbit_forwarding import CLI, IMAGE, TOOLCHAIN, installed
import png_text_cases

PREFIX = "codecs__png__PngDecoder_R__"
METHODS = ("new", "with_limits", "ensure_reader_and_header", "gamma_value", "is_apng", "icc_profile",
           "exif_metadata", "prepare_image", "read_image", "set_limits",
           "xmp_metadata", "iptc_metadata")


def oracle(root):
    (root / "src").mkdir(parents=True)
    shutil.copy(Path(__file__).with_name("png_reader_oracle.rs"), root / "src/main.rs")
    (root / "Cargo.toml").write_text(f"""
[package]
name = "png-probe"
version = "0.1.0"
edition = "2021"
[workspace]
[dependencies]
image = {{ path = "{IMAGE}", default-features = false, features = ["png"] }}
png = "0.18"
""")
    shutil.copy(IMAGE / "Cargo.lock", root / "Cargo.lock")
    return subprocess.check_output(
        ["cargo", "+" + TOOLCHAIN, "run", "--quiet", "--offline"], cwd=root, text=True,
    ).splitlines()


PROVIDERS = r"""namespace baport
fn metadata(n: u64) -> Ext_png__Info {
    let gamma: Option<Ext_png__ScaledFloat> = if n % 2 == 1 {
        .Some(Ext_png__ScaledFloat { field0: 45455 + n.to_u32() })
    } else { .None }
    let animation: Option<Ext_png__AnimationControl> = if n >= 4 {
        .Some(Ext_png__AnimationControl { num_frames: 1, num_plays: 0 })
    } else { .None }
    let icc: Option<BaCowBytes> = if n % 2 == 1 {
        .Some(.Owned { field0: [9, 8, n.to_u8()] })
    } else { .None }
    let exif: Option<BaCowBytes> = if n % 4 >= 2 {
        .Some(.Borrowed { field0: [7, n.to_u8(), 5] })
    } else { .None }
    Ext_png__Info {
        width: 2, height: 1, bit_depth: .Eight, color_type: .Rgb, interlaced: false,
        sbit: .None, trns: .None, pixel_dims: .None, palette: .None,
        gama_chunk: gamma, chrm_chunk: .None, bkgd: .None, frame_control: .None,
        animation_control: animation, source_gamma: .None, source_chromaticities: .None,
        srgb: .None, icc_profile: icc, coding_independent_code_points: .None,
        mastering_display_color_volume: .None, content_light_level: .None, exif_metadata: exif,
        uncompressed_latin1_text: [], compressed_latin1_text: [], utf8_text: []
    }
}
priv layer PngProbeHeader: BaReader_Ext_png__Decoder___R___read_header_info {
    fn invoke(n: u64) -> std.Result<Ext_png__Info, Ext_png__DecodingError> {
        assert n < 10
        if n == 9 { return .Err(.LimitsExceeded) }
        .Ok(metadata(n))
    }
}
priv layer PngProbeExpand: BaReader_Ext_png__Decoder___R___set_transformations_Ext_png__Transformations__EXPAND {
    fn invoke(n: u64) -> () { assert n < 8 }
}
priv layer PngProbeStart: BaReader_Ext_png__Decoder___R___read_info {
    fn invoke(n: u64) -> std.Result<u64, Ext_png__DecodingError> { .Ok(n + 10) }
}
priv layer PngProbeLayout: BaReader_Ext_png__Reader___R___output_color_type {
    fn invoke(n: u64) -> (Ext_png__ColorType, Ext_png__BitDepth) {
        assert n >= 10 && n < 18
        (.Rgb, .Eight)
    }
}
priv layer PngProbeRelease: BaStaged_Ext_codecs__png__PngDecoderRelease {
    fn source(n: u64) -> () { assert n == 8 || n == 9 }
    fn reader(n: u64) -> () { assert false }
}
priv layer PngProbeFrame: BaReader_Ext_png__Reader___R___next_frame {
    fn invoke(n: u64, mut dst: [u8]) -> std.Result<Ext_png__OutputInfo, Ext_png__DecodingError> {
        assert n >= 10 && n < 18 && dst.len() == 6
        dst[0] = (n - 10).to_u8()
        for i in 1u64..6u64 { dst[i] = (i + 1).to_u8() }
        .Ok(Ext_png__OutputInfo { width: 2, height: 1, bit_depth: .Eight, color_type: .Rgb, line_size: 6 })
    }
}
priv layer PngProbeInfo: BaReader_Ext_png__Reader___R___info {
    fn invoke(n: u64) -> Ext_png__Info {
        if n == 20 {
            let info = metadata(0)
            info.source_gamma = .Some(Ext_png__ScaledFloat { field0: 45455 })
            return info
        }
        assert n >= 10 && n < 18
        metadata(n - 10)
    }
}
priv layer PngProbeCreate: BaReader_Ext_png__Decoder___R___new_with_limits {
    fn invoke(move raw: u64, config: Ext_png__Limits) -> u64 {
        assert raw >= 100 && raw <= 112
        let expected: u64 = match raw {
            108 => 65536,
            110 => 32768,
            111 => 4294967297,
            _ => 18446744073709551615
        }
        assert config.bytes == expected
        if raw >= 110 { return 0 }
        raw - 100
    }
}
priv layer PngProbeTextMode: BaReader_Ext_png__Decoder___R___set_ignore_text_chunk {
    fn invoke(token: u64, ignore: bool) -> () { assert token < 10 && !ignore }
}
fn fresh(n: u64) -> BaStaged_Ext_codecs__png__PngDecoder {
    provide { PngProbeCreate, PngProbeTextMode } {
        let raw = n + 100
        if n == 8 {
            let limits = Limits { max_image_width: .Some(1), max_image_height: .None, max_alloc: .Some(65536) }
            return codecs__png__PngDecoder_R__with_limits<u8>(move raw, move limits)
        }
        return codecs__png__PngDecoder_R__new<u8>(move raw)
    }
}
"""

NEGATIVES = r"""
trait LocalSetting { fn set_chunk_mode(&mut self, mode: bool); }
impl<R: BufRead + Seek> LocalSetting for png::Decoder<R> {
    fn set_chunk_mode(&mut self, mode: bool) { self.set_ignore_text_chunk(!mode); }
}

impl<R: BufRead + Seek> PngDecoder<R> {
    fn local_setter(r: R, limits: Limits) -> Self {
        let mut d = png::Decoder::new_with_limits(r, png::Limits { bytes: 42 });
        d.set_chunk_mode(false);
        Self { decoder: Some(d), color_type: ColorType::L8, reader: None, limits }
    }

    fn captured_source(r: R, limits: Limits) -> Self {
        let bytes = (|| { let _source = &r; 27usize })();
        let mut d = png::Decoder::new_with_limits(r, png::Limits { bytes });
        d.set_ignore_text_chunk(false);
        Self { decoder: Some(d), color_type: ColorType::L8, reader: None, limits }
    }

    fn moved_decoder(r: R, limits: Limits) -> Self {
        let mut d = png::Decoder::new_with_limits(r, png::Limits { bytes: 52 });
        d.set_ignore_text_chunk(false);
        let renamed = d;
        Self { decoder: Some(renamed), color_type: ColorType::L8, reader: None, limits }
    }

    fn redirected_input(r: R, alternate: R) -> Self {
        drop(r);
        Self::with_limits(alternate, Limits::no_limits())
    }

    fn alias_escapes(&mut self) -> ImageResult<&png::Info<'static>> {
        let reader = self.ensure_reader_and_header()?;
        Ok(reader.info())
    }

    fn moved_alias(&mut self) -> ImageResult<bool> {
        let reader = self.ensure_reader_and_header()?;
        let alias = reader;
        Ok(alias.info().animation_control.is_some())
    }

    fn redirected(&mut self, other: &mut png::Reader<R>, flag: bool) -> ImageResult<bool> {
        let mut reader = self.ensure_reader_and_header()?;
        if flag { reader = other; }
        Ok(reader.info().animation_control.is_some())
    }
}
"""


def expected_bytes(data):
    array = json.loads(data)
    if not array:
        return ".Ok(.None) => true"
    return ".Ok(.Some(b)) => b.len() == 3 && " + " && ".join(
        f"b[{index}] == {value}" for index, value in enumerate(array)
    )


def cases(rows):
    yield PROVIDERS
    for raw, amount in enumerate((32768, 4294967297, 18446744073709551615), 110):
        yield f"""
test "png configured source {raw}" {{
    provide {{ PngProbeCreate, PngProbeTextMode, PngProbeHeader, PngProbeExpand,
              PngProbeStart, PngProbeLayout, PngProbeRelease, PngProbeInfo }} {{
        let settings = Limits {{
            max_image_width: .Some(2), max_image_height: .Some(1), max_alloc: .Some({amount}u64)
        }}
        let d = {PREFIX}with_limits<u8>(move {raw}u64, move settings)
        assert d.source == .Some(0) && d.reader == .None
        assert match d.state.color_type {{ .L8 => true, _ => false }}
        assert d.state.limits.max_image_width == .Some(2)
        assert d.state.limits.max_image_height == .Some(1)
        assert d.state.limits.max_alloc == .Some({amount}u64)
        let prepared = try {PREFIX}prepare_image<u8>(mut d)
        assert match prepared {{
            .Ok(v) => v.layout.width == 2 && v.layout.height == 1
                && match v.layout.color {{ .Rgb8 => true, _ => false }},
            _ => false
        }}
        assert d.source == .None && d.reader == .Some(10)
    }}
}}"""
    for row in rows:
        meta, icc, exif, pixels = row.split("|")
        n, gamma, animated, w, h, color = meta.split()
        test_gamma = ".Ok(.None) => true" if gamma == "-1" else f".Ok(.Some(v)) => v == {gamma}"
        yield f"""
test "png staged reader {n}" {{
    let d = fresh({n})
    assert d.source == .Some({n}) && d.reader == .None
    assert match d.state.color_type {{ .L8 => true, _ => false }}
    assert d.state.limits.max_image_width == .None && d.state.limits.max_image_height == .None
    assert d.state.limits.max_alloc == .None
    provide {{ PngProbeHeader, PngProbeExpand, PngProbeStart, PngProbeLayout, PngProbeRelease, PngProbeInfo, PngProbeFrame }} {{
        let g = try {PREFIX}gamma_value<u8>(mut d)
        assert match g {{ {test_gamma}, _ => false }}
        let a = try {PREFIX}is_apng<u8>(mut d)
        assert match a {{ .Ok(v) => v == {animated}, _ => false }}
        let p = try {PREFIX}prepare_image<u8>(mut d)
        assert match p {{
            .Ok(v) => v.layout.width == {w} && v.layout.height == {h}
                && match v.layout.color {{ .{color} => true, _ => false }},
            _ => false
        }}
        let animation = try codecs__png__ApngDecoder_R__prepare_image<u8>(mut d)
        assert match animation {{
            .Ok(v) => v.layout.width == {w} && v.layout.height == {h}
                && match v.layout.color {{ .{color} => true, _ => false }},
            _ => false
        }}
        let profile = try {PREFIX}icc_profile<u8>(mut d)
        assert match profile {{ {expected_bytes(icc)}, _ => false }}
        let metadata = try {PREFIX}exif_metadata<u8>(mut d)
        assert match metadata {{ {expected_bytes(exif)}, _ => false }}
        let dst: Vec<u8> = [0, 0, 0, 0, 0, 0]
        let image = try {PREFIX}read_image<u8>(mut d, mut dst[..])
        assert match image {{
            .Ok(v) => match v.original_color_type {{ .Some(.Rgb8) => true, _ => false }},
            _ => false
        }}
        let expected: Vec<u8> = {pixels}
        for i in 0u64..6u64 {{ assert dst[i] == expected[i] }}
    }}
    assert match d.source {{ .None => true, _ => false }}
    assert match d.reader {{ .Some(token) => token == {10+int(n)}, _ => false }}
}}"""
    # Exercise the Some branch on a supplied, already-open reader as well.
    yield f"""
test "png staged cached source gamma" {{
    let d = fresh(0)
    d.source = .None
    d.reader = .Some(20)
    provide {{ PngProbeHeader, PngProbeExpand, PngProbeStart, PngProbeLayout, PngProbeRelease, PngProbeInfo }} {{
        let g = try {PREFIX}gamma_value<u8>(mut d)
        assert match g {{ .Ok(.Some(v)) => v == 0.45455f64, _ => false }}
    }}
}}"""
    for n, reason in [(8, "DimensionError"), (9, "InsufficientMemory")]:
        yield f"""
test "png staged reader {reason}" {{
    let d = fresh({n})
    provide {{ PngProbeHeader, PngProbeExpand, PngProbeStart, PngProbeLayout, PngProbeRelease, PngProbeInfo }} {{
        let first = try {PREFIX}gamma_value<u8>(mut d)
        assert match first {{
            .Err(e) => match e.value {{
                .Limits {{ field0: l }} => match l.kind {{ .{reason} => true, _ => false }},
                _ => false
            }},
            _ => false
        }}
        let again = try {PREFIX}is_apng<u8>(mut d)
        assert match again {{
            .Err(e) => match e.value {{
                .Parameter {{ field0: p }} => match p.kind {{ .NoMoreData => true, _ => false }},
                _ => false
            }},
            _ => false
        }}
    }}
    assert match d.source {{ .None => true, _ => false }}
    assert match d.reader {{ .None => true, _ => false }}
}}"""


@unittest.skipUnless(installed(), "requires pinned image, rustc and native Blood")
class PngReader(unittest.TestCase):
    def test_metadata_and_dimension_failure(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = oracle(root / "oracle")
            text_rows = [row for row in rows if row.startswith("text|")]
            rows = [row for row in rows if not row.startswith("text|")]
            self.assertEqual(len(rows), 8)
            self.assertEqual(len(text_rows), 4)
            source = root / "image"
            for folder in ("src", "benches", "examples"):
                shutil.copytree(IMAGE / folder, source / folder)
            for name in ("Cargo.toml", "Cargo.lock", "README.md", "LICENSE-APACHE", "LICENSE-MIT"):
                if (IMAGE / name).is_file():
                    shutil.copy(IMAGE / name, source / name)
            manifest = source / "Cargo.toml"
            manifest.write_text(manifest.read_text().replace(
                'default = ["rayon", "default-formats"]', 'default = ["png"]'
            ))
            with (source / "src/codecs/png.rs").open("a") as out:
                out.write(NEGATIVES + png_text_cases.NEGATIVES)
            port = root / "port"
            subprocess.run([*CLI, source / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            funcs = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(funcs["codecs__png__ApngDecoder_R__prepare_image"]["todo"])
            self.assertTrue(funcs["codecs__png__ApngDecoder_R__through_alias"]["todo"])
            for name in METHODS:
                self.assertIsNone(funcs[PREFIX + name]["todo"], name)
            self.assertIn(PREFIX + "with_limits", funcs[PREFIX + "new"]["calls"])
            self.assertIn("BaReader_Ext_png__Decoder___R___set_ignore_text_chunk",
                          funcs[PREFIX + "with_limits"]["needs"])
            for name in ("local_setter", "captured_source", "moved_decoder", "redirected_input",
                         "alias_escapes", "moved_alias", "redirected",
                         "source_alias", "source_redirect", "borrowed_text"):
                self.assertTrue(funcs[PREFIX + name]["todo"], name)
            checks = [*cases(rows), *png_text_cases.cases(PREFIX, text_rows)]
            (port / "png_reader_test.blood").write_text("\n".join(checks))
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db", "png_reader_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                capture_output=True, text=True,
            )
            output = run.stdout + run.stderr
            self.assertEqual(run.returncode, 0, output[:4000])
            self.assertIn("executed=18 passed=18 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
