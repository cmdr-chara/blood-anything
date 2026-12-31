"""Run BRIEF and oriented FAST with and without host entropy."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import IMAGEPROC, ROOT, installed
from test_imageproc_unsafe_mutable_methods import CICP
from test_quicksort3_rand_range import TESTRNG, blood_test, translate
from test_rand_free_random_range import LCG_LAYER
from test_rand_semantic_binding import function_todos


ORACLE = "mod scripted {\n" + TESTRNG + "}\n" + r'''
use imageproc::binary_descriptors::brief::{brief, TestPair};
use imageproc::corners::oriented_fast;
use imageproc::image::GrayImage;
use imageproc::point::Point;
use rand_distr::{Distribution, Normal};

fn main() {
    let data = (0u32..40 * 40).map(|i| (i * 73 + i * i * 19) as u8).collect();
    let image = GrayImage::from_raw(40, 40, data).unwrap();
    let points = [Point::new(17, 21)];
    scripted::reset(3900000000);
    // Generate the optional input from a script. Run the pinned library
    // itself to compute the bits from the same accepted pairs.
    let mut rng = scripted::rng();
    let dist = Normal::new(16.0f32, 6.6).unwrap();
    let mut pairs = Vec::new();
    while pairs.len() < 128 {
        let coords: [u32; 4] = std::array::from_fn(|_| dist.sample(&mut rng) as u32);
        if coords.iter().all(|&x| x < 31) {
            let [x, y, a, b] = coords;
            pairs.push(TestPair { p0: Point::new(x, y), p1: Point::new(a, b) });
        }
    }
    let bits = brief(&image, &points, 128, Some(&pairs)).unwrap().0[0].bits[0];
    println!("{} {} {}", bits as u64, bits >> 64, scripted::count());
    for threshold in [Some(71), None] {
        let corners = oriented_fast(&image, threshold, 12, 4, Some(99));
        println!("{}", corners.len());
        for c in corners {
            println!("{} {} {} {}", c.corner.x, c.corner.y, c.corner.score.to_bits(), c.orientation.to_bits());
        }
    }
}
'''


def cases(output):
    rows = iter(output.splitlines())
    lo, hi, count = next(rows).split()
    yield "namespace baport"
    yield LCG_LAYER
    yield f'''
test "pinned feature detectors" {{
    let data: Vec<u8> = []
    for i in 0u32..1600u32 {{
        data.push(((i * 73u32 + i * i * 19u32) % 256u32).to_u8())
    }}
    let image = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{
        width: 40u32, height: 40u32, _phantom: (), color: {CICP}, data: move data
    }}
    provide {{ LcgRandom, BaFfi }} {{
        let points: Vec<Point<u32>> = [Point<u32> {{ x: 17u32, y: 21u32 }}]
        let result = try brief(image, points[..], 128u64, Option<Vec<TestPair>>.None)
        match result {{
            .Ok(output) => {{
                assert output.1.len() == 128u64
                assert output.0[0].bits[0] == ({lo}u64, {hi}u64)
                let again = try brief(image, points[..], 128u64, Option<Vec<TestPair>>.Some(output.1.clone()))
                assert match again {{
                    .Ok(second) => second.0[0].bits[0] == output.0[0].bits[0],
                    .Err(_) => false
                }}
            }},
            .Err(_) => {{ assert false }}
        }}
        assert RandAudit.draws() == {count}u64
'''
    for index, threshold in enumerate(("Option<u8>.Some(71u8)", "Option<u8>.None")):
        size = int(next(rows))
        name = f"corners{index}"
        yield f"        let {name} = oriented_fast(image, {threshold}, 12u64, 4u32, Option<u64>.Some(99u64))"
        yield f"        assert {name}.len() == {size}u64"
        for j in range(size):
            x, y, score, angle = next(rows).split()
            yield f"        assert {name}[{j}].corner.x == {x}u32 && {name}[{j}].corner.y == {y}u32"
            yield f"        assert {name}[{j}].corner.score.to_bits() == {score}u32"
            yield f"        assert {name}[{j}].orientation.to_bits() == {angle}u32"
    yield f"        assert RandAudit.draws() == {count}u64"
    yield "    }\n}"


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocDistributions(unittest.TestCase):
    def test_feature_detectors(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        self.assertEqual(subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=checkout, text=True
        ).strip(), pinned["image-rs/imageproc"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            todos = function_todos(translate(checkout / "Cargo.toml", port))
            for name in ("binary_descriptors::brief::brief", "corners::oriented_fast"):
                self.assertIsNone(todos[name], todos[name])
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(ORACLE)
            (root / "Cargo.toml").write_text(f'''
[package]
name = "imageproc-distributions"
version = "0.1.0"
edition = "2021"
[dependencies]
rand = "=0.10.5"
rand_distr = "=0.6.0"
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
''')
            oracle = subprocess.run(["cargo", "run", "--quiet", "--offline"], cwd=root,
                                    text=True, capture_output=True, timeout=300)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            test = port / "detectors_test.blood"
            test.write_text("\n".join(cases(oracle.stdout)) + "\n")
            native = blood_test(port, root / "native.db", test.name)
            self.assertEqual(native.returncode, 0, (native.stdout + native.stderr)[:2000])
            self.assertIn("executed=1 passed=1", native.stdout)
