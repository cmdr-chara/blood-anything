"""Compare JPEG state, metadata, dispatch and errors with the pinned Rust encoder."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_pnm_bwbit_forwarding import CLI, IMAGE, TOOLCHAIN, installed

PREFIX = "codecs__jpeg__encoder__JpegEncoder_W__"


def oracle(root):
    (root / "src").mkdir(parents=True)
    shutil.copy(Path(__file__).with_name("jpeg_encoder_oracle.rs"), root / "src/main.rs")
    (root / "Cargo.toml").write_text(f"""
[package]
name = "jpeg-test"
version = "0.1.0"
edition = "2021"
[workspace]
[dependencies]
image = {{ path = "{IMAGE.as_posix()}", default-features = false, features = ["jpeg"] }}
""")
    shutil.copy(IMAGE / "Cargo.lock", root / "Cargo.lock")
    return subprocess.check_output(
        ["cargo", "+" + TOOLCHAIN, "run", "--quiet", "--offline"], cwd=root, text=True,
    ).splitlines()


def tables(row):
    number, *data = map(int, row)
    table = f"encoder.encoder.huffman_tables[{number % 16}].{number // 16}"
    lengths, symbols = data[:16], data[16:]
    assert sum(lengths) == len(symbols)
    # The JPEG code space is left-aligned. Each symbol occupies a block
    # of 2**(16-width) leaves. Unused symbols keep the zero pair.
    leaves = 0
    values = iter(symbols)
    size = [0] * 256
    code = [0] * 256
    for width, count in enumerate(lengths, 1):
        for _ in range(count):
            sym = next(values)
            size[sym] = width
            code[sym] = leaves >> (16 - width)
            leaves += 1 << (16 - width)
    return f"""
    {{
        let lengths: Vec<u8> = {lengths}
        let symbols: Vec<u8> = {symbols}
        let sizes: Vec<u8> = {size}
        let codes: Vec<u16> = {code}
        for i in 0u64..16u64 {{ assert {table}.length[i] == lengths[i] }}
        assert {table}.values.len() == symbols.len()
        for i in 0u64..symbols.len() {{ assert {table}.values[i] == symbols[i] }}
        for i in 0u64..256u64 {{
            assert {table}.lookup_table[i].0 == sizes[i]
            assert {table}.lookup_table[i].1 == codes[i]
        }}
    }}"""


def writes(rows):
    # Only the dependency call is supplied by the test. The generated wrapper
    # decides if it runs, how to narrow the dimensions and how to wrap errors.
    yield """
priv struct JpegSink { w: u16, h: u16, n: u64, rgb: bool, fail: bool, allowed: bool }
impl BaJpegEncode for JpegSink {
    fn encode(move encoder: Ext_jpeg_encoder__Encoder<Self>, data: [u8],
              width: u16, height: u16, color: Ext_jpeg_encoder__ColorType)
        -> std.Result<(), Ext_jpeg_encoder__EncodingError> {
        assert encoder.quality == 75
        let sink = move encoder.writer.w
        assert sink.allowed && sink.w == width && sink.h == height
        assert match color { .Luma => !sink.rgb, .Rgb => sink.rgb, _ => false }
        assert data.len() == sink.n
        for i in 0u64..data.len() { assert data[i] == 47 }
        if sink.fail {
            return .Err(.IoError { field0: BaIoError { kind: .BrokenPipe, message: "pipe" } })
        }
        .Ok(())
    }
}"""
    for _, w, h, color, size, fail, called, status in rows:
        hint = "match e.format { .Exact { field0: .Jpeg } => true, _ => false }"
        if status == "ok":
            expected = ".Ok(_) => true, _ => false"
        else:
            if status == "color":
                error = f""".Unsupported {{ field0: e }} => {hint}
                    && match e.kind {{ .Color {{ field0: .{color} }} => true, _ => false }}"""
            else:
                if status == "size":
                    source = f".AsEncoderError {{ value: .InvalidSize {{ field0: {w}, field1: {h} }} }}"
                else:
                    assert status == "writer"
                    source = ".AsExt_jpeg_encoder__EncodingError { value: .IoError { field0: io } }"
                check = "io.kind == .BrokenPipe" if status == "writer" else "true"
                error = f""".Encoding {{ field0: e }} => {hint}
                    && match move e.underlying {{ .Some({source}) => {check}, _ => false }}"""
            expected = f".Err(f) => match move f.value {{ {error}, _ => false }}, _ => false"
        yield f"""
