"""Compare the staged decoder with image::GifDecoder and actual GIF metadata."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_pnm_bwbit_forwarding import CLI, IMAGE, TOOLCHAIN, installed

PREFIX = "codecs__gif__GifDecoder_R__"
METHODS = ("new", "ensure_decoder", "layout_from_decoder", "prepare_image", "set_limits",
           "icc_profile", "xmp_metadata")


def oracle(root):
    (root / "src").mkdir(parents=True)
    shutil.copy(Path(__file__).with_name("gif_reader_oracle.rs"), root / "src/main.rs")
    (root / "Cargo.toml").write_text(f"""
[package]
name = "gif-probe"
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
impl<R: BufRead + Seek> GifDecoder<R> {
    fn moved_alias(&mut self) -> ImageResult<u16> {
        let decoder = self.ensure_decoder()?;
        let alias = decoder;
        Ok(alias.width())
    }
    fn escaped_metadata(&mut self) -> ImageResult<Option<&[u8]>> {
        let decoder = self.ensure_decoder()?;
        Ok(decoder.icc_profile())
    }
    fn modified_metadata(&mut self) -> ImageResult<Option<Vec<u8>>> {
        let decoder = self.ensure_decoder()?;
        Ok(decoder.xmp_metadata().map(|bytes| bytes[1..].to_vec()))
    }
    fn moved_source(&mut self) -> ImageResult<u16> {
        let decoder = self.ensure_decoder()?;
        let width = decoder.width();
        drop(self.reader.take());
        Ok(width)
    }
    fn captured_alias(&mut self) -> ImageResult<u16> {
        let decoder = self.ensure_decoder()?;
        let width = || decoder.width();
        Ok(width())
    }
}
"""


PROVIDERS = r"""namespace baport
priv layer GifOptions: BaReader_Ext_gif__DecodeOptions__new {
    fn invoke() -> Ext_gif__DecodeOptions {
        Ext_gif__DecodeOptions {
            memory_limit: .Bytes { field0: 50000000 }, color_output: .Indexed,
            check_frame_consistency: false, skip_frame_decoding: false,
            check_for_end_code: false, allow_unknown_blocks: false
        }
    }
}
priv layer GifSetColor: BaReader_Ext_gif__DecodeOptions__set_color_output {
    fn invoke(mut options: Ext_gif__DecodeOptions, mode: Ext_gif__ColorOutput) -> () {
        assert match options.color_output { .Indexed => true, _ => false }
        options.color_output = mode
    }
}
priv layer GifOpen: BaReader_Ext_gif__DecodeOptions__read_info {
    fn duplicate(options: Ext_gif__DecodeOptions) -> Ext_gif__DecodeOptions {
        assert match options.color_output { .RGBA => true, _ => false }
        options.clone()
    }
    fn invoke(move options: Ext_gif__DecodeOptions, token: u64) -> std.Result<u64, Ext_gif__DecodingError> {
        assert match options.color_output { .RGBA => true, _ => false }
        assert token <= 4
        if token == 4 { return .Err(.UnexpectedEof) }
        .Ok(token + 10)
    }
}
priv layer GifWidth: BaReader_Ext_gif__Decoder___R___width {
    fn invoke(n: u64) -> u16 { (n - 8).to_u16() }
}
priv layer GifHeight: BaReader_Ext_gif__Decoder___R___height {
    fn invoke(n: u64) -> u16 { (17 - n).to_u16() }
}
priv layer GifIcc: BaReader_Ext_gif__Decoder___R___icc_profile {
    fn invoke(n: u64) -> Option<Vec<u8>> {
        if n % 2 == 0 { return .None }
        .Some([(n - 10).to_u8(), 20, 33])
    }
}
priv layer GifXmp: BaReader_Ext_gif__Decoder___R___xmp_metadata {
    fn invoke(n: u64) -> Option<Vec<u8>> {
        if n < 12 { return .None }
        .Some([2, 99, (n - 10).to_u8()])
    }
}
priv layer GifRelease: BaStaged_Ext_codecs__gif__GifDecoderRelease {
    fn source(n: u64) -> () { assert false }
    fn reader(n: u64) -> () { assert false }
}
fn fresh(n: u64) -> BaStaged_Ext_codecs__gif__GifDecoder {
    provide { GifOptions, GifSetColor } {
        let start = try codecs__gif__GifDecoder_R__new<u64>(move n)
        let state = match move start { .Ok(s) => s, .Err(_) => { assert false } }
        return BaStaged_Ext_codecs__gif__GifDecoder { state: state, reader: .None }
    }
}
"""


def expected_bytes(data):
    array = json.loads(data)
    if not array:
        return ".Ok(.None) => true"
    return ".Ok(.Some(b)) => b.len() == 3 && " + " && ".join(
        f"b[{index}] == {value}" for index, value in enumerate(array)
    )


def cases(rows):
    yield PROVIDERS
    for row in rows:
        meta, icc, xmp = row.split("|")
        n, width, height = meta.split()
        yield f"""
