"""Direct Rust/Blood comparison for imageproc Mask::diamond."""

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

MASK_DIAMOND_SOURCE = '''pub fn diamond(radius: u8) -> Self {
        let cap = 1 + 2 * usize::from(radius) * (usize::from(radius) + 1);
        let mut elements = Vec::with_capacity(cap);
        let radius = i16::from(radius);
        let points = (-radius..=radius)
            .flat_map(|y| ((y.abs() - radius)..=(radius - y.abs())).map(move |x| Point::new(x, y)));
        elements.extend(points);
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
class ImageprocMaskDiamond(unittest.TestCase):
    def test_mask_diamond_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        morphology = (checkout / "src/morphology.rs").read_text()
        self.assertIn(MASK_NEW_SOURCE, morphology)
        self.assertIn(MASK_DIAMOND_SOURCE, morphology)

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
            self.assertIsNone(items["morphology__Mask_diamond"]["todo"], items["morphology__Mask_diamond"]["todo"])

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
                + MASK_DIAMOND_SOURCE.replace("\n        ", "\n            ").replace("\n    }", "\n        }")
                + "\n}\n\n"
                + r'''
fn main() {
    println!("namespace baport");
    println!("test \u{22}mask diamond\u{22} {{");
    for radius in [0u8, 1, 2, 5] {
        let mask = Mask::diamond(radius);
        println!("    let mask{radius} = morphology__Mask_diamond({radius}u8)");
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


if __name__ == "__main__":
    unittest.main()
