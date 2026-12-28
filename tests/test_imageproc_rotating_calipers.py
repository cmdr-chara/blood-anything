"""Direct Rust/Blood comparison for imageproc geometry::rotating_calipers."""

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
IMAGEPROC = Path(os.environ.get("BA_IMAGEPROC_CHECKOUT", Path.home() / "repos/clones/imageproc"))

WITNESS = r'''
impl BaTrait_num_ToPrimitive for i32 {
    fn to_f64(arg0: i32) -> Option<f64> { Option<f64>.Some(arg0.to_f64()) }
    fn to_i32(arg0: i32) -> Option<i32> { Option<i32>.Some(arg0) }
    fn to_i16(arg0: i32) -> Option<i16> {
        if arg0 >= -32768i32 && arg0 <= 32767i32 { Option<i16>.Some(arg0.to_i16()) } else { Option<i16>.None }
    }
}
impl BaTrait_num_NumCast for i32 {
    fn baNumCastFromF64(arg0: f64) -> Option<i32> {
        if arg0 >= -2147483648.0f64 && arg0 < 2147483648.0f64 { Option<i32>.Some(arg0.to_i32()) } else { Option<i32>.None }
    }
    fn baNumCastFromUsize(arg0: u64) -> Option<i32> {
        if arg0 < 2147483648u64 { Option<i32>.Some(arg0.to_i32()) } else { Option<i32>.None }
    }
}
'''

SOURCE_NEEDLE = "    edge_angles.dedup();"


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
        and (IMAGEPROC / "Cargo.toml").is_file()
    )


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and imageproc checkout")
class ImageprocRotatingCalipers(unittest.TestCase):
    def test_rotating_calipers_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        self.assertIn(SOURCE_NEEDLE, (checkout / "src/geometry.rs").read_text())

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(
                items["geometry::rotating_calipers"]["todo"],
                items["geometry::rotating_calipers"]["todo"],
            )

            oracle_crate = root / "oracle"
            (oracle_crate / "src").mkdir(parents=True)
            (oracle_crate / "Cargo.toml").write_text(
                '[package]\nname="calipersoracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'imageproc={{ path={json.dumps(str(checkout))}, default-features=false }}\n'
            )
            (oracle_crate / "src/main.rs").write_text(r'''
use imageproc::geometry::{convex_hull, min_area_rect};
use imageproc::point::Point;

fn point(p: Point<i32>) -> String {
    format!("Point<i32> {{ x: {}i32, y: {}i32 }}", p.x, p.y)
}

fn main() {
    println!("namespace baport");
    println!("test \u{22}rotating calipers matches Rust\u{22} {{");
    println!("    provide {{ BaFfi }} {{");
    let cases: Vec<Vec<Point<i32>>> = vec![
        vec![Point::new(0, 0), Point::new(4, 0), Point::new(0, 3)],
        vec![Point::new(0, 0), Point::new(2, 0), Point::new(2, 2), Point::new(0, 2)],
        vec![Point::new(1, 0), Point::new(5, 1), Point::new(4, 4), Point::new(2, 5), Point::new(0, 3)],
        vec![Point::new(0, 0), Point::new(6, 0), Point::new(6, 2), Point::new(3, 1), Point::new(0, 2)],
    ];
    for (case, input) in cases.into_iter().enumerate() {
        let hull = convex_hull(input);
        assert!(hull.len() > 2);
        let expected = min_area_rect(&hull);
        println!("    let hull{}: Vec<Point<i32>> = [{}]", case, hull.iter().copied().map(point).collect::<Vec<_>>().join(", "));
        println!("    let got{} = rotating_calipers<i32>(hull{})", case, case);
        for (index, value) in expected.iter().enumerate() {
            println!("    assert got{}[{}].x == {}i32", case, index, value.x);
            println!("    assert got{}[{}].y == {}i32", case, index, value.y);
        }
    }
    println!("    }}");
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
            (port / "rotating_calipers_test.blood").write_text(oracle.stdout.replace("namespace baport\n", "namespace baport\n" + WITNESS, 1))

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "rotating_calipers_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)

if __name__ == "__main__":
    unittest.main()
