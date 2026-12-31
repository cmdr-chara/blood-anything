"""Compare the PNM encoder's checked-header path with Rust's public encoder."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_pnm_write_image import IMAGE, rust_array
from test_typed import CLI, TOOLCHAIN, installed


# Pass samples at their native width so encode's alignment conversion is a no-op.
CASES = [
    ("dynamic", "L8", 3, [0, 7, 255]),
    ("dynamic", "L16", 3, [0, 257, 65535]),
    ("dynamic", "Rgba8", 1, [1, 2, 3, 4]),
    ("arbitrary", "Rgb8", 1, [10, 20, 30]),
    ("ascii", "L8", 3, [0, 42, 255]),
    ("pbm", "L1", 5, [0, 1, 1, 1, 0]),
    ("chosen", "L8", 2, [0, 3]),
    ("chosen", "L8", 2, [3, 4]),  # sample out of range
    ("chosen", "L8", 3, [1, 2, 3]),  # wrong dimensions
    ("chosen", "Rgb8", 2, [0] * 6),  # incompatible color
    ("dynamic", "L8", 2, [0]),  # short buffer
    ("ascii", "Rgb8", 1, [0] * 3),  # unsupported subtype
]

STRATEGIES = {
    "dynamic": ("", ".Dynamic"),
    "arbitrary": (
        ".with_subtype(PnmSubtype::ArbitraryMap)",
        ".Subtype { field0: .ArbitraryMap }",
    ),
    "ascii": (
        ".with_subtype(PnmSubtype::Graymap(SampleEncoding::Ascii))",
        ".Subtype { field0: .Graymap { field0: .Ascii } }",
    ),
    "pbm": (
        ".with_subtype(PnmSubtype::Bitmap(SampleEncoding::Binary))",
        ".Subtype { field0: .Bitmap { field0: .Binary } }",
    ),
    "chosen": (
        ".with_header(GraymapHeader { encoding: SampleEncoding::Binary, height: 1, width: 2, maxwhite: 3 }.into())",
        ".Chosen { field0: PnmHeader { decoded: .Graymap { field0: GraymapHeader { "
        "encoding: .Binary, height: 1, width: 2, maxwhite: 3 } }, encoded: .None } }",
    ),
}


def rust_main():
    body = ["""