test "gif staged reader {n}" {{
    let d = fresh({n})
    provide {{ GifOpen, GifRelease, GifWidth, GifHeight, GifIcc, GifXmp }} {{
        let p = try {PREFIX}prepare_image<u8>(mut d)
        assert match p {{
            .Ok(v) => v.layout.width == {width} && v.layout.height == {height}
                && match v.layout.color {{ .Rgba8 => true, _ => false }},
            _ => false
        }}
        let profile = try {PREFIX}icc_profile<u8>(mut d)
        assert match profile {{ {expected_bytes(icc)}, _ => false }}
        let metadata = try {PREFIX}xmp_metadata<u8>(mut d)
        assert match metadata {{ {expected_bytes(xmp)}, _ => false }}
        let limited = d.state.limits.clone()
        limited.max_image_width = .Some({int(width)-1})
        let bad = try {PREFIX}set_limits<u8>(mut d, move limited)
        assert match bad {{ .Err(e) => match e.value {{ .Limits {{ field0: _ }} => true, _ => false }}, _ => false }}
        assert match d.state.limits.max_image_width {{ .None => true, _ => false }}
        let valid = d.state.limits.clone()
        valid.max_image_width = .Some({width})
        let ok = try {PREFIX}set_limits<u8>(mut d, move valid)
        assert match ok {{ .Ok(_) => true, _ => false }}
    }}
    assert match d.state.limits.max_image_width {{ .Some(w) => w == {width}, _ => false }}
    assert match d.state.reader {{ .None => true, _ => false }}
    assert match d.reader {{ .Some(token) => token == {10+int(n)}, _ => false }}
}}"""
    yield f"""
test "gif failure consumes the source once" {{
    let d = fresh(4)
    provide {{ GifOpen, GifRelease, GifWidth, GifHeight }} {{
        let first = try {PREFIX}prepare_image<u8>(mut d)
        assert match first {{ .Err(e) => match e.value {{ .Decoding {{ field0: _ }} => true, _ => false }}, _ => false }}
        let again = try {PREFIX}prepare_image<u8>(mut d)
        assert match again {{
            .Err(e) => match e.value {{
                .Parameter {{ field0: p }} => match p.kind {{ .FailedAlready => true, _ => false }},
                _ => false
            }},
            _ => false
        }}
    }}
    assert match d.state.reader {{ .None => true, _ => false }}
    assert match d.reader {{ .None => true, _ => false }}
}}"""


@unittest.skipUnless(installed(), "requires pinned image, rustc and native Blood")
class GifReader(unittest.TestCase):
    def test_metadata_limits_and_failed_retry(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = oracle(root / "oracle")
            self.assertEqual(len(rows), 4)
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
            with (source / "src/codecs/gif.rs").open("a") as out:
                out.write(NEGATIVES)
            port = root / "port"
            subprocess.run([*CLI, source / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            funcs = {item["name"]: item for item in report["functions"]}
            for name in METHODS:
                self.assertIsNone(funcs[PREFIX + name]["todo"], name)
            for name in ("moved_alias", "escaped_metadata", "modified_metadata",
                         "moved_source", "captured_alias"):
                self.assertTrue(funcs[PREFIX + name]["todo"], name)
            (port / "gif_reader_test.blood").write_text("\n".join(cases(rows)))
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db", "gif_reader_test.blood"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                capture_output=True, text=True,
            )
            output = run.stdout + run.stderr
            self.assertEqual(run.returncode, 0, output[:4000])
            self.assertIn("executed=5 passed=5 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
