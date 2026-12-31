"""Preserve the type and contents of a borrowed error through enum dispatch."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, installed


def oracle(root):
    (root / "src").mkdir()
    shutil.copy(Path(__file__).with_name("image_source_oracle.rs"), root / "src/main.rs")
    (root / "Cargo.toml").write_text(f"""
[package]
name = "image-sources"
version = "0.1.0"
edition = "2024"
[dependencies]
image = {{ path = {json.dumps(str(IMAGE))}, default-features = false, features = ["hdr", "pnm"] }}
""")
    run = subprocess.run(["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True)
    if run.returncode:
        raise AssertionError(run.stderr)
    return run.stdout.splitlines()


def top_level(rows):
    # A non-I/O error must ignore even a populated I/O cause slot.
    errors = [
        '.IoError { field0: BaIoError { kind: .BrokenPipe, message: "broken pipe" } }',
        '.IoError { field0: BaIoError { kind: .Other, message: "nested" } }',
        '.Encoding { field0: EncodingError { format: .Unknown, underlying: .Some(.Asstr { value: "encode" }) } }',
        '.Decoding { field0: DecodingError { format: .Unknown, underlying: .Some(.Asstr { value: "decode" }) } }',
        '.Decoding { field0: DecodingError { format: .Unknown, underlying: .None } }',
        '.Parameter { field0: ParameterError { kind: .NoMoreData, underlying: .None } }',
        '.Limits { field0: LimitError { kind: .DimensionError } }',
        '.Unsupported { field0: UnsupportedError { format: .Unknown, kind: .GenericFeature { field0: "sample" } } }',
    ]
    for n, (value, row) in enumerate(zip(errors, rows, strict=True)):
        cause = ".None" if n == 0 else ".Some(.Host { handle: 71u64 })"
        if row == "none":
            pattern = ".None => true"
        elif row == "io TimedOut":
            pattern = ".Some(.Host { handle: h }) => h == 71u64"
        elif row.startswith("text "):
            pattern = ".Some(.Asstr { value: text }) => text == " + json.dumps(row[5:])
        else:
            raise AssertionError(row)
        yield f"""test "image source {n}" {{
    let input: BaIoSource<ImageError> = BaIoSource {{ value: {value}, io_source: {cause} }}
    assert match error__ImageError_source(input) {{ {pattern}, _ => false }}
}}"""


def decoder_cases(rows):
    # The Rust oracle reads invalid headers. Start the generated functions
    # at their actual boundary with the resulting decoder error as input.
    def parse_error(ty, kind):
        return f"Ext_std__num__Parse{ty}Error {{ kind: .{kind} }}"

    hdr = [
        f".UnparsableF32 {{ field0: .Exposure, field1: {parse_error('Float', kind)} }}"
        for kind in ("Invalid", "Empty")
    ] + [
        f".UnparsableU32 {{ field0: .DimensionsHeight, field1: {parse_error('Int', kind)} }}"
        for kind in ("InvalidDigit", "PosOverflow")
    ] + [".TruncatedHeader"]
    pnm = [
        f'.UnparsableValue {{ field0: .Line {{ field0: .Width }}, field1: "{text}", '
        f"field2: {parse_error('Int', kind)} }}"
        for text, kind in (("?", "InvalidDigit"), ("4294967296", "PosOverflow"))
    ] + [".NotNewlineAfterP7Magic { field0: 32u8 }"]
    for n, (value, row) in enumerate(zip(hdr + pnm, rows, strict=True)):
        codec, ty = ("hdr", "DecoderError_2") if n < len(hdr) else ("pnm", "DecoderError_4")
        if row == "none":
            check = ".None => true"
        else:
            category, kind = row.split()
            tag = {"float": "Kind0", "int": "Kind1"}[category]
            pattern = f".{tag} {{ value: e }}" if codec == "hdr" else "e"
            check = f".Some({pattern}) => match e.kind {{ .{kind} => true, _ => false }}"
        yield f"""test "decoder source {n}" {{
    let original: {ty} = {value}
    let decoded = DecodingError {{ format: .Unknown, underlying: .Some(.As{ty} {{ value: move original }}) }}
    let input: BaIoSource<ImageError> = BaIoSource {{
        value: .Decoding {{ field0: move decoded }}, io_source: .None
    }}
    assert match error__ImageError_source(input) {{
        .Some(.As{ty} {{ value: cause }}) =>
            match codecs__{codec}__decoder__DecoderError_source(cause) {{ {check}, _ => false }},
        _ => false
    }}
}}"""


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageErrorSource(unittest.TestCase):
    def test_pinned_sources(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            rows = oracle(root)
            port = root / "port"
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, capture_output=True)
            cases = [*top_level(rows[:8]), *decoder_cases(rows[8:])]
            self.assertEqual(len(cases), 16)
            (port / "source_test.blood").write_text("namespace baport\n" + "\n".join(cases))
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "source.db", "source_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
            )
            self.assertEqual(run.returncode, 0, run.stderr + run.stdout)
            self.assertIn("executed=16 passed=16 failed=0 skipped=0 refused=0", run.stdout)

    def test_reject_unproven_sources(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = root / "lib.rs"
            path.write_text("""
use std::{error::Error, fmt, io, num::ParseIntError};

#[derive(Debug)]
pub struct Custom(ParseIntError);
impl fmt::Display for Custom {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result { out.write_str("custom") }
}
impl Error for Custom {
    fn source(&self) -> Option<&(dyn Error + 'static)> { Some(&self.0) }
}
pub enum Failure { Parse(bool, ParseIntError), Io(io::Error), Local(Custom) }
type Cause<'a> = Option<&'a (dyn Error + 'static)>;
pub fn plain(x: &Failure) -> Cause<'_> {
    match x { Failure::Parse(_, e) => Some(e), _ => None }
}
pub fn guarded(x: &Failure) -> Cause<'_> {
    match x { Failure::Parse(_, e) if e.to_string().is_empty() => Some(e), _ => None }
}
pub fn filtered(x: &Failure) -> Cause<'_> {
    match x { Failure::Parse(true, e) => Some(e), _ => None }
}
pub fn overridden(x: &Failure) -> Cause<'_> {
    match x { Failure::Io(e) => e.source(), Failure::Local(e) => e.source(), _ => None }
}
pub fn mixed(x: &Failure) -> Cause<'_> {
    match x { Failure::Io(e) => e.source(), Failure::Parse(_, e) => Some(e), _ => None }
}
""")
            port = root / "port"
            subprocess.run([*CLI, path, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            reasons = {item["name"]: item["todo"] for item in report["functions"]}
            self.assertIsNone(reasons["plain"])
            for name in ("guarded", "filtered", "overridden", "mixed"):
                self.assertTrue(reasons[name], name)
            subprocess.run(["blood", "check", "--db", root / "negative.db"], check=True, cwd=port)
