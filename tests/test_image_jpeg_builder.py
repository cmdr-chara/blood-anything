"""Exercise split-field construction with the actual image and zune JPEG libraries."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_image_jpeg_decoder import PREFIX
from test_image_resize_dimensions import CLI, IMAGE, TOOLCHAIN, installed


EXTRA = r"""
impl<R: BufRead + Seek> JpegDecoder<R> {
    /// Read the dependency settings without preparing an image.
    pub fn configuration_probe(&self) -> (bool, usize, usize, bool) {
        let options = self.decoder.options();
        (options.strict_mode(), options.max_width(), options.max_height(),
         self.header.is_none() && self.limits.max_image_width.is_none()
            && self.limits.max_image_height.is_none() && self.limits.max_alloc.is_none())
    }

    fn redirected_source(first: R, second: R) -> JpegDecoder<R> {
        let options = zune_core::options::DecoderOptions::default().set_max_width(13);
        let decoder = zune_jpeg::JpegDecoder::new_with_options(second, options);
        drop(first);
        JpegDecoder { decoder, header: None, limits: Limits::no_limits() }
    }

    fn copied_options(r: R) -> JpegDecoder<R> {
        let options = zune_core::options::DecoderOptions::default().set_max_width(13);
        let decoder = zune_jpeg::JpegDecoder::new_with_options(r, options);
        assert!(options.max_width() == 13);
        JpegDecoder { decoder, header: None, limits: Limits::no_limits() }
    }

    fn indirect_decoder(r: R) -> JpegDecoder<R> {
        let options = zune_core::options::DecoderOptions::default().set_max_width(13);
        let decoder = zune_jpeg::JpegDecoder::new_with_options(r, options);
        let alias = decoder;
        JpegDecoder { decoder: alias, header: None, limits: Limits::no_limits() }
    }

    fn fail_after_open() -> Limits { panic!("after open") }

    fn divergent_initializer(r: R) -> JpegDecoder<R> {
        let options = zune_core::options::DecoderOptions::default().set_max_width(13);
        let decoder = zune_jpeg::JpegDecoder::new_with_options(r, options);
        let limits = Self::fail_after_open();
        JpegDecoder { decoder, header: None, limits }
    }

    fn custom_options(r: R) -> JpegDecoder<R> {
        let options = zune_core::options::DecoderOptions::default().custom_mode(true);
        let decoder = zune_jpeg::JpegDecoder::new_with_options(r, options);
        let limits = Limits::no_limits();
        JpegDecoder { decoder, header: None, limits }
    }
}

trait CustomUpdate {
    fn custom_mode(self, flag: bool) -> Self;
}
impl CustomUpdate for zune_core::options::DecoderOptions {
    fn custom_mode(self, flag: bool) -> Self {
        self.set_strict_mode(!flag)
    }
}
"""

RUST = r"""
use image::{codecs::jpeg::JpegDecoder, ImageDecoder, SpecCompliance};
use std::io::Cursor;
fn main() {
    let data = std::fs::read(std::env::args_os().nth(1).unwrap()).unwrap();
    for spec in [None, Some(SpecCompliance::Lenient), Some(SpecCompliance::Strict)] {
        let mut d = match spec {
            None => JpegDecoder::new(Cursor::new(&data)),
            Some(s) => JpegDecoder::with_spec_compliance(Cursor::new(&data), s),
        };
        let (strict, w, h, initial) = d.configuration_probe();
        assert!(initial);
        let layout = d.prepare_image().unwrap().layout;
        assert!(!d.configuration_probe().3);
        assert_eq!(layout.color, image::ColorType::Rgb8);
        println!("{strict} {w} {h} {} {}", layout.width, layout.height);
    }
}
"""


def source_tree(root):
    source = root / "image"
    for folder in ("src", "benches", "examples"):
        shutil.copytree(IMAGE / folder, source / folder)
    for name in ("Cargo.toml", "Cargo.lock", "README.md", "LICENSE-APACHE", "LICENSE-MIT"):
        if (IMAGE / name).is_file():
            shutil.copy(IMAGE / name, source / name)
    manifest = source / "Cargo.toml"
    manifest.write_text(manifest.read_text().replace(
        'default = ["rayon", "default-formats"]', 'default = ["jpeg"]'
    ))
    decoder = source / "src/codecs/jpeg/decoder.rs"
    decoder.write_text(decoder.read_text().replace(
        "pub(crate) fn with_spec_compliance", "pub fn with_spec_compliance", 1
    ) + EXTRA)
    return source


def oracle(root, source):
    (root / "src").mkdir(parents=True)
    (root / "src/main.rs").write_text(RUST)
    (root / "Cargo.toml").write_text(f"""
