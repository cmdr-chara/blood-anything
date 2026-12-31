"""Compare repeated metadata reads, decoder retries and buffered state with image."""
from pathlib import Path
import os
import re
import subprocess
import tempfile
import unittest

from test_image_enum_dispatch import META, provider
from test_image_resize_dimensions import CLI, IMAGE, TOOLCHAIN, installed


PREFIX = "io__image_reader_type__DecodedImageMetadata__lt__"
FIELDS = tuple(name.split("_")[0] for name in META)
HINTS = ("InHeader", "PerImage", "Unsupported", "None")
BLOCKS = ("empty", "data", "io", "unsupported")
READS = 3


def cases():
    # Rotate the four hints independently of the block contents. Every accessor
    # sees every pair, with distinct adjacent fields to catch crossed projections.
    for index in range(len(HINTS) * len(BLOCKS)):
        block, hint = divmod(index, len(HINTS))
        yield index, [(field, HINTS[(hint + n) % len(HINTS)], BLOCKS[(block + n) % len(BLOCKS)])
                      for n, field in enumerate(FIELDS)]


def oracle(root):
    source = (IMAGE / "src/io/image_reader_type.rs").read_text()
    buffers = source[source.index("struct MetadataBuffers {"):source.index("impl MetadataBlock {")]
    methods = [re.search(rf"    (?:pub )?fn {name}\b.*?\n    }}", source, re.S)[0]
               for name in ("get", "access_block_with", *META)]
    code = """
type ImageResult<T> = Result<T, ImageError>;
type ImageFormatHint = String;
enum ImageError { IoError(u32), Parameter(ParameterError), Unsupported(UnsupportedError) }
enum ParameterErrorKind { FailedAlready }
struct ParameterError(ParameterErrorKind);
impl ParameterError {
    fn from_kind(kind: ParameterErrorKind) -> Self { Self(kind) }
}
enum UnsupportedErrorKind { GenericFeature(String) }
struct UnsupportedError { format: ImageFormatHint, kind: UnsupportedErrorKind }
impl UnsupportedError {
    fn format_hint(&self) -> ImageFormatHint { self.format.clone() }
    fn from_format_and_kind(format: ImageFormatHint, kind: UnsupportedErrorKind) -> Self {
        Self { format, kind }
    }
}
#[derive(Clone)]
enum DecodedMetadataHint { InHeader, PerImage, Unsupported, None }
#[derive(Clone)]
struct FormatAttributes {
    icc: DecodedMetadataHint, exif: DecodedMetadataHint,
    xmp: DecodedMetadataHint, iptc: DecodedMetadataHint,
}
""" + buffers + """
impl MetadataBlock {
""" + methods[0] + """
}
struct DecodedImageMetadata<'a> {
    inner: &'a mut (dyn ImageDecoder + 'a),
    metadata_buffers: &'a mut MetadataBuffers,
}
impl<'a> DecodedImageMetadata<'a> {
""" + "\n".join(methods[1:]) + """
}
trait ImageDecoder {
    fn format_attributes(&self) -> FormatAttributes;
""" + "".join(f"    fn {name}(&mut self) -> ImageResult<Option<Vec<u8>>>;\n" for name in META) + """
}
struct Probe { n: u32, calls: u32, hints: FormatAttributes }
impl ImageDecoder for Probe {
    fn format_attributes(&self) -> FormatAttributes { self.hints.clone() }
"""
    for n, method in enumerate(META, 3):
        code += f"""
    fn {method}(&mut self) -> ImageResult<Option<Vec<u8>>> {{
        self.calls += 1;
        self.n += {n};
        if self.n % 3 == 0 {{ Err(ImageError::IoError(self.n)) }}
        else {{ Ok(Some(vec![self.n as u8, {n}])) }}
    }}
"""
    code += """
}
fn initial(kind: &str, tag: u32) -> MetadataBlock {
    match kind {
        "empty" => MetadataBlock::None,
        "data" => MetadataBlock::Ok(vec![91, tag as u8]),
        "io" => MetadataBlock::Err(ImageError::IoError(tag)),
        "unsupported" => MetadataBlock::Err(ImageError::Unsupported(UnsupportedError {
            format: tag.to_string(), kind: UnsupportedErrorKind::GenericFeature("original".into()),
        })),
        _ => unreachable!(),
    }
}
fn error(e: &ImageError) -> String {
    match e {
        ImageError::IoError(n) => format!("io.{n}"),
        ImageError::Parameter(ParameterError(ParameterErrorKind::FailedAlready)) => "failed".into(),
        ImageError::Unsupported(e) => {
            let UnsupportedErrorKind::GenericFeature(kind) = &e.kind;
            format!("{}.{kind}", e.format)
        }
    }
}
fn block(b: &MetadataBlock) -> String {
    match b {
        MetadataBlock::None => "empty".into(),
        MetadataBlock::Ok(v) => format!("{}.{}", v[0], v[1]),
        MetadataBlock::Err(e) => error(e),
        MetadataBlock::ErrorTaken => "taken".into(),
        MetadataBlock::Unsupported(h) => format!("saved.{h}"),
    }
}
fn report(result: ImageResult<Option<Vec<u8>>>, p: &Probe, b: &MetadataBuffers) {
    let value = match result {
        Ok(None) => "empty".into(),
        Ok(Some(v)) => format!("{}.{}", v[0], v[1]),
        Err(e) => error(&e),
    };
    println!("{value} {} {} {} {} {} {} {}", p.n, p.calls,
             block(&b.icc), block(&b.exif), block(&b.xmp), block(&b.iptc), b.first_meta_retrieved);
}
fn main() {
    use DecodedMetadataHint::*;
"""
    for start, specs in cases():
        hints = ", ".join(f"{field}: {hint}" for field, hint, _ in specs)
        blocks = ", ".join(f'{field}: initial("{kind}", {tag})'
                           for tag, (field, _, kind) in enumerate(specs, 41))
        code += f"""
    let mut p = Probe {{ n: {start}, calls: 0, hints: FormatAttributes {{ {hints} }} }};
    let mut b = MetadataBuffers {{ {blocks}, first_meta_retrieved: {str(start % 2 == 0).lower()} }};
    for _ in 0..{READS} {{
"""
        for method in META:
            code += f"""
        let result = DecodedImageMetadata {{ inner: &mut p, metadata_buffers: &mut b }}.{method}();
        report(result, &p, &b);
"""
        code += "    }\n"
    (root / "main.rs").write_text(code + "}\n")
    subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "main.rs"], cwd=root, check=True)
    return subprocess.check_output([root / "main"], text=True).splitlines()


