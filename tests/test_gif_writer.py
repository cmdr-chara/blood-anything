"""Compare lazy encoder state and frame metadata with image::GifEncoder."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_pnm_bwbit_forwarding import CLI, IMAGE, TOOLCHAIN, installed

PREFIX = "codecs__gif__GifEncoder_W__"
METHODS = ("set_repeat", "encode_gif", "convert_frame", "encode_frame", "encode_frames",
           "try_encode_frames", "encode", "write_image")


def oracle(root):
    (root / "src").mkdir(parents=True)
    shutil.copy(Path(__file__).with_name("gif_writer_oracle.rs"), root / "src/main.rs")
    (root / "Cargo.toml").write_text(f"""
[package]
name = "gif-writer-probe"
version = "0.1.0"
edition = "2021"
[workspace]
[dependencies]
image = {{ path = "{IMAGE}", default-features = false, features = ["gif"] }}
gif = "0.14"
""")
    shutil.copy(IMAGE / "Cargo.lock", root / "Cargo.lock")
    return subprocess.check_output(
        ["cargo", "+" + TOOLCHAIN, "run", "--quiet", "--offline"], cwd=root, text=True,
    ).splitlines()


NEGATIVES = r"""
impl<W: Write> GifEncoder<W> {
    fn alias_slot(&mut self, r: Repeat) -> ImageResult<()> {
        if let Some(ref mut stream) = self.gif_encoder {
            let other = stream;
            other.set_repeat(r.to_gif_enum()).map_err(ImageError::from_encoding)?;
        }
        Ok(())
    }

    fn captured_slot(&mut self, r: Repeat) -> ImageResult<()> {
        if let Some(ref mut stream) = self.gif_encoder {
            let mut action = || stream.set_repeat(r.to_gif_enum());
            action().map_err(ImageError::from_encoding)?;
        }
        Ok(())
    }

    fn lost_source(&mut self, frame: Frame<'static>) -> ImageResult<()> {
        drop(self.w.take());
        self.encode_gif(frame)
    }
}
"""


PROVIDERS = r"""namespace baport

priv struct Destination { token: u64 }
impl BaWriter_Ext_codecs__gif__GifEncoderSource for Destination {
    fn transfer(move source: Destination) -> u64 { source.token }
}

priv fn fresh(token: u64) -> BaWriter_Ext_codecs__gif__GifEncoder<Destination> {
    let state = codecs__gif__GifEncoder_W__new_with_speed<Destination>(move Destination { token: token }, 7)
    BaWriter_Ext_codecs__gif__GifEncoder<Destination> { state: state, writer: .None }
}

priv fn animation(ms: u32, width: u32) -> Frame {
    let data: Vec<u8> = [11, 22, 33, 255, 11, 22, 33, 255]
    for i in 8..(width.to_u64() * 4) {
        data.push(0)
    }
    let color = metadata__cicp__Cicp_into_rgb(Cicp {
        primaries: .SRgb, transfer: .SRgb, matrix: .Identity, full_range: .FullRange
    })
    let buffer = ImageBuffer<Rgba<u8>, Vec<u8>> {
        width: width, height: 1, data: data, _phantom: (), color: color
    }
    animation__Frame_from_parts(move buffer, 4, 9, animation__Delay_from_millis(ms))
}

priv layer GifPixels: BaWriter_Ext_gif__Frame____static___from_rgba_speed {
    fn invoke(width: u16, height: u16, mut pixels: [u8], speed: i32, caller: BaLocation) -> Ext_gif__Frame {
        assert (width == 1 || width == 2) && height == 1 && speed == 7
        assert caller.line > 0 && caller.column > 0
        assert pixels.len() == width.to_u64() * 4 && pixels[0] == 11 && pixels[1] == 22 && pixels[2] == 33 && pixels[3] == 255
        let colors: Vec<u8> = [11, 22, 33]
        let indices: Vec<u8> = [0]
        if width == 2 { indices.push(0) }
        Ext_gif__Frame {
            delay: 0, dispose: .Keep, transparent: .None, needs_user_input: false, top: 0, left: 0,
            width: width, height: height, interlaced: false, palette: .Some(colors),
            buffer: .Owned { field0: indices }
        }
    }
}

priv layer Start: BaWriter_Ext_gif__Encoder___W___new {
    fn invoke(source: u64, width: u16, height: u16) -> std.Result<u64, Ext_gif__EncodingError> {
        assert height == 1 && (source == 4 || width == 2)
        if source == 1 { return .Err(.WriterNotFound) }
        .Ok(source + 20)
    }
    fn release(token: u64) -> () { assert token == 22 }
}

priv layer SetRepeat: BaWriter_Ext_gif__Encoder___W___set_repeat {
    fn invoke(token: u64, value: Ext_gif__Repeat) -> std.Result<(), Ext_gif__EncodingError> {
        if token == 22 { return .Err(.WriterNotFound) }
        assert token == 20
        assert match value { .Finite { field0: n } => n == REPEAT, _ => false }
        .Ok(())
    }
}