[package]
name = "jpeg-builder-probe"
version = "0.1.0"
edition = "2021"
[workspace]
[dependencies]
image = {{ path = "{source}", default-features = false, features = ["jpeg"] }}
""")
    shutil.copy(source / "Cargo.lock", root / "Cargo.lock")
    return subprocess.check_output(
        ["cargo", "+" + TOOLCHAIN, "run", "--quiet", "--offline", "--",
         IMAGE / "tests/images/jpg/portrait_2.jpg"], cwd=root, text=True,
    ).splitlines()


PROVIDERS = """namespace baport
struct Reader {
    token: u32, opened: bool, strict: bool, width: u64, height: u64, reads: u32,
    image_width: u64, image_height: u64
}
priv layer Defaults: BaOptions_Ext_zune_core__options__DecoderOptions {
    fn initial() -> Ext_zune_core__options__DecoderOptions {
        let flags = Ext_zune_core__options__decoder__DecoderFlags {
            inflate_confirm_adler: false, png_confirm_crc: false, jpg_error_on_non_conformance: false,
            zune_use_unsafe: true, zune_use_sse2: true, zune_use_sse3: true, zune_use_sse41: true,
            zune_use_avx: true, zune_use_avx2: true, png_add_alpha_channel: false, zune_use_neon: true,
            png_strip_16_bit_to_8_bit: false, png_decode_animated: true, gif_decode_animated: true,
            jxl_decode_animated: true, hvec_use_videotoolbox: true
        }
        Ext_zune_core__options__DecoderOptions {
            max_width: 16384, max_height: 16384, out_colorspace: .RGB,
            jpeg_scale: .None, max_scans: 100, max_metadata_size: 16777216, deflate_limit: 1073741824,
            flags: flags, endianness: .BE, hevc_max_mdat_size: 16777216, num_threads: 4
        }
    }
    fn set_strict_mode(move p: Ext_zune_core__options__DecoderOptions, value: bool) -> Ext_zune_core__options__DecoderOptions {
        let q = move p
        assert q.max_width == 16384 && q.max_height == 16384
        q.flags.jpg_error_on_non_conformance = value
        q.flags.inflate_confirm_adler = value
        q.flags.png_confirm_crc = value
        q
    }
    fn set_max_width(move p: Ext_zune_core__options__DecoderOptions, value: u64) -> Ext_zune_core__options__DecoderOptions {
        let q = move p
        assert q.max_height == 16384
        q.max_width = value
        q
    }
    fn set_max_height(move p: Ext_zune_core__options__DecoderOptions, value: u64) -> Ext_zune_core__options__DecoderOptions {
        let q = move p
        assert q.max_width == 18446744073709551615u64
        q.max_height = value
        q
    }
}
impl BaBuild_Ext_zune_jpeg__JpegDecoder___T___new_with_options for Reader {
    fn new_with_options(move source: Reader, move options: Ext_zune_core__options__DecoderOptions) -> Reader {
        assert source.opened == false
        Reader {
            token: source.token, opened: true, strict: options.flags.jpg_error_on_non_conformance,
            width: options.max_width, height: options.max_height, reads: 0,
            image_width: source.image_width, image_height: source.image_height
        }
    }
}
priv layer Render: BaDebug_Ext_zune_jpeg__errors__UnsupportedSchemes {
    fn render(value: Ext_zune_jpeg__errors__UnsupportedSchemes) -> str { assert false }
}
impl BaField_Ext_zune_jpeg__JpegDecoder for Reader {
    fn decode_headers(mut p: Reader) -> std.Result<(), Ext_zune_jpeg__errors__DecodeErrors> {
        assert p.opened
        p.reads += 1
        .Ok(())
    }
    fn dimensions(p: Reader) -> Option<(u64, u64)> { .Some((p.image_width, p.image_height)) }
    fn input_colorspace(p: Reader) -> Option<Ext_zune_core__colorspace__ColorSpace> { .Some(.RGB) }
    fn set_options_via_options_jpeg_set_out_colorspace(mut p: Reader,
            value: Ext_zune_core__colorspace__ColorSpace) -> () { assert value is .RGB }
    fn icc_profile(p: Reader) -> Option<Vec<u8>> { assert false }
    fn exif(p: Reader) -> Option<Vec<u8>> { assert false }
    fn xmp(p: Reader) -> Option<Vec<u8>> { assert false }
    fn iptc(p: Reader) -> Option<Vec<u8>> { assert false }
    fn decode_into(mut p: Reader, mut data: [u8]) -> std.Result<(), Ext_zune_jpeg__errors__DecodeErrors> {
        assert false
    }
}
"""


def cases(rows):
    yield PROVIDERS
    for i, (spec, row) in enumerate(zip((None, "Lenient", "Strict"), rows)):
        strict, w, h, width, height = row.split()
        invocation = (f"with_spec_compliance<Reader>(move input, SpecCompliance.{spec})"
                      if spec else "new<Reader>(move input)")
        yield f"""
