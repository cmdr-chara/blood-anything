import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
IMAGE = Path(os.environ.get("BA_IMAGE_CHECKOUT", ROOT.parent / "clones" / "image"))
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

ORACLE = r'''
use image::codecs::bmp::BmpDecoder;
use image::codecs::gif::GifDecoder;
use image::codecs::jpeg::JpegDecoder;
use image::codecs::png::{CompressionType, FilterType, PngDecoder, PngEncoder};
use image::codecs::tiff::{TiffDecoder, TiffEncoder};
use image::codecs::webp::{WebPDecoder, WebPEncoder};
use image::{ExtendedColorType, ImageDecoder, ImageEncoder, ImageFormat, ImageReaderOptions};
use image::io::FormatAttributes;
use std::io::Cursor;

fn print_attrs(name: &str, attrs: FormatAttributes) {
    println!(
        "attrs_{}={},{},{:?},{:?},{:?},{:?}",
        name,
        attrs.supports_animation,
        attrs.supports_sequence,
        attrs.icc,
        attrs.exif,
        attrs.xmp,
        attrs.iptc
    );
}

fn encode_png_fast_adaptive() -> Vec<u8> {
    let mut out = Vec::new();
    PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Adaptive)
        .write_image(&[9u8, 8, 7], 1, 1, ExtendedColorType::Rgb8)
        .unwrap();
    out
}

#[cfg(unix)]
fn open_cases() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    use std::path::PathBuf;
    let mut paths: Vec<PathBuf> = ["file.PNG", ".hidden", "empty.", "plain", "two.dots.pnm", "猫.jpg"]
        .into_iter().map(PathBuf::from).collect();
    paths.push(OsString::from_vec(b"raw.\xff".to_vec()).into());
    for path in &paths { std::fs::write(path, b"").unwrap(); }
    paths.push("missing.jpg".into());
    for path in paths {
        let bytes = path.as_os_str().as_encoded_bytes();
        let extension = path.extension().filter(|s| !s.is_empty()).map(|s| s.as_encoded_bytes()).unwrap_or_default();
        let result = match ImageReaderOptions::open(&path) {
            Ok(options) => format!("{:?}", options.format()),
            Err(e) => { assert_eq!(e.kind(), std::io::ErrorKind::NotFound); "NotFound".into() }
        };
        println!("open={bytes:?}|{extension:?}|{result}");
    }
}

fn main() {
    #[cfg(unix)]
    open_cases();
    for format in ImageFormat::all() {
        println!("format={format:?}");
    }
    let bmp = BmpDecoder::new_resumable(Cursor::new(vec![0u8; 4]));
    drop(bmp);
    println!("bmp_resumable_constructed=true");

    let mut reader = Cursor::new(vec![1u8, 2, 3, 4]);
    reader.set_position(2);
    let options = ImageReaderOptions::new(reader);
    println!("reader_new_format={:?}", options.format());
    let inner = options.into_inner();
    println!("reader_new_inner={:?},{}", inner.get_ref(), inner.position());

    let mut reader = Cursor::new(vec![5u8, 6, 7]);
    reader.set_position(1);
    let options = ImageReaderOptions::with_format(reader, ImageFormat::Png);
    println!("reader_with_format={:?}", options.format());
    let inner = options.into_inner();
    println!("reader_with_inner={:?},{}", inner.get_ref(), inner.position());

    let mut default_png = Vec::new();
    PngEncoder::new(&mut default_png)
        .write_image(&[9u8, 8, 7], 1, 1, ExtendedColorType::Rgb8)
        .unwrap();
    let explicit_png = encode_png_fast_adaptive();
    println!(
        "png_default_matches_explicit={},{}",
        default_png == explicit_png,
        default_png.len()
    );

    let gif = GifDecoder::new(Cursor::new(Vec::<u8>::new())).unwrap();
    print_attrs("gif", gif.format_attributes());

    let png_decoder = PngDecoder::new(Cursor::new(default_png.clone()));
    print_attrs("png", png_decoder.format_attributes());
    let apng_decoder = PngDecoder::new(Cursor::new(default_png.clone())).apng().unwrap();
    print_attrs("apng", apng_decoder.format_attributes());

    let jpeg = JpegDecoder::new(Cursor::new(Vec::<u8>::new()));
    print_attrs("jpeg", jpeg.format_attributes());

    let mut tiff_cursor = Cursor::new(Vec::new());
    TiffEncoder::new(&mut tiff_cursor)
        .write_image(&[7u8], 1, 1, ExtendedColorType::L8)
        .unwrap();
    let tiff = TiffDecoder::new(Cursor::new(tiff_cursor.into_inner())).unwrap();
    print_attrs("tiff", tiff.format_attributes());

    let mut webp_bytes = Vec::new();
    WebPEncoder::new_lossless(&mut webp_bytes)
        .write_image(&[1u8, 2, 3], 1, 1, ExtendedColorType::Rgb8)
        .unwrap();
    let webp = WebPDecoder::new(Cursor::new(webp_bytes)).unwrap();
    print_attrs("webp", webp.format_attributes());
}
'''


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


