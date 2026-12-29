"""Differential proof for the pinned image FlatSamples::to_vec body."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text())[1]
IMAGE_ENV = os.environ.get("BA_IMAGE_CHECKOUT")
IMAGE = Path(IMAGE_ENV) if IMAGE_ENV else None
SOURCES = json.loads((ROOT / "benchmarks/sources.json").read_text())["image-rs/image"]


def installed():
    return IMAGE is not None and IMAGE.exists() and shutil.which("blood") and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


def array_witness(n, clone_from):
    clone = f"    fn clone_from(mut arg0: [u8; {n}], arg1: [u8; {n}]) -> () {{ arg0 = arg1 }}\n" if clone_from else ""
    return f'''impl BaTrait_std_marker_Copy for [u8; {n}] {{
    fn copy_value(value: [u8; {n}]) -> [u8; {n}] {{ value }}
}}
impl BaTrait_std_clone_Clone for [u8; {n}] {{
{clone}    fn clone_op(value: [u8; {n}]) -> [u8; {n}] {{ value }}
}}
impl BaTrait_std_convert_AsRef<[u8]> for [u8; {n}] {{
    fn as_ref_T(value: [u8; {n}]) -> [u8] {{ value }}
}}
'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageFlatSamplesToVec(unittest.TestCase):
    def test_flat_samples_to_vec_matches_rust(self):
        revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=IMAGE, text=True).strip()
        self.assertEqual(revision, SOURCES)
        source = (IMAGE / "src/images/flat.rs").read_text()
        self.assertIn("samples: self.samples.as_ref().to_vec()", source)
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(f'''[package]
name = "flat-samples-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
image = {{ path = {json.dumps(str(IMAGE))}, default-features = false }}
''')
            (oracle / "src/main.rs").write_text(r'''use image::{ColorType, FlatSamples};
use image::flat::SampleLayout;
fn main() {
    let input = FlatSamples {
        samples: [1u8, 2, 3],
        layout: SampleLayout {
            channels: 1,
            channel_stride: 1,
            width: 3,
            width_stride: 1,
            height: 1,
            height_stride: 3,
        },
        color_hint: Some(ColorType::Rgb8),
    };
    let out = input.to_vec::<u8>();
    assert_eq!(out.samples, vec![1, 2, 3]);
    assert_eq!(out.layout.width, 3);
    assert_eq!(out.layout.height_stride, 3);
    assert_eq!(out.color_hint, Some(ColorType::Rgb8));

    let empty = FlatSamples {
        samples: [0u8; 0],
        layout: SampleLayout {
            channels: 1,
            channel_stride: 1,
            width: 0,
            width_stride: 1,
            height: 0,
            height_stride: 0,
        },
        color_hint: None,
    };
    let out = empty.to_vec::<u8>();
    assert!(out.samples.is_empty());
    assert_eq!(out.layout.width, 0);
    assert_eq!(out.color_hint, None);
}
''')
            run = subprocess.run(["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], cwd=oracle, capture_output=True, text=True, timeout=600)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)

            port = root / "port"
            translated = subprocess.run([*CLI, IMAGE / "Cargo.toml", port], capture_output=True, text=True, timeout=600)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["images::flat::FlatSamples::<Buffer>::to_vec"]["todo"])
            blood = (port / "port.blood").read_text()
            self.assertIn("fn as_ref_T(arg0: Self) -> T from { arg0 }", blood)
            clone_from = "    fn clone_from(mut arg0: Self, arg1: Self) -> ()\n" in blood
            witnesses = array_witness(3, clone_from) + array_witness(0, clone_from)
            (port / "flat_samples_test.blood").write_text(f'''namespace baport
{witnesses}
fn input(samples: [u8; 3]) -> FlatSamples_2<[u8; 3]> {{
    FlatSamples_2<[u8; 3]> {{
        samples: samples,
        layout: SampleLayout {{ channels: 1u8, channel_stride: 1u64, width: 3u32, width_stride: 1u64, height: 1u32, height_stride: 3u64 }},
        color_hint: .Some(ColorType.Rgb8),
    }}
}}
fn empty_input(samples: [u8; 0]) -> FlatSamples_2<[u8; 0]> {{
    FlatSamples_2<[u8; 0]> {{
        samples: samples,
        layout: SampleLayout {{ channels: 1u8, channel_stride: 1u64, width: 0u32, width_stride: 1u64, height: 0u32, height_stride: 0u64 }},
        color_hint: .None,
    }}
}}
test "flat samples to vec" {{
    let direct_generic = images__flat__FlatSamples_Buffer__to_vec<[u8; 3], u8>(input([1u8, 2u8, 3u8]))
    assert direct_generic.samples == [1u8, 2u8, 3u8]
    assert direct_generic.layout.width == 3u32
    assert direct_generic.layout.height_stride == 3u64
    assert match direct_generic.color_hint {{ .Some(color) => match color {{ .Rgb8 => true, _ => false }}, .None => false }}
    let empty = images__flat__FlatSamples_Buffer__to_vec<[u8; 0], u8>(empty_input([]))
    assert empty.samples.len() == 0u64
    assert empty.layout.width == 0u32
    assert match empty.color_hint {{ .Some(color) => false, .None => true }}
}}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."], cwd=port, env=env, capture_output=True, text=True, timeout=600)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(["blood", "test", "flat_samples_test.blood", "--engine", "native", "--db", root / "native.db"], cwd=port, env=env, capture_output=True, text=True, timeout=600)
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)

if __name__ == "__main__":
    unittest.main()