test "split constructor {spec or 'default'}" {{
    provide {{ Defaults, Render }} {{
        let input = Reader {{ token: {i+5}, opened: false, strict: false, width: 0, height: 0,
                              reads: 0, image_width: {width}, image_height: {height} }}
        let d = {PREFIX}{invocation}
        assert d.decoder.token == {i+5} && d.decoder.opened && d.decoder.strict == {strict}
        assert d.decoder.width == {w}u64 && d.decoder.height == {h}u64
        assert d.header.is_none() && d.decoder.reads == 0
        assert d.limits.max_image_width.is_none() && d.limits.max_image_height.is_none()
        assert d.limits.max_alloc.is_none()
        let prepared = try {PREFIX}prepare_image<Reader>(mut d)
        assert match prepared {{
            .Ok(image) => image.layout.width == {width} && image.layout.height == {height}
                            && (image.layout.color is .Rgb8),
            _ => false
        }}
        assert d.header.is_some() && d.decoder.reads == 1
    }}
}}"""


@unittest.skipUnless(installed(), "requires pinned image, rustc and native Blood")
class ImageJpegBuilder(unittest.TestCase):
    def test_build_and_lend(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = source_tree(root)
            rows = oracle(root / "oracle", source)
            self.assertEqual(len(rows), 3)
            port = root / "port"
            subprocess.run([*CLI, source / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            functions = {f["name"]: f for f in json.loads(
                (port / "translation.json").read_text())["functions"]}
            for name in ("new", "with_spec_compliance", "ensure_headers", "prepare_image"):
                self.assertIsNone(functions[PREFIX + name]["todo"], name)
            self.assertIn(PREFIX + "with_spec_compliance", functions[PREFIX + "new"]["calls"])
            for name in ("redirected_source", "copied_options", "indirect_decoder",
                         "custom_options", "divergent_initializer"):
                self.assertTrue(functions[PREFIX + name]["todo"], name)
            (port / "jpeg_builder_test.blood").write_text("\n".join(cases(rows)))
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db", "jpeg_builder_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                capture_output=True, text=True,
            )
            output = run.stdout + run.stderr
            self.assertEqual(run.returncode, 0, output[:4000])
            self.assertIn("executed=3 passed=3 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
