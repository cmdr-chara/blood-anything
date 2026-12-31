"""Successor iteration and the point order of imageproc's disk mask."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


ROOT = Path(__file__).resolve().parents[1]
IMAGEPROC = Path(os.environ.get("BA_IMAGEPROC_CHECKOUT", Path.home() / "repos/clones/imageproc"))

CASES = """
pub fn count(start: Option<u32>, limit: u32) -> u32 {
    let source = std::iter::successors(start, |&i| {
        if i >= limit { return None; }
        Some(i + 1)
    });
    let first = source.clone().map(|i| i).sum::<u32>();
    let second = source.map(|i| 2 * i).sum::<u32>();
    first + second
}
pub fn residual() -> u32 {
    let source = std::iter::successors(Some(253u8), |&i| Some(i.checked_add(1)?));
    source.map(|i| u32::from(i)).sum::<u32>()
}
pub fn moved(n: u32) -> u32 {
    let source = std::iter::successors(Some(0u32), move |&i| {
        if i >= n { None } else { Some(i + 1) }
    });
    source.map(|i| i).sum::<u32>()
}
pub fn mutable() -> u32 {
    let mut counter = 0u32;
    let source = std::iter::successors(Some(0u32), |&i| {
        counter += 1;
        if counter == 3 { None } else { Some(i + 1) }
    });
    source.map(|i| i).sum::<u32>()
}
"""

MODEL = """
#[derive(Clone, Copy)] pub struct Point<T> {pub x: T, pub y: T}
impl<T> Point<T> {
    fn new(x: T, y: T) -> Self { Self {x, y} }
}
pub struct Mask {pub elements: Vec<Point<i16>>}
impl Mask {
    fn new(elements: Vec<Point<i16>>) -> Self { Self {elements} }
"""

ORACLE = """
fn main() {
    for radius in [0u8, 1, 2, 3, 5, 8, 16, 127, 255] {
        let mask = Mask::disk(radius);
        let mut digest = 0u64;
        for point in &mask.elements {
            digest = digest.wrapping_mul(65599).wrapping_add((point.x + 255) as u64);
            digest = digest.wrapping_mul(65599).wrapping_add((point.y + 255) as u64);
        }
        println!("{} {} {}", radius, mask.elements.len(), digest);
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned Rust toolchain")
class Successors(unittest.TestCase):
    def run_port(self, root, source, check, accepted, rejected=()):
        path = root / "input.rs"
        path.write_text(source)
        port = root / "port"
        subprocess.run([*CLI, path, port], check=True)
        report = json.loads((port / "translation.json").read_text())
        reasons = {item["name"]: item["todo"] for item in report["functions"]}
        for name in accepted:
            self.assertIsNone(reasons[name], reasons)
        for name in rejected:
            self.assertIsNotNone(reasons[name], name)
        (port / "cursor_test.blood").write_text("namespace baport\n" + check)
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        subprocess.run(["blood", "check", "--all-errors"], cwd=port, check=True, env=env)
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "cursor_test.blood"],
            cwd=port, capture_output=True, text=True, env=env,
        )
        output = result.stdout + result.stderr
        self.assertEqual(result.returncode, 0, output[-1500:])
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

    def test_clone_and_capture(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.run_port(Path(tmp), CASES, """
test "successor snapshots" {
    assert count(.None, 42) == 0
    assert count(.Some(4), 2) == 12
    assert count(.Some(2), 5) == 42
    assert residual() == 762
}
""", ["count", "residual"], ["moved", "mutable"])

    @unittest.skipUnless((IMAGEPROC / "Cargo.toml").is_file(), "requires imageproc checkout")
    def test_disk(self):
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=IMAGEPROC, text=True)
        self.assertEqual(actual.strip(), pinned["image-rs/imageproc"])
        morphology = (IMAGEPROC / "src/morphology.rs").read_text()
        # Copy the exact method and replace only the storage constructor.
        begin = morphology.index("    pub fn disk(")
        end = morphology.index("\n    }", begin) + len("\n    }")
        source = MODEL + morphology[begin:end] + "\n}\n"
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            oracle = root / "oracle.rs"
            oracle.write_text(source + ORACLE)
            binary = root / "oracle"
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", oracle, "-o", binary], check=True)
            rows = subprocess.check_output([binary], text=True).splitlines()
            assertions = []
            for row in rows:
                radius, length, digest = row.split()
                assertions.append(f"""
    let mask{radius} = Mask_disk({radius}u8)
    assert mask{radius}.elements.len() == {length}
    let hash{radius} = 0u64
    for p in mask{radius}.elements {{
        hash{radius} = hash{radius}.wrapping_mul(65599).wrapping_add((p.x + 255).to_u64())
        hash{radius} = hash{radius}.wrapping_mul(65599).wrapping_add((p.y + 255).to_u64())
    }}
    assert hash{radius} == {digest}u64
""")
            self.run_port(root, source, 'test "disk" {\n' + "".join(assertions) + "}\n", ["Mask_disk"])
