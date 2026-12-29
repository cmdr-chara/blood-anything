"""Direct Rust/Blood comparison for imageproc Mask::square."""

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

MASK_NEW_SOURCE = '''fn new(elements: Vec<Point<i16>>) -> Self {
        assert!(elements.len() <= (511 * 511) as usize);
        debug_assert!(
            elements
                .iter()
                .tuple_windows()
                .all(|(a, b)| { if a.y == b.y { a.x < b.x } else { a.y < b.y } })
        );
        Self { elements }
    }'''

MASK_SQUARE_SOURCE = '''pub fn square(radius: u8) -> Self {
        let radius = i16::from(radius);
        let range = -radius..=radius;
        let elements = range
            .clone()
            .cartesian_product(range)
            .map(|(y, x)| Point::new(x, y))
            .collect();
        Self::new(elements)
    }'''

MODEL_RS = r'''
use itertools::Itertools;

#[derive(Copy, Clone)]
struct Point<T> {
    x: T,
    y: T,
}

impl<T> Point<T> {
    fn new(x: T, y: T) -> Point<T> {
        Point::<T> { x, y }
    }
}

struct Mask {
    elements: Vec<Point<i16>>,
}

impl Mask {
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
class ImageprocMaskSquare(unittest.TestCase):
    def test_mask_square_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        morphology = (checkout / "src/morphology.rs").read_text()
        self.assertIn(MASK_NEW_SOURCE, morphology)
        self.assertIn(MASK_SQUARE_SOURCE, morphology)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["morphology__Mask_new"]["todo"], items["morphology__Mask_new"]["todo"])
            self.assertIsNone(items["morphology__Mask_square"]["todo"], items["morphology__Mask_square"]["todo"])

            oracle_crate = root / "oracle"
            (oracle_crate / "src").mkdir(parents=True)
            (oracle_crate / "Cargo.toml").write_text(
                '[package]\nname="maskoracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(ITERTOOLS.resolve()))} }}\n'
            )
            (oracle_crate / "src/main.rs").write_text(
                MODEL_RS
                + "    "
                + MASK_NEW_SOURCE.replace("\n        ", "\n            ").replace("\n    }", "\n        }")
                + "\n\n    "
                + MASK_SQUARE_SOURCE.replace("\n        ", "\n            ").replace("\n    }", "\n        }")
                + "\n}\n\n"
                + r'''