def parse_attrs(stdout):
    values = {}
    for line in stdout.splitlines():
        if not line.startswith("attrs_"):
            continue
        key, data = line.split("=", 1)
        parts = data.split(",")
        values[key[6:]] = {
            "animation": parts[0],
            "sequence": parts[1],
            "icc": parts[2],
            "exif": parts[3],
            "xmp": parts[4],
            "iptc": parts[5],
        }
    return values


def reader_open_probes(oracle):
    if os.name != "posix":
        return "", ""
    layers = ["""
impl BaTrait_std_convert_AsRef for str {
    fn as_ref_std__ffi__OsStr(arg0: Self) -> Ext_std__ffi__OsStr {
        Ext_std__ffi__OsStr { encoded: { let bytes: [u8] = arg0; bytes.to_vec() } }
    }
    fn as_ref_std__path__Path(arg0: Self) -> Ext_std__path__Path {
        Ext_std__path__Path { encoded: { let bytes: [u8] = arg0; bytes.to_vec() } }
    }
    fn as_ref_str(arg0: Self) -> str { arg0.clone() }
}
"""]
    steps = []
    prefix = "io__image_reader_type__ImageReaderOptions_std__io__BufReader_std__fs__File___open"
    for i, line in enumerate(re.findall(r"^open=(.*)$", oracle, re.M)):
        path, ext, result = line.split("|")
        encoded = bytes(json.loads(path))
        try:
            call = f'{prefix}<str>("{encoded.decode()}")'
        except UnicodeDecodeError:
            call = f"{prefix}_impl(Ext_std__path__Path {{ encoded: {path} }})"
        response = ('.Err(BaIoError { kind: .NotFound, message: "missing" })' if result == "NotFound"
                    else f".Ok(BaOpenFile {{ id: {i}u64 }})")
        layers.append(f"""
layer Input{i}: BaFileLines {{
    fn open(path: [u8]) -> std.Result<BaOpenFile, BaIoError> {{
        assert path.to_vec() == {path}
        {response}
    }}
    fn next_line(file: BaOpenFile) -> Option<std.Result<str, BaIoError>> {{ assert false }}
}}""")
        steps.append(f"provide {{ Input{i} }} {{")
        if result == "NotFound":
            steps.append(f"assert match (try {call}) {{ .Err(e) => e.value.kind is .NotFound, _ => false }}")
        else:
            steps.append(f"let opt = match (try {call}) {{ .Ok(v) => v, .Err(_) => {{ assert false }} }}")
            steps.append(f"assert opt.inner.id == {i}u64")
            get_format = "io__image_reader_type__ImageReaderOptions_R__format<BaOpenFile>(opt)"
            if result == "None":
                steps.append(f"assert {get_format}.is_none()")
            else:
                variant = re.fullmatch(r"Some\((\w+)\)", result)[1]
                steps.append(f"assert match {get_format} {{ .Some(.{variant}) => true, _ => false }}")
            if ext == "[]":
                steps.append("assert opt.format.is_none()")
            else:
                steps.append(f"assert match opt.format {{ .Some(.Extension {{ field0: s }}) => s.encoded == {ext}, _ => false }}")
        steps.append("}")
    assert steps
    return "\n".join(layers), "\n    ".join(steps)


def hint(name):
    return f"DecodedMetadataHint.{name}"


