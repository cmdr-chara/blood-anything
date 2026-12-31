"""Cross-check WebP state, bytes, writer failures and opening with image-webp itself."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from native_ffi_host import run_host
from test_pnm_bwbit_forwarding import CLI, IMAGE, TOOLCHAIN, installed


DEC = "codecs__webp__decoder__WebPDecoder_R__"
ENC = "codecs__webp__encoder__WebPEncoder_W__"
NEGATIVES = {
    "decoder": """
impl<R: BufRead + Seek> WebPDecoder<R> {
    fn effect(r: R) -> ImageResult<Self> {
        Ok(Self {
            inner: image_webp::WebPDecoder::new(r).map_err(ImageError::from_webp_decode)?,
            current: std::process::id(),
        })
    }
    fn effectful_callee(r: R) -> ImageResult<Self> {
        ({ let _ = std::process::id(); Ok })(Self {
            inner: image_webp::WebPDecoder::new(r).map_err(ImageError::from_webp_decode)?,
            current: 0,
        })
    }
}
""",
    "encoder": """
impl<W: Write> WebPEncoder<W> {
    fn sliced(self, data: &[u8], w: u32, h: u32, c: image_webp::ColorType) -> ImageResult<()> {
        self.inner.encode(&data[1..], w, h, c).map_err(ImageError::from_webp_encode)
    }
}
""",
}


def run(root, port):
    package = port / "package.blood"
    symbols = ["port_webp_encode", "port_webp_open", "probe_encode", "probe_open", "probe_dimensions"]
    package.write_text(package.read_text().replace(
        "symbols: [", "symbols: [" + json.dumps(symbols)[1:-1] + ", "))
    shutil.copy(Path(__file__).with_name("webp_operations.blood"), port)
    (root / "Cargo.toml").write_text(f"""
[package]
name = "webp-operations"
version = "0.1.0"
edition = "2021"
[workspace]
[dependencies]
image = {{ path = "{IMAGE.as_posix()}", default-features = false, features = ["webp"] }}
image-webp = "=0.2.5"
""")
    shutil.copy(IMAGE / "Cargo.lock", root / "Cargo.lock")
    (root / "src").mkdir()
    host = root / "src/main.rs"
    shutil.copy(Path(__file__).with_name("webp_operations.rs"), host)
    target = Path(os.environ.get("CARGO_TARGET_DIR", root / "target"))
    if not target.is_absolute():
        target = root / target
    run_host(port, root, "webpops", host,
             ["cargo", "+" + TOOLCHAIN, "rustc", "--offline", "--quiet", "--", "-L", root],
             target / "debug/webp-operations", root / "ffi.db")


@unittest.skipUnless(installed(), "requires pinned image, rustc and native Blood")
class WebpOperations(unittest.TestCase):
    def test_unverified_encoder(self):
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
image-webp = { path = "fake" }
""")
            (root / "fake/Cargo.toml").write_text("""
[package]
name = "image-webp"
version = "0.2.5"
edition = "2021"
""")
            (root / "fake/src/lib.rs").write_text("""
pub struct WebPEncoder<W> { _writer: W, state: u32 }
pub enum ColorType { Rgb8 }
pub enum EncodingError { InvalidDimensions }
impl<W> WebPEncoder<W> {
    pub fn new(w: W) -> Self {
        Self { _writer: w, state: std::process::id() }
    }
    pub fn encode(self, _: &[u8], _: u32, _: u32, _: ColorType) -> Result<(), EncodingError> {
        if self.state == std::process::id() { Ok(()) } else { Err(EncodingError::InvalidDimensions) }
    }
}
""")
            (root / "src/lib.rs").write_text("""
use image_webp::*;
pub struct Adapter<W>(WebPEncoder<W>);
impl<W> Adapter<W> {
    pub fn start(w: W) -> Self { Self(WebPEncoder::new(w)) }
    pub fn consume(self, data: &[u8], w: u32, h: u32, color: ColorType) -> Result<(), u32> {
        self.0.encode(data, w, h, color).map_err(|_| 7)
    }
}
""")
            port = root / "port"
            subprocess.run([*CLI, root / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(len(report["functions"]), 2)
            self.assertTrue(all(f["todo"] for f in report["functions"]))
            self.assertNotIn("BaWebPEncode", (port / "port.blood").read_text())

    def test_adapter(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "image"
            for folder in ("src", "benches", "examples"):
                shutil.copytree(IMAGE / folder, source / folder)
            for name in ("Cargo.toml", "Cargo.lock", "README.md", "LICENSE-APACHE", "LICENSE-MIT"):
                if (IMAGE / name).is_file():
                    shutil.copy(IMAGE / name, source / name)
            manifest = source / "Cargo.toml"
            manifest.write_text(manifest.read_text().replace(
                'default = ["rayon", "default-formats"]', 'default = ["webp"]'
            ))
            for module, content in NEGATIVES.items():
                with (source / f"src/codecs/webp/{module}.rs").open("a") as out:
                    out.write(content)
            port = root / "port"
            subprocess.run([*CLI, manifest, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            funcs = {f["name"]: f["todo"] for f in report["functions"]}
            for name in [DEC + "new", ENC + "new_lossless", ENC + "encode", ENC + "write_image"]:
                self.assertIsNone(funcs[name], name)
            for name in [DEC + "effect", DEC + "effectful_callee", ENC + "sliced"]:
                self.assertTrue(funcs[name], name)
            run(root, port)


if __name__ == "__main__":
    unittest.main()