fn main() {
    println!("namespace baport");
    println!("test \u{22}mask square\u{22} {{");
    for radius in [0u8, 1, 2, 5] {
        let mask = Mask::square(radius);
        println!("    let mask{radius} = morphology__Mask_square({radius}u8)");
        println!("    assert mask{radius}.elements.len() == {}", mask.elements.len());
        for (index, point) in mask.elements.iter().enumerate() {
            println!("    assert mask{radius}.elements[{index}].x == {}i16", point.x);
            println!("    assert mask{radius}.elements[{index}].y == {}i16", point.y);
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
            (port / "mask_test.blood").write_text(oracle.stdout)

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "mask-check.db", "."],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "mask_test.blood", "--engine", "native", "--db", root / "mask-native.db"],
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


MASK_IMAGE_MODEL_RS = r'''
use itertools::Itertools;
use std::ops::Sub;

#[derive(Copy, Clone)]
struct Point<T> {
    x: T,
    y: T,
}

impl<T> Point<T> {
    fn new(x: T, y: T) -> Point<T> {
        Point::<T> { x, y }
    }
}

impl Point<u8> {
    fn to_i16(&self) -> Point<i16> {
        Point::new(i16::try_from(self.x).unwrap(), i16::try_from(self.y).unwrap())
    }
}

impl Point<u32> {
    fn to_i16(&self) -> Point<i16> {
        Point::new(i16::try_from(self.x).unwrap(), i16::try_from(self.y).unwrap())
    }
}

impl Sub for Point<i16> {
    type Output = Self;
    fn sub(self, other: Point<i16>) -> Point<i16> {
        Point::new(self.x - other.x, self.y - other.y)
    }
}

struct Mask {
    elements: Vec<Point<i16>>,
}

impl Mask {
'''


@unittest.skipUnless(installed(), "requires Blood, pinned rustc, itertools and imageproc checkouts")
class ImageprocMaskFromImage(unittest.TestCase):
    def test_mask_from_image_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        morphology = (checkout / "src/morphology.rs").read_text()
        start = morphology.index("pub fn from_image")
        end = morphology.index("\n    fn new(", start)
        from_image_source = morphology[start:end].strip()
        self.assertIn("enumerate_pixels()", from_image_source)
        self.assertIn(MASK_NEW_SOURCE, morphology)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["morphology__Mask_from_image"]["todo"], items["morphology__Mask_from_image"]["todo"])
            generated = (port / "port.blood").read_text()
            body = generated[generated.index("pub fn morphology__Mask_from_image"):]
            conversion = body.index("let baEnumeratedPixel")
            filtering = body.index("if !(")
            self.assertLess(conversion, filtering)

            oracle_crate = root / "oracle"
            (oracle_crate / "src").mkdir(parents=True)
            (oracle_crate / "Cargo.toml").write_text(
                '[package]\nname="maskimageoracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(ITERTOOLS.resolve()))} }}\n'
                f'imageproc={{ path={json.dumps(str(checkout))}, default-features=false }}\n'
            )
            adjusted_new = MASK_NEW_SOURCE.replace("\n        ", "\n            ").replace("\n    }", "\n        }")
            adjusted_from = from_image_source.replace("\n        ", "\n            ").replace("\n    }", "\n        }")
            (oracle_crate / "src/main.rs").write_text(
                MASK_IMAGE_MODEL_RS
                + "    "
                + adjusted_new
                + "\n\n    "
                + adjusted_from
                + "\n}\n\n"
                + r'''
use imageproc::image::{GrayImage, Luma};

fn blood_u8s(values: &[u8]) -> String {
    values.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}
fn print_case(case: usize, width: u32, height: u32, center_x: u8, center_y: u8, data: &[u8]) {
    let image = GrayImage::from_vec(width, height, data.to_vec()).unwrap();
    let mask = Mask::from_image(&image, center_x, center_y);
    println!(
        "    let input{case} = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{ width: {width}u32, height: {height}u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .Bt709, luminance: .Constant }}, data: [{}] }}",
        blood_u8s(image.as_raw())
    );
    println!("    let mask{case} = morphology__Mask_from_image(input{case}, {center_x}u8, {center_y}u8)");
    println!("    assert mask{case}.elements.len() == {}u64", mask.elements.len());
    for (index, point) in mask.elements.iter().enumerate() {
        println!("    assert mask{case}.elements[{index}].x == {}i16", point.x);
        println!("    assert mask{case}.elements[{index}].y == {}i16", point.y);
    }
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}mask from image enumerated filtering\u{22} {{");
    print_case(0, 0, 0, 0, 0, &[]);
    print_case(1, 0, 2, 1, 1, &[]);
    print_case(2, 3, 0, 2, 1, &[]);
    print_case(3, 1, 1, 0, 0, &[0]);
    print_case(4, 1, 1, 1, 1, &[7]);
    print_case(5, 2, 2, 1, 1, &[0, 3, 4, 0]);
    print_case(6, 4, 3, 2, 5, &[1, 0, 0, 2, 0, 3, 0, 0, 4, 0, 5, 0]);
    print_case(7, 3, 2, 200, 3, &[0, 9, 0, 8, 0, 7]);
    println!("}}");

    let wide = GrayImage::from_vec(512, 1, vec![0u8; 512]).unwrap();
    assert!(std::panic::catch_unwind(|| {
        Mask::from_image(&wide, 0, 0)
    }).is_err());
}
''')
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=oracle_crate,
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            (port / "mask_from_image_test.blood").write_text(oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "mask_from_image_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )

            (port / "mask_width_panic_test.blood").write_text(
                """namespace baport
test \"wide masks trap\" {
    let input = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> { width: 512u32, height: 1u32, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb { primaries: .SRgb, transfer: .Bt709, luminance: .Constant }, data: [""" + ", ".join(["0u8"] * 512) + """] }
    let _ = morphology__Mask_from_image(input, 0u8, 0u8)
}
"""
            )
            trapped = subprocess.run(
                ["blood", "test", "mask_width_panic_test.blood", "--engine", "native", "--db", root / "panic.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            panic_output = trapped.stdout + trapped.stderr
            self.assertNotEqual(trapped.returncode, 0, panic_output)
            self.assertIn("blood trap:", panic_output)




if __name__ == "__main__":
    unittest.main()