def attrs_assertions(actual, values):
    return "\n    ".join([
        f"assert {actual}.supports_animation == {values['animation']}",
        f"assert {actual}.supports_sequence == {values['sequence']}",
        f"assert hint_eq({actual}.icc, {hint(values['icc'])})",
        f"assert hint_eq({actual}.exif, {hint(values['exif'])})",
        f"assert hint_eq({actual}.xmp, {hint(values['xmp'])})",
        f"assert hint_eq({actual}.iptc, {hint(values['iptc'])})",
    ])


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
@unittest.skipUnless((IMAGE / "Cargo.toml").is_file(), "requires pinned image checkout")
class ImageDerivedDefaultProbes(unittest.TestCase):
    def test_real_image_constructors_and_format_attributes(self):
        image = IMAGE
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle_dir = root / "oracle"
            (oracle_dir / "src").mkdir(parents=True)
            (oracle_dir / "Cargo.toml").write_text(
                '[package]\nname = "image_default_oracle"\nversion = "0.1.0"\nedition = "2021"\n'
                f'[dependencies]\nimage = {{ path = "{image.as_posix()}" }}\n'
            )
            (oracle_dir / "src/main.rs").write_text(ORACLE)
            oracle_build = subprocess.run(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet", "--manifest-path", str(oracle_dir / "Cargo.toml")],
                cwd=oracle_dir,
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_build.returncode, 0, oracle_build.stdout + oracle_build.stderr)
            oracle = oracle_build.stdout
            layers, open_checks = reader_open_probes(oracle)
            formats = re.findall(r"^format=(\w+)$", oracle, re.M)
            self.assertTrue(formats)
            format_checks = "\n    ".join(
                f"assert match formats.0[{i}] {{ .{variant} => true, _ => false }}"
                for i, variant in enumerate(formats)
            )
            self.assertIn("bmp_resumable_constructed=true", oracle)
            self.assertIn("reader_new_format=None", oracle)
            self.assertIn("reader_new_inner=[1, 2, 3, 4],2", oracle)
            self.assertIn("reader_with_format=Some(Png)", oracle)
            self.assertIn("reader_with_inner=[5, 6, 7],1", oracle)
            self.assertIn("png_default_matches_explicit=true", oracle)
            attrs = parse_attrs(oracle)
            self.assertEqual(set(attrs), {"gif", "png", "apng", "jpeg", "tiff", "webp"})

            port = root / "port"
            translated = subprocess.run([*CLI, image / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "io__format__ImageFormat_all",
                "codecs__bmp__decoder__DecoderState_default",
                "codecs__bmp__decoder__BmpDecoder_R__new_decoder",
                "codecs__bmp__decoder__BmpDecoder_R__new_resumable",
                "codecs__png__PngEncoder_W__new",
                "io__image_reader_type__ImageReaderOptions_R__new",
                "io__image_reader_type__ImageReaderOptions_R__with_format",
                "format_attributes",
            ]:
                self.assertIn(name, items)
                self.assertIsNone(items[name]["todo"], items[name].get("todo"))

            gif_attrs = attrs_assertions("gif_view_attrs", attrs["gif"])
            png_attrs = attrs_assertions("png_view_attrs", attrs["png"])
            apng_attrs = attrs_assertions("apng_view_attrs", attrs["apng"])
            jpeg_attrs = attrs_assertions("jpeg_view_attrs", attrs["jpeg"])
            tiff_attrs = attrs_assertions("tiff_view_attrs", attrs["tiff"])
            webp_attrs = attrs_assertions("webp_view_attrs", attrs["webp"])
            default_attrs = attrs_assertions("default_view_attrs", {
                "animation": "false", "sequence": "false", "icc": "Unsupported",
                "exif": "Unsupported", "xmp": "Unsupported", "iptc": "Unsupported",
            })

            (port / "image_default_probe_test.blood").write_text(f'''namespace baport

{layers}
pub struct ReaderProbe {{ bytes: Vec<u8>, pos: u64 }}
pub struct WriterProbe {{ bytes: Vec<u8>, failed: bool }}
pub struct DefaultDecoderProbe {{ marker: u8 }}

impl BaTrait_io_decoder_ImageDecoder for DefaultDecoderProbe {{
    fn format_attributes(d: Self) -> FormatAttributes {{ assert false }}
    fn animation_attributes(mut d: Self) -> Option<DecodedAnimationAttributes> {{ assert false }}
    fn more_images(d: Self) -> SequenceControl {{ assert false }}
    fn read_image(mut d: Self, mut buf: [u8]) -> std.Result<DecodedImageAttributes, ImageError> {{ assert false }}
    fn set_limits(mut d: Self, move limits: Limits) -> std.Result<(), ImageError> {{ assert false }}
    fn finish(mut d: Self) -> std.Result<(), ImageError> {{ assert false }}
    fn icc_profile(mut d: Self) -> std.Result<Option<Vec<u8>>, ImageError> {{ assert false }}
    fn exif_metadata(mut d: Self) -> std.Result<Option<Vec<u8>>, ImageError> {{ assert false }}
    fn xmp_metadata(mut d: Self) -> std.Result<Option<Vec<u8>>, ImageError> {{ assert false }}
    fn iptc_metadata(mut d: Self) -> std.Result<Option<Vec<u8>>, ImageError> {{ assert false }}
    fn prepare_image(mut arg0: DefaultDecoderProbe) -> std.Result<DecoderPreparedImage, ImageError> {{
        std.Result<DecoderPreparedImage, ImageError>.Err(ImageError.Limits {{ field0: LimitError {{ kind: LimitErrorKind.DimensionError }} }})
    }}
}}


fn hint_eq(a: DecodedMetadataHint, b: DecodedMetadataHint) -> bool {{
    match (a, b) {{ (.Unsupported, .Unsupported) => true, (.InHeader, .InHeader) => true, (.PerImage, .PerImage) => true, (.None, .None) => true, _ => false }}
}}
fn bmp_state_is_default(value: DecoderState) -> bool {{
    match value {{ .ReadingMetadata {{ progress }} => match progress {{ .NotStarted => true, _ => false }}, _ => false }}
}}
fn bmp_header_is_info(value: BMPHeaderType) -> bool {{ match value {{ .Info => true, _ => false }} }}
fn image_type_is_palette(value: ImageType) -> bool {{ match value {{ .Palette => true, _ => false }} }}
fn spec_is_lenient(value: SpecCompliance) -> bool {{ match value {{ .Lenient => true, _ => false }} }}
fn compression_is_fast(value: CompressionType) -> bool {{ match value {{ .Fast => true, _ => false }} }}
fn filter_is_adaptive(value: FilterType_2) -> bool {{ match value {{ .Adaptive => true, _ => false }} }}
fn palette_is_none(value: Option<Vec<[u8; 3]>>) -> bool {{ match value {{ .None => true, _ => false }} }}
fn bitfields_is_none(value: Option<Bitfields>) -> bool {{ match value {{ .None => true, _ => false }} }}
fn bytes_is_none(value: Option<Vec<u8>>) -> bool {{ match value {{ .None => true, _ => false }} }}
fn text_is_none(value: Option<str>) -> bool {{ match value {{ .None => true, _ => false }} }}
fn format_is_none(value: Option<Format>) -> bool {{ match value {{ .None => true, _ => false }} }}
fn format_is_png(value: Option<Format>) -> bool {{
    match value {{ .Some(inner) => match inner {{ .BuiltIn {{ field0 }} => match field0 {{ .Png => true, _ => false }}, _ => false }}, _ => false }}
}}

fn probe_limits() -> Limits {{
    Limits {{ max_image_width: Option<u32>.None, max_image_height: Option<u32>.None, max_alloc: Option<u64>.None }}
}}

test "image real constructors enum defaults and format attributes" {{
    {open_checks}
    let formats = io__format__ImageFormat_all().it
    assert formats.1 == (0u64, {len(formats)}u64)
    assert formats.0.len() == {len(formats)}u64
    {format_checks}

    let state = codecs__bmp__decoder__DecoderState_default()
    assert bmp_state_is_default(state)

    let direct_bmp = codecs__bmp__decoder__BmpDecoder_R__new_decoder<ReaderProbe>(ReaderProbe {{ bytes: [3u8, 4u8], pos: 2u64 }})
    assert direct_bmp.reader.bytes == [3u8, 4u8]
    assert direct_bmp.reader.pos == 2u64
    assert bmp_header_is_info(direct_bmp.bmp_header_type)
    assert direct_bmp.indexed_color == false
    assert direct_bmp.width == 0
    assert direct_bmp.height == 0
    assert direct_bmp.data_offset == 0u64
    assert direct_bmp.top_down == false
    assert direct_bmp.no_file_header == false
    assert direct_bmp.add_alpha_channel == false
    assert image_type_is_palette(direct_bmp.image_type)
    assert direct_bmp.bit_count == 0u16
    assert direct_bmp.colors_used == 0u32
    assert palette_is_none(direct_bmp.palette)
    assert bitfields_is_none(direct_bmp.bitfields)
    assert bytes_is_none(direct_bmp.icc_profile)
    assert spec_is_lenient(direct_bmp.spec_strictness)
    assert bmp_state_is_default(direct_bmp.state)

    let resumed_bmp = codecs__bmp__decoder__BmpDecoder_R__new_resumable<ReaderProbe>(ReaderProbe {{ bytes: [8u8], pos: 1u64 }})
    assert resumed_bmp.reader.bytes == [8u8]
    assert resumed_bmp.reader.pos == 1u64
    assert spec_is_lenient(resumed_bmp.spec_strictness)
    assert bmp_state_is_default(resumed_bmp.state)

    let encoder = codecs__png__PngEncoder_W__new<WriterProbe>(WriterProbe {{ bytes: [1u8, 2u8], failed: false }})
    assert encoder.w.bytes == [1u8, 2u8]
    assert encoder.w.failed == false
    assert compression_is_fast(encoder.compression)
    assert filter_is_adaptive(encoder.filter)
    assert encoder.icc_profile == []
    assert encoder.exif_metadata == []
    assert text_is_none(encoder.xmp_metadata)

    let reader_probe = ReaderProbe {{ bytes: [1u8, 2u8, 3u8, 4u8], pos: 2u64 }}
    let options = io__image_reader_type__ImageReaderOptions_R__new<ReaderProbe>(reader_probe)
    assert options.inner.bytes == [1u8, 2u8, 3u8, 4u8]
    assert options.inner.pos == 2u64
    assert format_is_none(options.format)
    assert options.limits.max_image_width == Option<u32>.None
    assert options.limits.max_image_height == Option<u32>.None
    assert options.limits.max_alloc == Option<u64>.Some(536870912u64)
    assert spec_is_lenient(options.spec_compliance)

    let formatted = io__image_reader_type__ImageReaderOptions_R__with_format<ReaderProbe>(ReaderProbe {{ bytes: [5u8, 6u8, 7u8], pos: 1u64 }}, ImageFormat.Png)
    assert formatted.inner.bytes == [5u8, 6u8, 7u8]
    assert formatted.inner.pos == 1u64
    assert format_is_png(formatted.format)
    assert formatted.limits.max_alloc == Option<u64>.Some(536870912u64)
    assert spec_is_lenient(formatted.spec_compliance)

    let gif_view = GifDecoderView<ReaderProbe> {{
        options: Ext_gif__DecodeOptions {{
            memory_limit: Ext_gif__MemoryLimit.Unlimited,
            color_output: Ext_gif__ColorOutput.RGBA,
            check_frame_consistency: false,
            skip_frame_decoding: false,
            check_for_end_code: false,
            allow_unknown_blocks: false
        }},
        reader: Option<ReaderProbe>.Some(ReaderProbe {{ bytes: [], pos: 0u64 }}),
        non_disposed_frame: Option<ImageBuffer<Rgba<u8>, Vec<u8>>>.None,
        limits: probe_limits()
    }}
    let gif_view_attrs = codecs__gif__GifDecoder_R__format_attributes<ReaderProbe>(gif_view)
    {gif_attrs}

    let png_view = PngDecoderView {{ color_type: ColorType.L8, limits: probe_limits() }}
    let png_view_attrs = codecs__png__PngDecoder_R__format_attributes<ReaderProbe>(png_view)
    {png_attrs}

    let apng_view = ApngDecoderView {{
        inner: PngDecoderView {{ color_type: ColorType.L8, limits: probe_limits() }},
        current: Option<DynamicImage>.None,
        previous: Option<DynamicImage>.None,
        dispose: Ext_png__DisposeOp.Background,
        raw_frame_buffer: [],
        dispose_region: Option<Rect>.None,
        remaining: 0u32,
        has_thumbnail: false
    }}
    let apng_view_attrs = codecs__png__ApngDecoder_R__format_attributes<ReaderProbe>(apng_view)
    {apng_attrs}

    let jpeg_view_attrs = codecs__jpeg__decoder__JpegDecoder_R__format_attributes<ReaderProbe>(JpegDecoderView {{ limits: probe_limits(), header: Option<HeaderData>.None }})
    {jpeg_attrs}

    let tiff_view = TiffDecoderView {{
        info: ImageState.Initial,
        limits: Ext_tiff__decoder__Limits {{ decoding_buffer_size: 0u64, ifd_value_size: 0u64, intermediate_buffer_size: 0u64 }},
        buffer: Ext_tiff__decoder__DecodingResult.U8 {{ field0: [] }}
    }}
    let tiff_view_attrs = codecs__tiff__TiffDecoder_R__format_attributes<ReaderProbe>(tiff_view)
    {tiff_attrs}

    let webp_view_attrs = codecs__webp__decoder__WebPDecoder_R__format_attributes<ReaderProbe>(WebPDecoderView {{ current: 0u32 }})
    {webp_attrs}

    let default_view_attrs = format_attributes<DefaultDecoderProbe>(DefaultDecoderProbe {{ marker: 1u8 }})
    {default_attrs}
}}
''')

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "image_default_probe_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()