use image::codecs::pnm::{GraymapHeader, PnmEncoder, PnmSubtype, SampleEncoding};
use image::{ExtendedColorType, ImageError};
fn main() {
"""]
    for mode, color, width, values in CASES:
        samples = rust_array(values, "u16" if color == "L16" else "u8")
        body.append(f"""
    let mut bytes = Vec::new();
    let result = PnmEncoder::new(&mut bytes){STRATEGIES[mode][0]}
        .encode(&{samples}[..], {width}, 1, ExtendedColorType::{color});
    let status = match result {{
        Ok(()) => 0,
        Err(ImageError::Parameter(_)) => 1,
        Err(ImageError::Unsupported(_)) => 2,
        Err(other) => panic!("{{other:?}}"),
    }};
    println!("{{status}}|{{bytes:?}}");
""")
    return "".join(body) + "}\n"


BLOOD_PREAMBLE = r"""
@derive(Copy)
priv struct HeaderSink { data: [u8; 128], len: u64 }
impl BaTrait_std_io_Write for HeaderSink {
    fn flush(mut arg0: Self) -> std.Result<(), BaIoError> { .Ok(()) }
    fn write(mut arg0: Self, arg1: [u8]) -> std.Result<u64, BaIoError> {
        for byte in arg1 {
            arg0.data[arg0.len] = byte
            arg0.len = arg0.len + 1
        }
        .Ok(arg1.len())
    }
}
layer Reserve: BaVecReserve_u8 {
    fn exact(mut source: Vec<u8>, size: u64, align: u64, additional: u64) -> std.Result<(), Ext_std__collections__TryReserveError> {
        assert source.len() == 0 && size == 1 && align == 1
        let items = std.buf.filled<u8>(additional, 0u8)
        items.truncate(0)
        source = std.Vec<u8> { items: items }
        .Ok(())
    }
}
"""


def blood_case(index, case, row):
    mode, color, width, values = case
    status, data = row.split("|")
    kind = "U16" if color == "L16" else "U8"
    return f'''
test "checked header {mode} {index}" {{
    let log = HeaderSink {{ data: [0u8; 128], len: 0 }}
    let encoder = PnmEncoder<HeaderSink> {{ writer: log, header: {STRATEGIES[mode][1]} }}
    let samples: FlatSamples = .{kind} {{ field0: {values} }}
    provide {{ Reserve }} {{
        let result = try codecs__pnm__encoder__PnmEncoder_W__encode_impl<HeaderSink>(
            mut encoder, samples, {width}u32, 1u32, .{color})
        let status = match move result {{
            .Ok(_) => 0u64,
            .Err(e) => match move e.value {{
                .Parameter {{ field0: _ }} => 1u64,
                .Unsupported {{ field0: _ }} => 2u64,
                _ => 99u64
            }}
        }}
        assert status == {status}u64
    }}
    let expected: Vec<u8> = {data}
    assert encoder.writer.len == expected.len()
    for i in 0u64..expected.len() {{ assert encoder.writer.data[i] == expected[i] }}
}}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class PnmCheckedHeaders(unittest.TestCase):
    @unittest.skipUnless(IMAGE.exists(), "requires the pinned image checkout")
    def test_checked_header_path_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname = "pnm-check"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n'
                f'[dependencies]\nimage = {{ path = "{IMAGE.resolve()}", default-features = false, features = ["pnm"] }}\n'
            )
            (root / "src/main.rs").write_text(rust_main())
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root, capture_output=True, text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr[-3000:])
            rows = oracle.stdout.splitlines()
            self.assertEqual(len(rows), len(CASES))
            self.assertEqual({row.split("|")[0] for row in rows}, {"0", "1", "2"})
            port = root / "port"
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, capture_output=True, text=True)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("encode_impl", "write_with_header", "write_dynamic_header", "write_subtyped_header"):
                self.assertIsNone(todos[f"codecs__pnm__encoder__PnmEncoder_W__{name}"])
            self.assertIsNone(todos["codecs__pnm__encoder__CheckedHeaderColor__a__check_sample_values"])
            lines = ["namespace baport", BLOOD_PREAMBLE]
            lines.extend(blood_case(i, case, row) for i, (case, row) in enumerate(zip(CASES, rows)))
            (port / "pnm_checked_test.blood").write_text("\n".join(lines))
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db"],
                cwd=port, capture_output=True, text=True, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            )
            output = result.stdout + result.stderr
            self.assertEqual(result.returncode, 0, output[:3000])
            self.assertIn(f"executed={len(CASES)} passed={len(CASES)} failed=0 skipped=0 refused=0", output)

    def test_only_direct_fields_and_immutable_inputs(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "probe.rs"
            source.write_text(r'''
use std::io::{self, Write};

pub struct Sink<W> { output: W }
fn emit(output: &mut dyn Write, n: u8) -> io::Result<()> {
    output.write_all(&[n])
}
pub fn direct<W: Write>(sink: &mut Sink<W>, n: u8) -> io::Result<()> {
    emit(&mut sink.output, n)
}
pub fn effects<W: Write>(sink: &mut Sink<W>, n: &mut u8) -> io::Result<()> {
    emit(&mut sink.output, { *n += 1; *n })
}
pub fn nested<W: Write>(sink: &mut Sink<Sink<W>>, n: u8) -> io::Result<()> {
    emit(&mut sink.output.output, n)
}
pub struct Access<W> { inner: Sink<W>, used: u32 }
impl<W> std::ops::Deref for Access<W> {
    type Target = Sink<W>;
    fn deref(&self) -> &Self::Target { &self.inner }
}
impl<W> std::ops::DerefMut for Access<W> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.used += 1;
        &mut self.inner
    }
}
pub fn adjusted<W: Write>(sink: &mut Access<W>, n: u8) -> io::Result<()> {
    emit(&mut sink.output, n)
}

pub struct Meta<'a> { name: &'a str }
#[derive(Clone, Copy)]
pub enum Bytes<'a> { Data(&'a [u8]) }
pub struct Record<'a> { meta: Meta<'a>, payload: Bytes<'a> }
pub fn pack<'a>(meta: Meta<'a>, payload: Bytes<'a>) -> Result<Record<'a>, u8> {
    Ok(Record { meta, payload })
}
pub fn changed<'a>(mut meta: Meta<'a>, payload: Bytes<'a>) -> Result<Record<'a>, u8> {
    meta.name = "updated";
    Ok(Record { meta, payload })
}
pub struct Slot<'a> { meta: Meta<'a>, payload: &'a mut [u8] }
pub fn exclusive<'a>(meta: Meta<'a>, payload: &'a mut [u8]) -> Result<Slot<'a>, u8> {
    Ok(Slot { meta, payload })
}
pub struct Observer<'a> { meta: Meta<'a>, payload: &'a std::cell::Cell<u8> }
pub fn shared_cell<'a>(meta: Meta<'a>, payload: &'a std::cell::Cell<u8>) -> Result<Observer<'a>, u8> {
    Ok(Observer { meta, payload })
}
''')
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True, text=True)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("direct", "pack"):
                self.assertIsNone(todos[name], name)
            for name in ("effects", "nested", "adjusted", "changed", "exclusive", "shared_cell"):
                self.assertIsNotNone(todos[name], name)
            check = subprocess.run(
                ["blood", "check", "--all-errors", "--db", root / "check"],
                cwd=port, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