def fixture(rows):
    yield """namespace baport
fn failure(n: u32) -> ImageError {
    .IoError { field0: BaIoError { kind: .Other, message: "$n" } }
}

fn initial(kind: str, tag: u32) -> MetadataBlock {
    if kind == "empty" { return .None }
    if kind == "data" { return .Ok { field0: move [91u8, tag.to_u8()] } }
    if kind == "io" { return .Err { field0: move failure(tag) } }
    .Err { field0: .Unsupported { field0: UnsupportedError {
        format: .Name { field0: "$tag" }, kind: .GenericFeature { field0: "original" }
    } } }
}

fn payload(v: Vec<u8>) -> str {
    assert v.len() == 2
    let x = v[0]
    let y = v[1]
    "$x.$y"
}

fn describe_error(e: ImageError) -> str {
    match e {
        .IoError { field0: v } => {
            let msg = v.message
            "io.$msg"
        },
        .Parameter { field0: p } => {
            assert p.kind is .FailedAlready
            assert p.underlying is .None
            "failed"
        },
        .Unsupported { field0: u } => match u.format {
            .Name { field0: h } => match u.kind {
                .GenericFeature { field0: k } => "$h.$k", _ => { assert false }
            },
            _ => { assert false }
        },
        _ => { assert false }
    }
}

fn describe_block(b: MetadataBlock) -> str {
    match b {
        .None => "empty",
        .Ok { field0: v } => payload(v),
        .Err { field0: e } => describe_error(e),
        .ErrorTaken => "taken",
        .Unsupported { field0: h } => match h {
            .Name { field0: name } => "saved.$name", _ => { assert false }
        }
    }
}

fn describe_result(r: std.Result<Option<Vec<u8>>, BaError0>) -> str {
    match r {
        .Ok(.None) => "empty",
        .Ok(.Some(v)) => payload(v),
        .Err(e) => describe_error(e.value)
    }
}"""
    # Keep the existing decoder's distinct per-method increments and failures.
    for part in provider("Probe"):
        part = part.replace("n: u32", "n: u32, calls: u32, hints: FormatAttributes")
        for field in FIELDS:
            part = part.replace(f"{field}: .None", f"{field}: p.hints.{field}.clone()")
        yield part.replace("p.n +=", "p.calls += 1\n        p.n +=")

    rows = iter(rows)
    for start, specs in cases():
        hints = ", ".join(f"{field}: .{hint}" for field, hint, _ in specs)
        blocks = ", ".join(f'{field}: move initial("{kind}", {tag})'
                           for tag, (field, _, kind) in enumerate(specs, 41))
        yield f"""
test "metadata {start}" {{
    let p = Probe {{ n: {start}, calls: 0, hints: FormatAttributes {{
        supports_animation: false, supports_sequence: false, {hints} }} }}
    let b = MetadataBuffers {{ {blocks}, first_meta_retrieved: {str(start % 2 == 0).lower()} }}
"""
        if start == 0:
            yield f"""
    let records = [DecodedImageAttributes {{ x: 7, y: 29, delay: .None,
        orientation: .None, original_color_type: .None }}]
    let r = BaReborrow_Ext_io__image_reader_type__DecodedImageMetadata_attributes {{
        attributes: records[..] }}
    let attributes = {PREFIX}attributes(r)
    assert attributes.len() == 1 && attributes[0].x == 7 && attributes[0].y == 29
"""
        for step in range(READS):
            for method in META:
                value, n, calls, *states, first = next(rows).split()
                name = f"result_{step}_{method}"
                yield f"    let {name} = try {PREFIX}{method}<Probe>(mut b, mut p)"
                yield f'    assert describe_result({name}) == "{value}"'
                yield f"    assert p.n == {n} && p.calls == {calls}"
                for field, state in zip(FIELDS, states, strict=True):
                    yield f'    assert describe_block(b.{field}) == "{state}"'
                yield f"    assert b.first_meta_retrieved == {first}"
        yield "}"


@unittest.skipUnless(installed(), "requires pinned image and native Blood")
class MetadataBlocks(unittest.TestCase):
    def test_metadata(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            port = root / "port"
            rows = oracle(root)
            count = len(HINTS) * len(BLOCKS)
            self.assertEqual(len(rows), count * len(META) * READS)
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            (port / "metadata_test.blood").write_text("\n".join(fixture(rows)))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            output = subprocess.check_output(["blood", "test", "--engine", "native", "--db",
                                              root / "native.db"], cwd=port, env=env, text=True)
            self.assertIn(f"executed={count} passed={count} failed=0 skipped=0 refused=0", output)
