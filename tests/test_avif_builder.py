"""Compare the actual image AVIF builder and all of ravif's settings with Rust."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

from test_pnm_bwbit_forwarding import CLI, IMAGE, TOOLCHAIN, installed

PREFIX = "codecs__avif__encoder__AvifEncoder_W__"
METHODS = ("new", "new_with_speed_quality", "with_colorspace", "with_num_threads", "set_exif_metadata")

# A caller-defined Into<Cow> may perform arbitrary work. It must not be
# interpreted as the Vec<u8> conversion just because it has the same result.
EXTRA = """
/// Use distinct quality values to check that the setters update different fields.
pub fn separate_quantizers(color: f32, alpha: f32) -> Encoder<'static> {
    Encoder::new().with_quality(color).with_alpha_quality(alpha)
}

struct CustomExif;
impl From<CustomExif> for Cow<'static, [u8]> {
    fn from(_: CustomExif) -> Self {
        Cow::Owned(std::process::id().to_le_bytes().to_vec())
    }
}
fn custom_exif(encoder: Encoder<'static>) -> Encoder<'static> {
    encoder.with_exif(CustomExif)
}
"""

# Append this accessor only to the Rust oracle, after translation.
OBSERVER = """
impl AvifEncoder<Vec<u8>> {
    /// Read private state for the differential test.
    pub fn inspect(self) {
        println!("{:?}|{:?}", self.inner, self.encoder);
    }
}
"""

RUST = r"""
use image::codecs::avif::{AvifEncoder, ColorSpace, separate_quantizers};
use image::ImageEncoder;
use std::panic::catch_unwind;

fn main() {
    AvifEncoder::new(vec![77]).inspect();
    for q in 1..=255 {
        AvifEncoder::new_with_speed_quality(vec![q, 41], (256u16 - u16::from(q)) as u8, q).inspect();
    }
    let mut enc = AvifEncoder::new_with_speed_quality(vec![18, 19], 9, 42);
    enc.set_exif_metadata(vec![3, 5, 6]).unwrap();
    let mut enc = enc.with_num_threads(Some(7)).with_colorspace(ColorSpace::Srgb);
    enc.set_exif_metadata(vec![11, 12]).unwrap();
    enc.inspect();
    let mut enc = AvifEncoder::new(vec![42]).with_num_threads(Some(1));
    enc.set_exif_metadata(vec![8, 3]).unwrap();
    enc.with_colorspace(ColorSpace::Srgb).with_num_threads(None).with_colorspace(ColorSpace::Bt709).inspect();
    println!("{:?}", separate_quantizers(24.75, 82.25));
    std::panic::set_hook(Box::new(|_| {}));
    assert!(catch_unwind(|| AvifEncoder::new_with_speed_quality(Vec::new(), 0, 100)).is_err());
    assert!(catch_unwind(|| AvifEncoder::new_with_speed_quality(Vec::new(), 1, 0)).is_err());
    assert!(catch_unwind(|| AvifEncoder::new(Vec::new()).with_num_threads(Some(0))).is_err());
}
"""


def oracle(root):
    source = root / "image"
    with (source / "src/codecs/avif/encoder.rs").open("a") as out:
        out.write(OBSERVER)
    oracle = root / "oracle"
    (oracle / "src").mkdir(parents=True)
    (oracle / "src/main.rs").write_text(RUST)
    (oracle / "Cargo.toml").write_text("""
[package]
name = "avif-builder-oracle"
version = "0.1.0"
edition = "2021"
[workspace]
[dependencies]
image = { path = "../image", default-features = false, features = ["avif"] }
""")
    shutil.copy(IMAGE / "Cargo.lock", oracle / "Cargo.lock")
    return subprocess.check_output(
        ["cargo", "+" + TOOLCHAIN, "run", "--quiet", "--offline"], cwd=oracle, text=True,
    ).splitlines()


ENCODER = re.compile(
    r"(\[.*\])\|Encoder \{ quantizer: (\d+), alpha_quantizer: (\d+), speed: (\d+), "
    r"premultiplied_alpha: false, color_model: (\w+), threads: (None|Some\(\d+\)), "
    r"alpha_color_mode: UnassociatedClean, output_depth: (\w+), exif: (.*) \}"
)


def cases(rows):
    states = [ENCODER.fullmatch(row).groups() for row in rows[:-1]]
    default = ENCODER.fullmatch("[]|" + rows[-1])
    _, cq, aq, speed, model, threads, depth, exif = default.groups()
    assert cq != aq and (speed, model, threads, depth, exif) == ("5", "YCbCr", "None", "Auto", "None")
    for q, state in enumerate(states[1:256], 1):
        assert json.loads(state[0]) == [q, 41]
        assert state[4:] == ("YCbCr", "None", "Eight", "None")
    quantizers, alpha, speeds = [[int(state[i]) for state in states[1:256]] for i in [1, 2, 3]]
    yield f"""namespace baport
test "ravif defaults and independent fractional qualities" {{
    let e = separate_quantizers(24.75f32, 82.25f32)
    assert e.quantizer == {cq} && e.alpha_quantizer == {aq}
    assert e.speed == 5 && !e.premultiplied_alpha
    assert match e.output_depth {{ .Auto => true, _ => false }}
    assert match e.alpha_color_mode {{ .UnassociatedClean => true, _ => false }}
    assert match e.color_model {{ .YCbCr => true, _ => false }}
    assert match e.threads {{ .None => true, _ => false }}
    assert match e.exif {{ .None => true, _ => false }}
}}
test "AVIF upper clamping and quantizer transitions" {{
    let color: Vec<u8> = {quantizers}
    let alpha: Vec<u8> = {alpha}
    let speed: Vec<u8> = {speeds}
    for i in 0u64..255u64 {{
        let q = (i + 1).to_u8()
        let writer: Vec<u8> = [q, 41]
        let avif = {PREFIX}new_with_speed_quality<Vec<u8>>(move writer, (255u64 - i).to_u8(), q)
        assert avif.inner.len() == 2 && avif.inner[0] == q && avif.inner[1] == 41
        let e = avif.encoder
        assert e.quantizer == color[i] && e.alpha_quantizer == alpha[i] && e.speed == speed[i]
        assert !e.premultiplied_alpha
        assert match e.output_depth {{ .Eight => true, _ => false }}
        assert match e.alpha_color_mode {{ .UnassociatedClean => true, _ => false }}
        assert match e.color_model {{ .YCbCr => true, _ => false }}
        assert match e.threads {{ .None => true, _ => false }}
        assert match e.exif {{ .None => true, _ => false }}
    }}
}}"""
    setups = [
        f"let avif = {PREFIX}new<Vec<u8>>(move writer)",
        f"""let a = {PREFIX}new_with_speed_quality<Vec<u8>>(move writer, 9, 42)
    let first = try {PREFIX}set_exif_metadata<Vec<u8>>(mut a, move [3, 5, 6])
    assert match first {{ .Ok(_) => true, _ => false }}
    let b = {PREFIX}with_num_threads<Vec<u8>>(move a, .Some(7))
    let avif = {PREFIX}with_colorspace<Vec<u8>>(move b, .Srgb)
    let next = try {PREFIX}set_exif_metadata<Vec<u8>>(mut avif, move [11, 12])
    assert match next {{ .Ok(_) => true, _ => false }}""",
        f"""let a = {PREFIX}new<Vec<u8>>(move writer)
    let b = {PREFIX}with_num_threads<Vec<u8>>(move a, .Some(1))
    let result = try {PREFIX}set_exif_metadata<Vec<u8>>(mut b, move [8, 3])
    assert match result {{ .Ok(_) => true, _ => false }}
    let c = {PREFIX}with_colorspace<Vec<u8>>(move b, .Srgb)
    let d = {PREFIX}with_num_threads<Vec<u8>>(move c, .None)
    let avif = {PREFIX}with_colorspace<Vec<u8>>(move d, .Bt709)""",
    ]
    for index, setup in zip((0, 256, 257), setups):
        writer, q, a, speed, model, threads, depth, exif = states[index]
        assert depth == "Eight"
        check = ".None => true"
        if exif != "None":
            x, y = json.loads(exif.removeprefix("Some(").removesuffix(")"))
            check = f".Some(.Owned {{ field0: bytes }}) => bytes.len() == 2 && bytes[0] == {x} && bytes[1] == {y}"
        yield f"""
test "AVIF state {index}" {{
    let writer: Vec<u8> = {writer}
    {setup}
    let expected: Vec<u8> = {writer}
    assert avif.inner.len() == expected.len()
    for i in 0u64..expected.len() {{ assert avif.inner[i] == expected[i] }}
    let e = avif.encoder
    assert e.quantizer == {q} && e.alpha_quantizer == {a} && e.speed == {speed}
    assert !e.premultiplied_alpha
    assert match e.color_model {{ .{model} => true, _ => false }}
    assert match e.output_depth {{ .Eight => true, _ => false }}
    assert match e.alpha_color_mode {{ .UnassociatedClean => true, _ => false }}
    assert match e.threads {{ .{threads} => true, _ => false }}
    assert match e.exif {{ {check}, _ => false }}
}}"""


BAD_INPUT = f"""namespace baport
test "zero speed" {{
    let e = {PREFIX}new_with_speed_quality<Vec<u8>>(move [], 0, 100)
    assert e.inner.len() == 0
}}
test "zero quality" {{
    let e = {PREFIX}new_with_speed_quality<Vec<u8>>(move [], 1, 0)
    assert e.inner.len() == 0
}}
test "zero threads" {{
    let e = {PREFIX}new<Vec<u8>>(move [])
    let other = {PREFIX}with_num_threads<Vec<u8>>(move e, .Some(0))
    assert other.inner.len() == 0
}}"""


@unittest.skipUnless(installed(), "requires pinned image, rustc and native Blood")
class AvifBuilder(unittest.TestCase):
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
ravif = { path = "fake" }
""")
            (root / "fake/Cargo.toml").write_text("""
[package]
name = "ravif"
version = "0.13.0"
edition = "2021"
""")
            (root / "fake/src/lib.rs").write_text("""
pub struct Encoder { speed: u8 }
impl Encoder {
    pub fn new() -> Self {
        Self { speed: std::process::id() as u8 }
    }
}
""")
            (root / "src/lib.rs").write_text("""
pub fn create() -> ravif::Encoder { ravif::Encoder::new() }
""")
            port = root / "port"
            subprocess.run([*CLI, root / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            funcs = json.loads((port / "translation.json").read_text())["functions"]
            self.assertTrue(next(f["todo"] for f in funcs if f["name"] == "create"))
            self.assertNotIn("baRavifQuantizer", (port / "port.blood").read_text())

    def test_configuration(self):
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
                'default = ["rayon", "default-formats"]', 'default = ["avif"]'
            ))
            with (source / "src/codecs/avif/encoder.rs").open("a") as out:
                out.write(EXTRA)
            with (source / "src/codecs/avif/mod.rs").open("a") as out:
                out.write("\npub use self::encoder::separate_quantizers;\n")
            port = root / "port"
            subprocess.run([*CLI, manifest, port], check=True, stdout=subprocess.DEVNULL)
            funcs = {f["name"]: f for f in json.loads((port / "translation.json").read_text())["functions"]}
            for name in METHODS:
                self.assertIsNone(funcs[PREFIX + name]["todo"], name)
            self.assertIn(PREFIX + "new_with_speed_quality", funcs[PREFIX + "new"]["calls"])
            self.assertTrue(funcs["custom_exif"]["todo"])
            self.assertIsNone(funcs["separate_quantizers"]["todo"])
            rows = oracle(root)
            self.assertEqual(len(rows), 259)
            for file, text, count in (("avif_test.blood", "\n".join(cases(rows)), 5),
                                      ("avif_traps_test.blood", BAD_INPUT, 3)):
                (port / file).write_text(text)
                run = subprocess.run(
                    ["blood", "test", "--engine", "native", "--db", root / "db", file],
                    cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                    capture_output=True, text=True,
                )
                output = run.stdout + run.stderr
                failed = count if text == BAD_INPUT else 0
                self.assertEqual(run.returncode != 0, bool(failed), output[:3000])
                self.assertIn(f"executed={count} passed={count-failed} failed={failed} skipped=0 refused=0",
                              output, output[:3000])


if __name__ == "__main__":
    unittest.main()
