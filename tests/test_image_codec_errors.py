"""Compare owned dependency errors, including forwarded and boxed I/O failures."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, installed


def oracle(root):
    patched = root / "image"
    shutil.copytree(IMAGE / "src", patched / "src")
    for name in ("Cargo.toml", "Cargo.lock", "README.md", "LICENSE-APACHE", "LICENSE-MIT"):
        if (IMAGE / name).is_file():
            shutil.copy(IMAGE / name, patched / name)
    # Only expose the private conversions to the Rust test binary.
    for path, method in [
        ("gif", "from_encoding"),
        ("gif", "from_decoding"),
        ("webp/decoder", "from_webp_decode"),
        ("webp/encoder", "from_webp_encode"),
        ("png", "from_png"),
        ("openexr", "to_image_err"),
        ("qoi", "encoding_error"),
        ("qoi", "decoding_error"),
    ]:
        file = patched / f"src/codecs/{path}.rs"
        file.write_text(file.read_text().replace(f"fn {method}(", f"pub fn {method}(", 1))
    (root / "Cargo.toml").write_text("""
[package]
name = "codec-errors"
version = "0.1.0"
edition = "2021"

[dependencies]
image = { path = "image", default-features = false, features = ["gif", "webp", "qoi", "png", "exr"] }
gif = "0.14"
image-webp = "0.2"
qoi = "0.4"
png = "0.18.1"
exr = { version = "1.74", default-features = false }
""")
    (root / "src").mkdir()
    (root / "src/main.rs").write_text("""