test "JPEG write {w} by {h} {color} {status}" {{
    let sink = JpegSink {{ w: {int(w) % 65536}, h: {int(h) % 65536}, n: {size},
                          rgb: {str(color == "Rgb8").lower()}, fail: {fail}, allowed: {called} }}
    let encoder = {PREFIX}new<JpegSink>(move sink)
    let data = Vec.filled<u8>({size}u64, 47)
    let result = try {PREFIX}write_image<JpegSink>(move encoder, data[..], {w}, {h}, .{color})
    assert match move result {{ {expected} }}
}}"""


def cases(rows):
    yield "namespace baport"
    yield from writes([r.split() for r in rows if r.startswith("write ")])
    group = []
    for line in rows + ["image"]:
        if line.startswith("write "):
            continue
        key, *row = line.split()
        if key == "image":
            if group:
                yield case(*group)
            group = [row, []]
        else:
            group[1].append((key, row))


def case(info, entries):
    q, icc, exif, icc_ok, exif_ok = info
    start = "new<u8>(77u8)" if q == "75" else f"new_with_quality<u8>(77u8, {q}u8)"
    sampling, = (int(row[0]) for key, row in entries if key == "sampling")
    assert sampling in (17, 34)
    factor = "F_1_1" if sampling == 17 else "F_2_2"
    segments = [list(map(int, row)) for key, row in entries if key == "segment"]
    checks = [tables(row) for key, row in entries if key == "table"]
    assert len(checks) == (4 if q == "75" else 0)
    offset = 0
    for index, (tag, length, *prefix) in enumerate(segments):
        blob = f"encoder.encoder.app_segments[{index}]"
        expected = f"((i - 14u64 + {offset}u64) % 251u64).to_u8()" if tag == 2 else "23u8"
        checks.append(f"""
    {{
        assert {blob}.0 == {tag}u8
        assert {blob}.1.len() == {length}u64
        let header: Vec<u8> = {prefix}
        for i in 0u64..header.len() {{ assert {blob}.1[i] == header[i] }}
        for i in header.len()..{length}u64 {{ assert {blob}.1[i] == {expected} }}
    }}""")
        if tag == 2:
            offset += length - len(prefix)
    return f"""
test "JPEG quality {q}, ICC {icc}, Exif {exif}" {{
    let encoder = {PREFIX}{start}
    assert encoder.encoder.quality == {q}u8
    assert match encoder.encoder.sampling_factor {{ .{factor} => true, _ => false }}
    assert encoder.encoder.writer.w == 77 && encoder.encoder.writer.free_bits == 64
    assert encoder.encoder.writer.bit_buffer == 0 && encoder.encoder.app_segments.len() == 0
    let profile = Vec.filled<u8>({icc}u64, 0)
    if {icc_ok} {{
        for i in 0u64..profile.len() {{ profile[i] = (i % 251u64).to_u8() }}
    }}
    let a = try {PREFIX}set_icc_profile<u8>(mut encoder, move profile)
    assert (a is .Ok(_)) == {icc_ok}
    let exif = Vec.filled<u8>({exif}u64, 23)
    let b = try {PREFIX}set_exif_metadata<u8>(mut encoder, move exif)
    assert (b is .Ok(_)) == {exif_ok}
    assert encoder.encoder.app_segments.len() == {len(segments)}u64
    {"".join(checks)}
}}"""


@unittest.skipUnless(installed(), "requires pinned image, rustc and native Blood")
class JpegEncoder(unittest.TestCase):
    def test_quality_and_segments(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = oracle(root / "oracle")
            self.assertEqual(sum(r.startswith("image ") for r in rows), 6)
            self.assertEqual(sum(r.startswith("write ") for r in rows), 8)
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
            port = root / "port"
            subprocess.run([*CLI, manifest, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            funcs = {f["name"]: f for f in report["functions"]}
            for name in ("new", "new_with_quality", "set_icc_profile", "set_exif_metadata",
                         "encode", "write_image"):
                self.assertIsNone(funcs[PREFIX + name]["todo"], name)
            (port / "jpeg_test.blood").write_text("\n".join(cases(rows)))
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db", "jpeg_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                capture_output=True, text=True,
            )
            output = run.stdout + run.stderr
            self.assertEqual(run.returncode, 0, output[:4000])
            self.assertIn("executed=14 passed=14 failed=0 skipped=0 refused=0", output)

    def test_replaced_encoder_stays_unverified(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "other/src").mkdir(parents=True)
            (root / "Cargo.toml").write_text("""
[package]
name = "replacement"
version = "0.1.0"
edition = "2021"
[workspace]
[dependencies]
jpeg-encoder = { path = "other" }
""")
            (root / "other/Cargo.toml").write_text("""
[package]
name = "jpeg-encoder"
version = "0.7.1"
edition = "2021"
""")
            (root / "other/src/lib.rs").write_text("""
#[derive(Clone, Copy)]
pub enum ColorType { Rgb }
pub struct Encoder<W>(W, u8);
impl<W> Encoder<W> {
    pub fn new(w: W, q: u8) -> Self { Self(w, q ^ std::process::id() as u8) }
    pub fn encode(self, _: &[u8], _: u16, _: u16, _: ColorType) -> Result<(), u8> {
        Err(std::process::id() as u8)
    }
    pub fn add_icc_profile(&mut self, _: &[u8]) -> Result<(), u8> {
        self.1 = std::process::id() as u8;
        Ok(())
    }
}
""")
            (root / "src/lib.rs").write_text("""
use jpeg_encoder::{Encoder, ColorType};
pub struct Wrapper<W>(Encoder<W>);
pub fn write<W>(e: Wrapper<W>, data: &[u8], w: u16, h: u16) -> Result<(), u8> {
    let run = |c: ColorType| { e.0.encode(data, w, h, c).map_err(|_| 1) };
    let c = ColorType::Rgb;
    run(c)
}
pub fn make<W>(w: W, q: u8) -> Encoder<W> { Encoder::new(w, q) }
pub fn add<W>(e: &mut Encoder<W>, v: Vec<u8>) -> Result<(), u8> {
    e.add_icc_profile(&v).map_err(|_| 1)
}
""")
            port = root / "port"
            subprocess.run([*CLI, root / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual({f["name"] for f in report["functions"] if f["todo"]}, {"make", "add", "write"})
            self.assertNotIn("bajpeg", (port / "port.blood").read_text().lower())


if __name__ == "__main__":
    unittest.main()
