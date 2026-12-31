"""Rust and native Blood agree when a staged PNG decoder enters an APNG sequence."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_png_reader import CLI, IMAGE, PREFIX, PROVIDERS, TOOLCHAIN, installed

APNG = "codecs__png__ApngDecoder_R__"
LAYERS = "PngProbeHeader, PngProbeExpand, PngProbeStart, PngProbeLayout, PngProbeRelease, SequenceInfo"

EXTRA = r"""
impl<R: BufRead + Seek> PngDecoder<R> {
    fn open_another(self, other: Self) -> ImageResult<ApngDecoder<R>> {
        ApngDecoder::read_sequence_data(other)
    }

    fn open_twice(mut self) -> ImageResult<ApngDecoder<R>> {
        self.is_apng()?;
        ApngDecoder::read_sequence_data(self)
    }
}

impl<R: BufRead + Seek> ApngDecoder<R> {
    fn aliased_reader(mut inner: PngDecoder<R>) -> ImageResult<Self> {
        let reader = inner.ensure_reader_and_header()?;
        let alias = reader;
        let has_thumbnail = alias.info().frame_control.is_none();
        Ok(Self {
            inner, current: None, previous: None, raw_frame_buffer: vec![],
            dispose: DisposeOp::Background, dispose_region: None, remaining: 0, has_thumbnail,
        })
    }

    fn late_error(mut inner: PngDecoder<R>) -> ImageResult<Self> {
        let reader = inner.ensure_reader_and_header()?;
        let has_thumbnail = reader.info().frame_control.is_none();
        if has_thumbnail { return Err(reader_finished_already()); }
        Ok(Self {
            inner, current: None, previous: None, raw_frame_buffer: vec![],
            dispose: DisposeOp::Background, dispose_region: None, remaining: 0, has_thumbnail,
        })
    }

    fn different_fallback(&mut self) -> Option<DecodedAnimationAttributes> {
        let count = if let Ok(reader) = self.inner.ensure_reader_and_header() {
            reader.info().animation_control()
        } else {
            return Some(DecodedAnimationAttributes::default());
        };
        count.map(|_| DecodedAnimationAttributes::default())
    }

    #[doc(hidden)]
    pub fn sequence_probe(&mut self) -> (u32, bool, u32) {
        assert!(self.current.is_none() && self.previous.is_none());
        assert!(self.dispose_region.is_none() && self.raw_frame_buffer.is_empty());
        assert_eq!(self.dispose, DisposeOp::Background);
        let plays = match self.animation_attributes().unwrap().loop_count {
            LoopCount::Infinite => 0,
            LoopCount::Finite(n) => n.get(),
        };
        (self.remaining, self.has_thumbnail, plays)
    }
}
"""

ORACLE = r"""
use image::{codecs::png::PngDecoder, ImageError, Limits};
use std::io::Cursor;
fn main() {
    for (frames, plays, thumb) in [
        (0, 0, false), (1, 0, false), (2, 3, true),
        (3, u32::MAX, false), (3, i32::MAX as u32, false),
    ] {
        let mut data = vec![];
        let mut encoder = png::Encoder::new(&mut data, 2, 1);
        encoder.set_color(png::ColorType::Rgb);
        if frames > 0 {
            encoder.set_animated(frames, plays).unwrap();
            encoder.set_sep_def_img(thumb).unwrap();
        }
        let mut writer = encoder.write_header().unwrap();
        for _ in 0..frames.max(1) + u32::from(thumb) {
            writer.write_image_data(&[1, 2, 3, 4, 5, 6]).unwrap();
        }
        writer.finish().unwrap();
        let reader = png::Decoder::new(Cursor::new(&data)).read_info().unwrap();
        let info = reader.info();
        let (num_frames, num_plays) = info.animation_control()
            .map_or((0, 0), |actl| (actl.num_frames, actl.num_plays));
        let fc = info.frame_control.is_some();
        let mut decoder = PngDecoder::new(Cursor::new(&data));
        if frames == 1 { assert!(decoder.is_apng().unwrap()); }
        let mut sequence = decoder.apng().unwrap();
        let (remaining, thumbnail, count) = sequence.sequence_probe();
        assert_eq!(sequence.sequence_probe(), (remaining, thumbnail, count));
        println!("{num_frames} {num_plays} {fc} {remaining} {thumbnail} {count}");
        let mut limits = Limits::no_limits();
        limits.max_image_width = Some(1);
        let rejected = PngDecoder::with_limits(Cursor::new(&data), limits);
        assert!(matches!(rejected.apng(), Err(ImageError::Limits(_))));
    }
}
"""


def oracle(root, source):
    (root / "src").mkdir(parents=True)
    (root / "src/main.rs").write_text(ORACLE)
    (root / "Cargo.toml").write_text(f"""