priv layer WriteFrame: BaWriter_Ext_gif__Encoder___W___write_frame {
    fn invoke(token: u64, value: Ext_gif__Frame) -> std.Result<(), Ext_gif__EncodingError> {
        if token == 23 { return .Err(.WriterNotFound) }
        if token == 24 {
            assert value.width == 1 && value.height == 1 && value.delay == 0
            assert match value.dispose { .Background => true, _ => false }
            return .Ok(())
        }
        assert token == 20
        assert value.delay == DELAY1 || value.delay == DELAY2
        assert value.width == WIDTH && value.height == HEIGHT && value.left == LEFT && value.top == TOP
        assert match value.dispose { .DISPOSE => true, _ => false }
        .Ok(())
    }
}
"""


COLORS = r"""priv fn sample(width: u16, height: u16) -> Ext_gif__Frame {
    assert width == 1 && height == 1
    let colors: Vec<u8> = [11, 11, 11]
    let indices: Vec<u8> = [0]
    Ext_gif__Frame {
        delay: 0, dispose: .Keep, transparent: .None, needs_user_input: false, top: 0, left: 0,
        width: width, height: height, interlaced: false, palette: .Some(colors),
        buffer: .Owned { field0: indices }
    }
}

priv layer RGB: BaWriter_Ext_gif__Frame____static___from_rgb_speed {
    fn invoke(width: u16, height: u16, pixels: [u8], speed: i32, caller: BaLocation) -> Ext_gif__Frame {
        assert speed == 7 && pixels.len() == 3 && pixels[0] == 11 && pixels[1] == 11 && pixels[2] == 11
        sample(width, height)
    }
}
priv layer Grayscale: BaWriter_Ext_gif__Frame____static___from_grayscale_with_alpha {
    fn invoke(width: u16, height: u16, pixels: [u8]) -> Ext_gif__Frame {
        assert pixels.len() == 2 && pixels[0] == 11 && pixels[1] == 255
        sample(width, height)
    }
}
priv layer Palette: BaWriter_Ext_gif__Frame____static___from_palette_pixels {
    fn invoke(width: u16, height: u16, pixels: [u8], move palette: Vec<u8>,
              transparent: Option<u8>, caller: BaLocation) -> Ext_gif__Frame {
        assert palette.len() == 768 && pixels.len() == 1 && pixels[0] == 11
        for i in 0..palette.len() {
            assert palette[i] == (i / 3).to_u8()
        }
        assert match transparent { .None => true, _ => false }
        let indices: Vec<u8> = [11]
        Ext_gif__Frame {
            delay: 0, dispose: .Keep, transparent: .None, needs_user_input: false, top: 0, left: 0,
            width: width, height: height, interlaced: false, palette: .Some(palette),
            buffer: .Owned { field0: indices }
        }
    }
}
priv layer End: BaWriter_Ext_codecs__gif__GifEncoderRelease {
    fn source(token: u64) -> () { assert token == 4 }
    fn writer(token: u64) -> () { assert token == 24 }
}

test "all supported input layouts and owned writer" {
    provide { GifPixels, RGB, Grayscale, Palette, Start, SetRepeat, WriteFrame, End } {
        let w = fresh(4)
        let rgb: Vec<u8> = [11, 11, 11]
        let rgba: Vec<u8> = [11, 22, 33, 255]
        let mono: Vec<u8> = [11]
        let alpha: Vec<u8> = [11, 255]
        let a = try codecs__gif__GifEncoder_W__encode<Destination>(mut w, mono[..], 1, 1, .L8)
        assert match a { .Ok(_) => true, _ => false }
        let b = try codecs__gif__GifEncoder_W__encode<Destination>(mut w, alpha[..], 1, 1, .La8)
        assert match b { .Ok(_) => true, _ => false }
        let c = try codecs__gif__GifEncoder_W__encode<Destination>(mut w, rgb[..], 1, 1, .Rgb8)
        assert match c { .Ok(_) => true, _ => false }
        let d = try codecs__gif__GifEncoder_W__write_image<Destination>(move w, rgba[..], 1, 1, .Rgba8)
        assert match d { .Ok(_) => true, _ => false }
        let e = try codecs__gif__GifEncoder_W__write_image<Destination>(move fresh(4), rgb[..], 1, 1, .Rgb16)
        assert match e { .Err(err) => match err.value { .Unsupported { field0: _ } => true, _ => false }, _ => false }
    }
}
"""


def cases(rows):
    repeat, first, second = rows
    delay1, width, height, left, top, disposal = first.split()
    delay2, *other = second.split()
    assert other == [width, height, left, top, disposal]
    yield (PROVIDERS.replace("REPEAT", repeat).replace("DELAY1", delay1).replace("DELAY2", delay2)
           .replace("WIDTH", width).replace("HEIGHT", height).replace("LEFT", left)
           .replace("TOP", top).replace("DISPOSE", disposal))
    yield f"""
