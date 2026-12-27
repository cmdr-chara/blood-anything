"""Direct Rust/Blood comparisons for Haar cartesian-product constructors."""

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
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
ITERTOOLS = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", Path.home() / "repos/clones/itertools"))
IMAGEPROC = Path(os.environ.get("BA_IMAGEPROC_CHECKOUT", Path.home() / "repos/clones/imageproc"))

BLOCK_SIZES_SOURCE = '''fn block_sizes(feature_shape: Size<Blocks>, frame_size: Size<Pixels>) -> Vec<Size<Pixels>> {
    (1..frame_size.width / feature_shape.width + 1)
        .cartesian_product(1..frame_size.height / feature_shape.height + 1)
        .map(|(w, h)| Size::new(w, h))
        .collect()
}'''

FEATURE_POSITIONS_SOURCE = '''fn feature_positions(feature_size: Size<Pixels>, frame_size: Size<Pixels>) -> Vec<(u8, u8)> {
    start_positions(feature_size.width, frame_size.width)
        .cartesian_product(start_positions(feature_size.height, frame_size.height))
        .collect()
}'''

FEATURE_SIZE_SOURCE = '''fn feature_size(feature_type: HaarFeatureType, block_size: Size<Pixels>) -> Size<Pixels> {
    let shape = feature_type.shape();
    Size::new(
        shape.width * block_size.width,
        shape.height * block_size.height,
    )
}'''


ENUMERATE_FEATURES_SOURCE = '''pub fn enumerate_haar_features(frame_width: u8, frame_height: u8) -> Vec<HaarFeature> {
    let frame_size = Size::new(frame_width, frame_height);

    let feature_types = [
        HaarFeatureType::TwoRegionHorizontal,
        HaarFeatureType::ThreeRegionHorizontal,
        HaarFeatureType::TwoRegionVertical,
        HaarFeatureType::ThreeRegionVertical,
        HaarFeatureType::FourRegion,
    ];

    feature_types
        .into_iter()
        .flat_map(|feature_type| haar_features_of_type(feature_type, frame_size))
        .collect()
}'''

HAAR_FEATURES_SOURCE = '''fn haar_features_of_type(
    feature_type: HaarFeatureType,
    frame_size: Size<Pixels>,
) -> Vec<HaarFeature> {
    let mut features = Vec::new();

    for block_size in block_sizes(feature_type.shape(), frame_size) {
        for (left, top) in feature_positions(feature_size(feature_type, block_size), frame_size) {
            for &sign in [Sign::Positive, Sign::Negative].iter() {
                features.push(HaarFeature {
                    sign,
                    feature_type,
                    block_size,
                    left,
                    top,
                });
            }
        }
    }

    features
}'''

MODEL_RS = r'''
use itertools::Itertools;
use std::marker::PhantomData;
use std::ops::Range;

#[derive(Copy, Clone)]
struct HaarFeature {
    sign: Sign,
    feature_type: HaarFeatureType,
    block_size: Size<Pixels>,
    left: u8,
    top: u8,
}

#[derive(Copy, Clone)]
enum Sign {
    Positive,
    Negative,
}

#[derive(Copy, Clone)]
enum HaarFeatureType {
    TwoRegionHorizontal,
    ThreeRegionHorizontal,
    TwoRegionVertical,
    ThreeRegionVertical,
    FourRegion,
}

impl HaarFeatureType {
    fn shape(&self) -> Size<Blocks> {
        match *self {
            HaarFeatureType::TwoRegionHorizontal => Size::new(2, 1),
            HaarFeatureType::ThreeRegionHorizontal => Size::new(3, 1),
            HaarFeatureType::TwoRegionVertical => Size::new(1, 2),
            HaarFeatureType::ThreeRegionVertical => Size::new(1, 3),
            HaarFeatureType::FourRegion => Size::new(2, 2),
        }
    }
}

#[derive(Copy, Clone)]
struct Pixels(u8);
#[derive(Copy, Clone)]
struct Blocks(u8);
#[derive(Copy, Clone)]
struct Size<T> {
    width: u8,
    height: u8,
    units: PhantomData<T>,
}

impl<T> Size<T> {
    fn new(width: u8, height: u8) -> Size<T> {
        Size {
            width,
            height,
            units: PhantomData,
        }
    }
}

fn start_positions(inner: u8, outer: u8) -> Range<u8> {
    let upper = if inner > outer { 0 } else { outer - inner + 1 };
    0..upper
}
'''


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
        and (ITERTOOLS / "Cargo.toml").is_file()
        and (IMAGEPROC / "Cargo.toml").is_file()
    )