[package]
name = "apng-probe"
version = "0.1.0"
edition = "2021"
[workspace]
[dependencies]
image = {{ path = "{source}", default-features = false, features = ["png"] }}
png = "0.18"
""")
    shutil.copy(IMAGE / "Cargo.lock", root / "Cargo.lock")
    return subprocess.check_output(
        ["cargo", "+" + TOOLCHAIN, "run", "--quiet", "--offline"], cwd=root, text=True,
    ).splitlines()


def cases(rows):
    yield PROVIDERS
    yield """
priv layer SequenceInfo: BaReader_Ext_png__Reader___R___info {
    fn invoke(n: u64) -> Ext_png__Info {
        let info = metadata(0)
        assert n >= 10 && n < 15
"""
    tests = []
    for i, row in enumerate(rows):
        frames, plays, control, remaining, thumbnail, count = row.split()
        if int(frames):
            yield f"""
        if n == {10+i} {{
            info.animation_control = .Some(Ext_png__AnimationControl {{ num_frames: {frames}u32, num_plays: {plays}u32 }})
        }}"""
        # A decoder can retain the frame header even if it discarded acTL.
        if control == "true":
            yield f"""
        if n == {10+i} {{
            info.frame_control = .Some(Ext_png__FrameControl {{
                sequence_number: 0, width: 2, height: 1, x_offset: 0, y_offset: 0,
                delay_num: 1, delay_den: 30, dispose_op: .None, blend_op: .Source
            }})
        }}"""
        probe = ""
        if i == 1:
            probe = f"assert match (try {PREFIX}is_apng<u8>(mut d)) {{ .Ok(true) => true, _ => false }}"
        tests.append(f"""
test "png sequence {i}" {{
    let d = fresh({i})
    provide {{ {LAYERS} }} {{
        {probe}
        let result = try {PREFIX}apng<u8>(move d)
        match result {{
            .Ok(seq) => {{
                assert seq.remaining == {remaining}u32
                assert seq.has_thumbnail == {thumbnail}
                assert seq.current.is_none() && seq.previous.is_none() && seq.dispose_region.is_none()
                assert seq.raw_frame_buffer.len() == 0
                assert match seq.dispose {{ .Background => true, _ => false }}
                assert seq.inner.source == .None && seq.inner.reader == .Some({10+i})
                assert match seq.inner.state.color_type {{ .Rgb8 => true, _ => false }}
                for visit in 0u64..2u64 {{
                    let attr = {APNG}animation_attributes<u8>(mut seq.inner)
                    let plays: u32 = match attr {{
                        .Some(a) => match a.loop_count {{
                            .Infinite => 0u32,
                            .Finite {{ field0: n }} => {{
                                assert n != 0u32
                                n
                            }}
                        }},
                        _ => {{ assert false }}
                    }}
                    assert plays == {count}u32
                }}
                assert seq.inner.reader == .Some({10+i})
            }},
            _ => {{ assert false }}
        }}
    }}
}}""")
    yield "        info\n    }\n}"
    yield from tests
    for i, reason in ((8, "DimensionError"), (9, "InsufficientMemory")):
        yield f"""
test "png sequence {reason}" {{
    let d = fresh({i})
    let other = fresh({i})
    provide {{ {LAYERS} }} {{
        let result = try {PREFIX}apng<u8>(move d)
        assert match result {{
            .Err(e) => match e.value {{
                .Limits {{ field0: l }} => match l.kind {{ .{reason} => true, _ => false }},
                _ => false
            }},
            _ => false
        }}
        let attr = {APNG}animation_attributes<u8>(mut other)
        assert attr.is_none() && other.source == .None && other.reader == .None
    }}
}}"""


@unittest.skipUnless(installed(), "requires pinned image, rustc and native Blood")
class ApngSequence(unittest.TestCase):
    def test_sequence_and_attributes(self):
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
                'default = ["rayon", "default-formats"]', 'default = ["png"]'
            ))
            with (source / "src/codecs/png.rs").open("a") as out:
                out.write(EXTRA)
            rows = oracle(root / "oracle", source)
            self.assertEqual(len(rows), 5)
            port = root / "port"
            subprocess.run([*CLI, source / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            funcs = {item["name"]: item for item in report["functions"]}
            for name in (PREFIX + "apng", APNG + "read_sequence_data", APNG + "animation_attributes"):
                self.assertIsNone(funcs[name]["todo"], name)
            self.assertIn(APNG + "read_sequence_data", funcs[PREFIX + "apng"]["calls"])
            for name in (PREFIX + "open_another", PREFIX + "open_twice", APNG + "aliased_reader",
                         APNG + "late_error", APNG + "different_fallback"):
                self.assertTrue(funcs[name]["todo"], name)
            path = port / "apng_test.blood"
            path.write_text("\n".join(cases(rows)))
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db", path.name],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                capture_output=True, text=True,
            )
            output = run.stdout + run.stderr
            self.assertEqual(run.returncode, 0, output[:4000])
            self.assertIn("executed=7 passed=7 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