test "writer reuse and saturated frame delay" {{
    let w = fresh(0)
    provide {{ GifPixels, Start, SetRepeat, WriteFrame }} {{
        let repeat = try {PREFIX}set_repeat<Destination>(mut w, .Finite {{ field0: {repeat} }})
        assert match repeat {{ .Ok(_) => true, _ => false }}
        assert match w.writer {{ .None => true, _ => false }}
        let bad = try {PREFIX}encode_frame<Destination>(mut w, move animation(1, 65536))
        assert match bad {{ .Err(e) => match e.value {{ .Parameter {{ field0: _ }} => true, _ => false }}, _ => false }}
        assert match w.state.w {{ .Some(_) => true, _ => false }}
        let small = try {PREFIX}convert_frame<Destination>(mut w, move animation(123, 2))
        assert match small {{ .Ok(frame) => frame.delay == {delay1}, _ => false }}
        let saturated = try {PREFIX}convert_frame<Destination>(mut w, move animation(700000, 2))
        assert match saturated {{ .Ok(frame) => frame.delay == {delay2}, _ => false }}
        let f = try {PREFIX}encode_frame<Destination>(mut w, move animation(123, 2))
        assert match f {{ .Ok(_) => true, _ => false }}
        assert match w.writer {{ .Some(t) => t == 20, _ => false }}
        assert match w.state.w {{ .None => true, _ => false }}
        let again = try {PREFIX}set_repeat<Destination>(mut w, .Finite {{ field0: {repeat} }})
        assert match again {{ .Ok(_) => true, _ => false }}
        let g = try {PREFIX}encode_frame<Destination>(mut w, move animation(700000, 2))
        assert match g {{ .Ok(_) => true, _ => false }}
    }}
}}"""
    yield COLORS
    for token in (1, 2, 3):
        expected = ".Some(t) => t == 23" if token == 3 else ".None => true"
        configure = "" if token != 2 else f"""
        let repeat = try {PREFIX}set_repeat<Destination>(mut w, .Infinite)
        assert match repeat {{ .Ok(_) => true, _ => false }}"""
        yield f"""
test "writer error at step {token}" {{
    let w = fresh({token})
    provide {{ GifPixels, Start, SetRepeat, WriteFrame }} {{
        {configure}
        let result = try {PREFIX}encode_frame<Destination>(mut w, move animation(123, 2))
        assert match result {{ .Err(e) => match e.value {{ .Encoding {{ field0: _ }} => true, _ => false }}, _ => false }}
        assert match w.state.w {{ .None => true, _ => false }}
        assert match w.writer {{ {expected}, _ => false }}
    }}
}}"""


@unittest.skipUnless(installed(), "requires pinned image, rustc and native Blood")
class GifWriter(unittest.TestCase):
    def test_frame_metadata_and_writer_lifetime(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = oracle(root / "oracle")
            self.assertEqual(len(rows), 3)
            source = root / "image"
            for folder in ("src", "benches", "examples"):
                shutil.copytree(IMAGE / folder, source / folder)
            for name in ("Cargo.toml", "Cargo.lock", "README.md", "LICENSE-APACHE", "LICENSE-MIT"):
                if (IMAGE / name).is_file():
                    shutil.copy(IMAGE / name, source / name)
            manifest = source / "Cargo.toml"
            manifest.write_text(manifest.read_text().replace(
                'default = ["rayon", "default-formats"]', 'default = ["gif"]'
            ))
            gif = source / "src/codecs/gif.rs"
            original = gif.read_text()
            start = original.index("    pub(crate) fn encode_gif(")
            end = original.index("\n    }", start) + len("\n    }")
            method = original[start:end]
            cases_to_reject = (
                ("other_palette", "frame.height, &[]", "frame.height, &[1, 2, 3]"),
                ("wrong_slot", "self.gif_encoder = Some(encoder)", "self.gif_encoder = None"),
            )
            with gif.open("a") as out:
                out.write(NEGATIVES)
                out.write("impl<W: Write> GifEncoder<W> {\n")
                for name, old, new in cases_to_reject:
                    self.assertIn(old, method)
                    out.write(method.replace("encode_gif(", name + "(").replace(old, new))
                out.write("\n}\n")
            port = root / "port"
            subprocess.run([*CLI, source / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            funcs = {item["name"]: item for item in report["functions"]}
            for name in METHODS:
                self.assertIsNone(funcs[PREFIX + name]["todo"], name)
            for name in ("alias_slot", "captured_slot", "lost_source", "other_palette", "wrong_slot"):
                self.assertTrue(funcs[PREFIX + name]["todo"], name)
            (port / "gif_writer_test.blood").write_text("\n".join(cases(rows)))
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db", "gif_writer_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                capture_output=True, text=True,
            )
            output = run.stdout + run.stderr
            self.assertEqual(run.returncode, 0, output[:4000])
            self.assertIn("executed=5 passed=5 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