@unittest.skipUnless(installed(), "requires Blood, pinned rustc, itertools and imageproc checkouts")
class ImageprocHaarProduct(unittest.TestCase):
    def test_haar_product_constructors_match_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        haar = (checkout / "src/haar.rs").read_text()
        for source in [
            BLOCK_SIZES_SOURCE,
            FEATURE_POSITIONS_SOURCE,
            FEATURE_SIZE_SOURCE,
            HAAR_FEATURES_SOURCE,
            ENUMERATE_FEATURES_SOURCE,
        ]:
            self.assertIn(source, haar)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["block_sizes", "feature_positions", "haar_features_of_type", "enumerate_haar_features"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertIsNone(items["morphology__Mask_square"]["todo"], items["morphology__Mask_square"]["todo"])

            oracle_crate = root / "oracle"
            (oracle_crate / "src").mkdir(parents=True)
            (oracle_crate / "Cargo.toml").write_text(
                '[package]\nname="haaroracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(ITERTOOLS.resolve()))} }}\n'
            )
            (oracle_crate / "src/main.rs").write_text(
                MODEL_RS
                + BLOCK_SIZES_SOURCE
                + "\n\n"
                + FEATURE_POSITIONS_SOURCE
                + "\n\n"
                + FEATURE_SIZE_SOURCE
                + "\n\n"
                + HAAR_FEATURES_SOURCE
                + "\n\n"
                + ENUMERATE_FEATURES_SOURCE
                + r'''

fn size_expr(kind: &str, width: u8, height: u8) -> String {
    format!("Size<{kind}> {{ width: {width}u8, height: {height}u8, units: () }}")
}

fn main() {
    println!("namespace baport");
    println!("test \u{22}haar cartesian products\u{22} {{");
    let block_cases = [
        ((2u8, 1u8), (4u8, 3u8)),
        ((3, 2), (5, 4)),
        ((2, 2), (1, 1)),
    ];
    for (case, (shape, frame)) in block_cases.iter().enumerate() {
        let shape_size = Size::<Blocks>::new(shape.0, shape.1);
        let frame_size = Size::<Pixels>::new(frame.0, frame.1);
        let values = block_sizes(shape_size, frame_size);
        println!(
            "    let bs{case} = block_sizes({}, {})",
            size_expr("Blocks", shape.0, shape.1),
            size_expr("Pixels", frame.0, frame.1)
        );
        println!("    assert bs{case}.len() == {}", values.len());
        for (index, value) in values.iter().enumerate() {
            println!("    assert bs{case}[{index}].width == {}u8", value.width);
            println!("    assert bs{case}[{index}].height == {}u8", value.height);
        }
    }

    let position_cases = [
        ((2u8, 1u8), (4u8, 3u8)),
        ((3, 2), (5, 4)),
        ((4, 4), (2, 2)),
    ];
    for (case, (feature, frame)) in position_cases.iter().enumerate() {
        let values = feature_positions(Size::<Pixels>::new(feature.0, feature.1), Size::<Pixels>::new(frame.0, frame.1));
        println!(
            "    let fp{case} = feature_positions({}, {})",
            size_expr("Pixels", feature.0, feature.1),
            size_expr("Pixels", frame.0, frame.1)
        );
        println!("    assert fp{case}.len() == {}", values.len());
        for (index, value) in values.iter().enumerate() {
            println!("    assert fp{case}[{index}].0 == {}u8", value.0);
            println!("    assert fp{case}[{index}].1 == {}u8", value.1);
        }
    }

    let feature_cases = [
        (HaarFeatureType::TwoRegionHorizontal, (3u8, 2u8), "TwoRegionHorizontal"),
        (HaarFeatureType::TwoRegionVertical, (2, 3), "TwoRegionVertical"),
        (HaarFeatureType::ThreeRegionHorizontal, (4, 2), "ThreeRegionHorizontal"),
        (HaarFeatureType::ThreeRegionVertical, (4, 4), "ThreeRegionVertical"),
        (HaarFeatureType::FourRegion, (2, 2), "FourRegion"),
        (HaarFeatureType::FourRegion, (1, 0), "FourRegion"),
    ];
    for (case, (feature_type, frame, variant)) in feature_cases.iter().enumerate() {
        let frame_size = Size::<Pixels>::new(frame.0, frame.1);
        let values = haar_features_of_type(*feature_type, frame_size);
        println!("    {{ let ft{case}: HaarFeatureType = .{variant}");
        println!(
            "      let hf{case} = haar_features_of_type(ft{case}, {})",
            size_expr("Pixels", frame.0, frame.1)
        );
        println!("      assert hf{case}.len() == {}", values.len());
        for (index, value) in values.iter().enumerate() {
            println!("      assert match hf{case}[{index}].feature_type {{ .{variant} => true, _ => false }}");
            let positive = matches!(value.sign, Sign::Positive);
            println!(
                "      assert match hf{case}[{index}].sign {{ .Positive => {}, .Negative => {} }}",
                if positive { "true" } else { "false" },
                if positive { "false" } else { "true" }
            );
            println!("      assert hf{case}[{index}].left == {}u8", value.left);
            println!("      assert hf{case}[{index}].top == {}u8", value.top);
            println!("      assert hf{case}[{index}].block_size.width == {}u8", value.block_size.width);
            println!("      assert hf{case}[{index}].block_size.height == {}u8", value.block_size.height);
        }
        println!("    }}");
    }
    for (case, width, height) in [(0u8, 2u8, 2u8), (1u8, 3u8, 2u8), (2u8, 4u8, 3u8)] {
        let values = enumerate_haar_features(width, height);
        println!("    let enum{case} = enumerate_haar_features({width}u8, {height}u8)");
        println!("    assert enum{case}.len() == {}", values.len());
        let mut indexes: Vec<usize> = (0..values.len().min(8)).collect();
        for extra in [values.len() / 2, values.len().saturating_sub(1)] {
            if extra < values.len() && !indexes.contains(&extra) {
                indexes.push(extra);
            }
        }
        for index in indexes {
            let value = values[index];
            println!("      assert enum{case}[{index}].left == {}u8", value.left);
            println!("      assert enum{case}[{index}].top == {}u8", value.top);
            println!("      assert enum{case}[{index}].block_size.width == {}u8", value.block_size.width);
            println!("      assert enum{case}[{index}].block_size.height == {}u8", value.block_size.height);
            let positive = matches!(value.sign, Sign::Positive);
            println!(
                "      assert match enum{case}[{index}].sign {{ .Positive => {}, .Negative => {} }}",
                if positive { "true" } else { "false" },
                if positive { "false" } else { "true" }
            );
        }
    }
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=oracle_crate,
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            (port / "haar_test.blood").write_text(oracle.stdout)

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "haar-check.db", "."],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "haar_test.blood", "--engine", "native", "--db", root / "haar-native.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
