"""Cross-check image's QOI adapters against native Rust and qoi 0.4.1."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_pnm_bwbit_forwarding import CLI, IMAGE, TOOLCHAIN, installed

DEC = "codecs__qoi__QoiDecoder_R__"
ENC = "codecs__qoi__QoiEncoder_W__"

NEGATIVES = """
impl<R: Read> QoiDecoder<R> {
    fn window(&mut self, buf: &mut [u8]) -> ImageResult<()> {
        self.decoder.decode_to_buf(&mut buf[1..]).map_err(decoding_error)?;
        Ok(())
    }
}

fn other_input(data: Vec<u8>, width: u32, height: u32) -> ImageResult<Vec<u8>> {
    Ok(qoi::encode_to_vec(data, width, height).map_err(encoding_error)?)
}
"""


def oracle(root):
    (root / "src").mkdir(parents=True)
    shutil.copy(Path(__file__).with_name("qoi_oracle.rs"), root / "src/main.rs")
    (root / "Cargo.toml").write_text(f"""
[package]
name = "qoi-probe"
version = "0.1.0"
edition = "2021"
[workspace]
[dependencies]
image = {{ path = "{IMAGE.as_posix()}", default-features = false, features = ["qoi"] }}
qoi = "=0.4.1"
""")
    shutil.copy(IMAGE / "Cargo.lock", root / "Cargo.lock")
    lines = subprocess.check_output(
        ["cargo", "+" + TOOLCHAIN, "run", "--quiet", "--offline"], cwd=root, text=True,
    ).splitlines()
    return [line.split("|")[1:] for line in lines]


def expect(status):
    if status == "Ok":
        return ".Ok(_) => true, _ => false"
    if status in ("BrokenPipe", "InvalidData"):
        case = f".IoError {{ field0: io }} => io.kind == .{status}"
    elif status == "Unsupported":
        case = """.Unsupported { field0: e } => match e.kind {
            .Color { field0: .L8 } => true, _ => false
        }"""
    else:
        kind = "Encoding" if status == "InvalidImageDimensions" else "Decoding"
        pattern = {
            "InvalidMagic": ".InvalidMagic { magic: 0 }",
            "InvalidImageDimensions": ".InvalidImageDimensions { width: 0, height: 1 }",
            "InvalidPadding": ".InvalidPadding",
            "OutputBufferTooSmall": ".OutputBufferTooSmall { size: 5, required: 6 }",
        }[status]
        case = f""".{kind} {{ field0: e }} =>
            match e.format {{ .Exact {{ field0: .Qoi }} => true, _ => false }}
            && match move e.underlying {{
                .Some(.AsExt_qoi__Error {{ value: {pattern} }}) => true, _ => false
            }}"""
    return f".Err(f) => match move f.value {{ {case}, _ => false }}, _ => false"


def readers(rows):
    # The opaque slot identifies the stream. Replay only the external calls
    # from qoi, keeping both reader advancement and partial destination edits.
    yield """priv struct QoiSource { slot: u64, pos: u64 }