use image::{ImageError, ImageFormat, error::{ImageFormatHint, ParameterErrorKind}};
use image::codecs::qoi::{decoding_error, encoding_error};
use std::{error::Error, io::{self, ErrorKind}};
fn io_error() -> io::Error { io::Error::new(ErrorKind::BrokenPipe, "断線") }
fn png_errors() -> Vec<png::DecodingError> {
    let mut file = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut file, 2, 1);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.write_header().unwrap().write_image_data(&[7, 9]).unwrap();
    }
    let open = || png::Decoder::new(io::Cursor::new(file.clone())).read_info().unwrap();
    let small = open().next_frame(&mut [0]).unwrap_err();
    let mut done = open();
    done.next_frame(&mut [0; 2]).unwrap();
    let end = done.next_frame(&mut [0; 2]).unwrap_err();
    let format = png::Decoder::new(io::Cursor::new(vec![0; 64])).read_info().err().unwrap();
    assert!(matches!(small, png::DecodingError::Parameter(_)));
    assert!(matches!(end, png::DecodingError::Parameter(_)));
    assert!(matches!(format, png::DecodingError::Format(_)));
    vec![png::DecodingError::IoError(io_error()), small, end, format, png::DecodingError::LimitsExceeded]
}
fn main() {
    use image_webp::{DecodingError as D, EncodingError as E};
    use gif::EncodingError as G;
    for err in [
        ImageError::from_encoding(G::Io(io_error())),
        ImageError::from_webp_decode(D::IoError(io_error())),
        ImageError::from_webp_encode(E::IoError(io_error())),
        ImageError::from_webp_decode(D::NoMoreFrames),
        ImageError::from_encoding(G::WriterNotFound),
        ImageError::from_webp_encode(E::InvalidDimensions),
        ImageError::from_webp_decode(D::UnsupportedFeature("画像".into())),
        decoding_error(qoi::Error::IoError(io_error())),
        encoding_error(qoi::Error::IoError(io_error())),
        decoding_error(qoi::Error::InvalidMagic { magic: 77 }),
        encoding_error(qoi::Error::InvalidMagic { magic: 77 }),
        ImageError::from_decoding(gif::DecodingError::Io(io_error())),
        ImageError::from_decoding(gif::DecodingError::EndCodeNotFound),
    ].into_iter().chain(png_errors().into_iter().map(ImageError::from_png)) {
        let (channel, format) = match &err {
            ImageError::IoError(e) => {
                assert_eq!((e.kind(), e.to_string()), (ErrorKind::BrokenPipe, "断線".into()));
                println!("IoError");
                continue;
            }
            ImageError::Parameter(e) if matches!(e.kind(), ParameterErrorKind::Generic(_)) => {
                let ParameterErrorKind::Generic(text) = e.kind() else { panic!() };
                println!("Generic {text}");
                continue;
            }
            ImageError::Limits(e) => {
                assert_eq!(e.kind(), image::error::LimitErrorKind::InsufficientMemory);
                println!("Limits");
                continue;
            }
            ImageError::Parameter(e) => {
                assert_eq!(e.kind(), ParameterErrorKind::NoMoreData);
                assert!(e.source().is_none());
                println!("Parameter");
                continue;
            }
            ImageError::Encoding(e) => ("Encoding", e.format_hint()),
            ImageError::Decoding(e) => ("Decoding", e.format_hint()),
            _ => panic!(),
        };
        let ImageFormatHint::Exact(fmt) = format else { panic!() };
        let source = err.source().unwrap();
        match fmt {
            ImageFormat::Gif if channel == "Decoding" => assert!(matches!(
                source.downcast_ref::<gif::DecodingError>(), Some(gif::DecodingError::EndCodeNotFound))),
            ImageFormat::Gif => assert!(matches!(source.downcast_ref::<G>(), Some(G::WriterNotFound))),
            ImageFormat::WebP if channel == "Encoding" =>
                assert!(matches!(source.downcast_ref::<E>(), Some(E::InvalidDimensions))),
            ImageFormat::WebP =>
                assert!(matches!(source.downcast_ref::<D>(), Some(D::UnsupportedFeature(s)) if s == "画像")),
            ImageFormat::Qoi => match source.downcast_ref::<qoi::Error>().unwrap() {
                qoi::Error::IoError(e) => assert_eq!((e.kind(), e.to_string()), (ErrorKind::BrokenPipe, "断線".into())),
                qoi::Error::InvalidMagic { magic: 77 } => (),
                _ => panic!(),
            },
            ImageFormat::Png => assert!(matches!(
                source.downcast_ref::<png::DecodingError>(), Some(png::DecodingError::Format(_)))),
            _ => panic!(),
        }
        println!("{channel} {fmt:?}");
    }
    for error in [
        exr::error::Error::Aborted, exr::error::Error::NotSupported("深い".into()),
        exr::error::Error::Invalid(String::from("bad 'x'").into()), exr::error::Error::Io(io_error()),
    ] {
        let ImageError::Decoding(e) = image::codecs::openexr::to_image_err(error) else { panic!() };
        assert_eq!(e.format_hint(), ImageFormatHint::Exact(ImageFormat::OpenExr));
        println!("Exr {}", e.source().unwrap());
    }
}
""")
    result = subprocess.run(["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True)
    if result.returncode:
        raise AssertionError(result.stderr)
    return result.stdout.splitlines()


def blood_cases(rows):
    gif = "Ext_gif__EncodingError"
    decode = "Ext_image_webp__DecodingError"
    encode = "Ext_image_webp__EncodingError"
    qoi = "Ext_qoi__Error"
    methods = [
        ("error__ImageError_from_encoding", gif, "Io"),
        ("error__ImageError_from_webp_decode", decode, "IoError"),
        ("error__ImageError_from_webp_encode", encode, "IoError"),
    ]
    cases = [*methods, (methods[1][0], decode, "NoMoreFrames"),
             (methods[0][0], gif, "WriterNotFound"), (methods[2][0], encode, "InvalidDimensions"),
             (methods[1][0], decode, "UnsupportedFeature")]
    cases.extend((fn, qoi, variant) for variant in ("IoError", "InvalidMagic")
                 for fn in ("decoding_error", "encoding_error"))
    cases.extend(("error__ImageError_from_decoding", "Ext_gif__DecodingError", variant)
                 for variant in ("Io", "EndCodeNotFound"))
    parameter = ".Parameter { field0: Ext_png__ParameterError { inner: %s } }"
    png = [
        '.IoError { field0: BaIoError { kind: .BrokenPipe, message: "断線" } }',
        parameter % ".ImageBufferSize { expected: 2u64, actual: 1u64 }",
        parameter % ".PolledAfterEndOfImage",
        ".Format { field0: Ext_png__decoder__stream__FormatError { inner: .InvalidSignature } }",
        ".LimitsExceeded",
    ]
    exr = [
        ".Aborted", '.NotSupported { field0: BaCowStr.Borrowed { field0: "深い" } }',
        """.Invalid { field0: BaCowStr.Owned { field0: "bad 'x'" } }""",
        '.Io { field0: BaIoError { kind: .BrokenPipe, message: "断線" } }',
    ]
    yield "namespace baport"
    split = len(cases)
    text_rows = rows[split:]
    rows = rows[:split]
    for n, (source, row) in enumerate(zip([*png, *exr], text_rows, strict=True)):
        name, ty = (("error__ImageError_from_png", "Ext_png__DecodingError") if n < len(png)
                    else ("to_image_err", "Ext_exr__error__Error"))
        kind, _, text = row.partition(" ")
        quoted = json.dumps(text, ensure_ascii=False)
        check = {
            "IoError": '.IoError { field0: io } => io.message == "断線"',
            "Limits": ".Limits { field0: v } => match v.kind { .InsufficientMemory => true, _ => false }",
            "Generic": f".Parameter {{ field0: v }} => match v.kind {{ .Generic {{ field0: x }} => x == {quoted}, _ => false }}",
            "Decoding": """.Decoding { field0: v } => match v.underlying {
                .Some(.AsExt_png__DecodingError { value: .Format { field0: x } }) =>
                    match x.inner { .InvalidSignature => true, _ => false }, _ => false }""",
            "Exr": f""".Decoding {{ field0: v }} => match v.underlying {{
                .Some(.Asstr {{ value: x }}) => x == {quoted}, _ => false }}""",
        }[kind]
        yield f"""test "dependency error text {n}" {{
    let input: {ty} = {source}
    let err = {name}(move input)
    assert match err {{ {check}, _ => false }}
}}"""
    for n, ((method, ty, variant), row) in enumerate(zip(cases, rows, strict=True)):
        source = pattern = "." + variant
        condition = "true"
        if variant in ("Io", "IoError"):
            source += ' { field0: BaIoError { kind: .BrokenPipe, message: "断線" } }'
            pattern += " { field0: io }"
            condition = 'io.message == "断線" && match io.kind { .BrokenPipe => true, _ => false }'
        if variant == "InvalidMagic":
            source += " { magic: 77u32 }"
            pattern += " { magic: x }"
            condition = "x == 77u32"
        if variant == "UnsupportedFeature":
            source += ' { field0: "画像" }'
            pattern += " { field0: x }"
            condition = 'x == "画像"'
        if row == "IoError":
            check = ".IoError { field0: io } => " + condition
        elif row == "Parameter":
            check = """.Parameter { field0: v } =>
                match v.kind { .NoMoreData => true, _ => false }
                && match error__ParameterError_source(v) { .None => true, _ => false }"""
        else:
            channel, fmt = row.split()
            payload = f".Some(.As{ty} {{ value: {pattern} }}) => {condition}, _ => false"
            check = f""".{channel} {{ field0: v }} => match v.format {{
                .Exact {{ field0: .{fmt} }} =>
                    match v.underlying {{ {payload} }}
                    && match error__{channel}Error_source(v) {{ {payload} }},
                _ => false
            }}"""
        yield f"""test "owned codec error {n}" {{
    let input: {ty} = {source}
    let err = {method}(move input)
    assert match err {{ {check}, _ => false }}
}}"""


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageCodecErrors(unittest.TestCase):
    def test_codec_errors(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = oracle(root)
            port = root / "port"
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, capture_output=True)
            (port / "codec_test.blood").write_text("\n".join(blood_cases(rows)))
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "codec.db", "codec_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
            )
            self.assertEqual(run.returncode, 0, run.stderr + run.stdout)
            self.assertIn("executed=22 passed=22 failed=0 skipped=0 refused=0", run.stdout)
