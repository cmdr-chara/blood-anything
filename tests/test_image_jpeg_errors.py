"""Compare complete JPEG error payloads with image's pinned conversion."""
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

from test_image_resize_dimensions import IMAGE, TOOLCHAIN


def oracle(root):
    source = (IMAGE / "src/codecs/jpeg/decoder.rs").read_text()
    method = re.search(r"    fn from_jpeg\(err: .*?\n    }", source, re.S)[0]
    # Keep the conversion itself unchanged. The dependency supplies the
    # handwritten Debug spelling of its fieldless tag.
    code = """
mod zune_jpeg {
    pub mod errors {
        pub struct Tag;
        impl std::fmt::Debug for Tag {
            fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("lossless")
            }
        }
        pub enum DecodeErrors {
            Unsupported(Tag), LargeDimensions(usize), FormatStatic(&'static str),
            IllegalMagicBytes(u16), IoErrors(&'static str),
        }
    }
}
use zune_jpeg::errors::{Tag, DecodeErrors as E};
enum ImageFormat { Jpeg }
mod error { pub enum LimitErrorKind { DimensionError } }
struct UnsupportedError(String);
enum UnsupportedErrorKind { GenericFeature(String) }
impl UnsupportedError {
    fn from_format_and_kind(_: ImageFormat, kind: UnsupportedErrorKind) -> Self {
        let UnsupportedErrorKind::GenericFeature(message) = kind;
        Self(message)
    }
}
struct LimitError;
impl LimitError { fn from_kind(_: error::LimitErrorKind) -> Self { Self } }
struct DecodingError(E);
impl DecodingError { fn new(_: ImageFormat, err: E) -> Self { Self(err) } }
enum ImageError { Unsupported(UnsupportedError), Limits(LimitError), Decoding(DecodingError) }
impl ImageError {
""" + method + """
}
fn main() {
    for err in [E::Unsupported(Tag), E::LargeDimensions(42), E::FormatStatic("input"),
                E::IllegalMagicBytes(305), E::IoErrors("source")] {
        match ImageError::from_jpeg(err) {
            ImageError::Unsupported(e) => println!("unsupported.{}", e.0),
            ImageError::Limits(_) => println!("limits"),
            ImageError::Decoding(DecodingError(E::FormatStatic(s))) => println!("format.{s}"),
            ImageError::Decoding(DecodingError(E::IoErrors(s))) => println!("io.{s}"),
            ImageError::Decoding(DecodingError(E::IllegalMagicBytes(n))) => println!("bytes.{n}"),
            _ => panic!(),
        }
    }
}
"""
    (root / "main.rs").write_text(code)
    subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "main.rs"], cwd=root, check=True)
    return subprocess.check_output([root / "main"], text=True).splitlines()


def fixture(rows):
    yield """
priv layer DebugJpeg: BaDebug_Ext_zune_jpeg__errors__UnsupportedSchemes {
    fn render(value: Ext_zune_jpeg__errors__UnsupportedSchemes) -> str {
        assert value is .LosslessHuffman
        "lossless".clone()
    }
}
fn describeJpeg(error: ImageError) -> str {
    match error {
        .Unsupported { field0: e } => {
            assert match e.format { .Exact { field0: .Jpeg } => true, _ => false }
            match e.kind { .GenericFeature { field0: s } => "unsupported.$s", _ => { assert false } }
        },
        .Limits { field0: e } => { assert e.kind is .DimensionError; "limits" },
        .Decoding { field0: e } => {
            assert match e.format { .Exact { field0: .Jpeg } => true, _ => false }
            match e.underlying {
                .Some(.AsExt_zune_jpeg__errors__DecodeErrors { value: data }) => match data {
                    .FormatStatic { field0: s } => "format.$s",
                    .IoErrors { field0: .Generic { field0: s } } => "io.$s",
                    .IllegalMagicBytes { field0: n } => "bytes.$n",
                    _ => { assert false }
                },
                _ => { assert false }
            }
        },
        _ => { assert false }
    }
}
test "preserve JPEG error payloads" {
    provide { DebugJpeg } {
"""
    variants = [".Unsupported { field0: .LosslessHuffman }", ".LargeDimensions { field0: 42 }",
                '.FormatStatic { field0: "input" }', ".IllegalMagicBytes { field0: 305 }",
                '.IoErrors { field0: .Generic { field0: "source" } }']
    for err, row in zip(variants, rows, strict=True):
        yield f'        assert describeJpeg(error__ImageError_from_jpeg(move Ext_zune_jpeg__errors__DecodeErrors{err})) == "{row}"'
    yield "    }\n}"


def check_errors(test, root, port):
    rows = oracle(root)
    report = json.loads((port / "translation.json").read_text())
    target = next(f for f in report["functions"] if f["name"] == "error__ImageError_from_jpeg")
    test.assertIsNone(target["todo"])
    test.assertEqual(target["needs"], ["BaDebug_Ext_zune_jpeg__errors__UnsupportedSchemes"])
    # The conversion is private to the translated file.
    with (port / "port.blood").open("a") as out:
        out.write("\n".join(fixture(rows)))
    run = subprocess.run(
        ["blood", "test", "--engine", "native", "--db", root / "jpeg-errors.db", "port.blood"],
        cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
        capture_output=True, text=True,
    )
    test.assertEqual(run.returncode, 0, run.stderr + run.stdout)
    test.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", run.stdout)