impl BaQoiOpen for QoiSource {
    fn from_stream(move reader: Self) -> std.Result<Ext_qoi__Decoder<Self>, Ext_qoi__Error> {
        assert reader.pos == 0
"""
    for slot, pos, outcome, *_ in rows:
        if pos == "0":
            yield f"        if reader.slot == {slot} {{ return {outcome} }}"
    yield f"""
        let rgba = reader.slot == 1
        let header = Ext_qoi__Header {{
            width: if rgba {{ 1 }} else {{ 2 }}, height: if rgba {{ 2 }} else {{ 1 }},
            channels: if rgba {{ .Rgba }} else {{ .Rgb }}, colorspace: .Srgb
        }}
        reader.pos = {rows[0][1]}
        .Ok(Ext_qoi__Decoder<Self> {{ reader: move reader, header: header, channels: header.channels }})
    }}
}}
impl BaQoiDecode for QoiSource {{
    fn decode_to_buf(mut decoder: Ext_qoi__Decoder<Self>, mut dst: [u8]) -> std.Result<u64, Ext_qoi__Error> {{
"""
    for slot, pos, outcome, raw, end, *_ in rows:
        if pos != "0":
            yield f"""
        if decoder.reader.slot == {slot} {{
            assert decoder.reader.pos == {pos}
            let pixels: Vec<u8> = {raw}
            assert dst.len() == pixels.len()
            for i in 0u64..dst.len() {{
                assert dst[i] == 99
                dst[i] = pixels[i]
            }}
            decoder.reader.pos = {end}
            return {outcome}
        }}"""
    yield """        assert false
        .Err(.UnexpectedBufferEnd)
    }
}"""
    for slot, pos, _, _, end, status, dst in rows:
        yield f"""
test "QOI read {slot} {status}" {{
    let source = QoiSource {{ slot: {slot}, pos: 0 }}
    let opened = try {DEC}new<QoiSource>(move source)"""
        if pos == "0":
            yield f"    assert match move opened {{ {expect(status)} }}\n}}"
            continue
        assertion = expect(status)
        if status == "Ok":
            assertion = """.Ok(v) => v.x == 0 && v.y == 0
                && match v.original_color_type { .None => true, _ => false }
                && match v.orientation { .None => true, _ => false }
                && match v.delay { .None => true, _ => false }, _ => false"""
        yield f"""
    match move opened {{
        .Err(_) => {{ assert false }}
        .Ok(d) => {{
            let dst: Vec<u8> = {[99] * len(json.loads(dst))}
            let result = try {DEC}read_image<QoiSource>(mut d, mut dst[..])
            assert match move result {{ {assertion} }}
            let expected: Vec<u8> = {dst}
            for i in 0u64..dst.len() {{ assert dst[i] == expected[i] }}
            assert d.decoder.reader.pos == {end}
        }}
    }}
}}"""


def writers(primitive, rows):
    rgb, encoded_rgb, rgba, encoded_rgba = primitive
    yield f"""
priv layer QoiBytes: BaQoiEncode {{
    fn encode_to_vec(data: [u8], width: u32, height: u32) -> std.Result<Vec<u8>, Ext_qoi__Error> {{
        if width == 0 {{
            assert height == 1 && data.len() == 0
            return .Err(.InvalidImageDimensions {{ width: width, height: height }})
        }}
        assert width * height == 2
        let pixels: Vec<u8> = if width == 2 {{ {rgb} }} else {{ {rgba} }}
        assert data.len() == pixels.len()
        for i in 0u64..data.len() {{ assert data[i] == pixels[i] }}
        if width == 2 {{ return .Ok({encoded_rgb}) }}
        .Ok({encoded_rgba})
    }}
}}
priv struct QoiSink {{ mode: u8, expected: Vec<u8>, wrote: bool }}
impl BaTrait_std_io_Write for QoiSink {{
    fn write(mut arg0: Self, arg1: [u8]) -> std.Result<u64, BaIoError> {{
        assert !arg0.wrote && arg1.len() > 0
        if arg0.mode == 1 {{ return .Err(BaIoError {{ kind: .BrokenPipe, message: "broken pipe" }}) }}
        assert arg1.len() == arg0.expected.len()
        for i in 0u64..arg1.len() {{ assert arg1[i] == arg0.expected[i] }}
        arg0.wrote = true
        .Ok(arg1.len())
    }}
    fn flush(mut arg0: Self) -> std.Result<(), BaIoError> {{
        assert arg0.wrote
        arg0.wrote = false
        if arg0.mode == 2 {{ return .Err(BaIoError {{ kind: .InvalidData, message: "invalid data" }}) }}
        .Ok(())
    }}
}}"""
    for mode, w, h, color, data, status, out, flush in rows:
        assert int(flush) == (status in ("Ok", "InvalidData"))
        yield f"""
test "QOI write {color} {status}" {{
    let sink = QoiSink {{ mode: {mode}, expected: {out}, wrote: false }}
    let encoder = {ENC}new<QoiSink>(move sink)
    let data: Vec<u8> = {data}
    provide {{ QoiBytes }} {{
        let result = try {ENC}write_image<QoiSink>(move encoder, data[..], {w}, {h}, .{color})
        assert match move result {{ {expect(status)} }}
    }}
}}"""


def cases(rows):
    yield "namespace baport"
    yield from readers(rows[1:6])
    yield from writers(rows[0], rows[6:])


@unittest.skipUnless(installed(), "requires pinned image, rustc and native Blood")
class QoiOperations(unittest.TestCase):
    def test_unverified_dependency(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "fake/src").mkdir(parents=True)
            (root / "Cargo.toml").write_text("""
[package]
name = "probe"
version = "0.1.0"
edition = "2021"
[workspace]
[dependencies]
qoi = { path = "fake" }
""")
            (root / "fake/Cargo.toml").write_text("""
[package]
name = "qoi"
version = "0.4.1"
edition = "2021"
""")
            (root / "fake/src/lib.rs").write_text("""
pub enum Error { UnexpectedBufferEnd }
pub fn encode_to_vec(data: &[u8], width: u32, height: u32) -> Result<Vec<u8>, Error> {
    Ok(vec![std::process::id() as u8])
}
""")
            (root / "src/lib.rs").write_text("""
pub fn encode(data: &[u8], width: u32, height: u32) -> Result<Vec<u8>, u32> {
    Ok(qoi::encode_to_vec(data, width, height).map_err(|_| 7u32)?)
}
""")
            port = root / "port"
            subprocess.run([*CLI, root / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            self.assertTrue(next(f["todo"] for f in report["functions"] if f["name"] == "encode"))
            self.assertNotIn("BaQoiEncode", (port / "port.blood").read_text())

    def test_adapter(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = oracle(root / "oracle")
            self.assertEqual(len(rows), 12)
            source = root / "image"
            for folder in ("src", "benches", "examples"):
                shutil.copytree(IMAGE / folder, source / folder)
            for name in ("Cargo.toml", "Cargo.lock", "README.md", "LICENSE-APACHE", "LICENSE-MIT"):
                if (IMAGE / name).is_file():
                    shutil.copy(IMAGE / name, source / name)
            manifest = source / "Cargo.toml"
            manifest.write_text(manifest.read_text().replace(
                'default = ["rayon", "default-formats"]', 'default = ["qoi"]'
            ))
            with (source / "src/codecs/qoi.rs").open("a") as out:
                out.write(NEGATIVES)
            port = root / "port"
            subprocess.run([*CLI, source / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            funcs = {item["name"]: item for item in report["functions"]}
            for name in [DEC + "new", DEC + "read_image", ENC + "write_image"]:
                self.assertIsNone(funcs[name]["todo"], name)
            for name in [DEC + "window", "other_input"]:
                self.assertTrue(funcs[name]["todo"], name)
            (port / "qoi_test.blood").write_text("\n".join(cases(rows)))
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db", "qoi_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                capture_output=True, text=True,
            )
            output = run.stdout + run.stderr
            self.assertEqual(run.returncode, 0, output[:4000])
            self.assertIn("executed=11 passed=11 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
