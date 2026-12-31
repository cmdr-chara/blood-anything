import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = """
#[derive(Clone)]
pub struct Point { pub x: f64, pub y: f64 }
impl Point {
    pub fn new(x: f64, y: f64) -> Point { Point { x, y } }
    pub fn euclidean_distance(&self, other: &Point) -> f64 {
        ((self.x - other.x).powi(2) + (self.y - other.y).powi(2)).sqrt()
    }
}
pub fn ramer_douglas_peucker(points: &[Point], epsilon: f64) -> Vec<Point> {
    if points.len() < 3 { return points.to_vec() }
    let mut dmax = 0.0;
    let mut index = 0;
    let end = points.len() - 1;
    for i in 1..end {
        let d = perpendicular_distance(&points[i], &points[0], &points[end]);
        if d > dmax { index = i; dmax = d; }
    }
    if dmax > epsilon {
        let mut results = ramer_douglas_peucker(&points[..=index], epsilon);
        results.pop();
        results.extend(ramer_douglas_peucker(&points[index..], epsilon));
        results
    } else {
        vec![points[0].clone(), points[end].clone()]
    }
}
fn perpendicular_distance(p: &Point, a: &Point, b: &Point) -> f64 {
    let num = (b.y - a.y) * p.x - (b.x - a.x) * p.y + b.x * a.y - b.y * a.x;
    let den = a.euclidean_distance(b);
    num.abs() / den
}
pub struct Tile { pub left: i32, pub right: i32 }
fn tile_tail(values: &[Tile]) -> &[Tile] { values }
fn store_tail<'a>(values: &'a [Tile], out: &mut &'a [Tile]) { *out = values }
pub fn escape_through_call(values: &[Tile]) -> &[Tile] {
    tile_tail(&values[1..])
}
pub fn escape_through_out(values: &[Tile]) -> usize {
    let mut kept: &[Tile] = &[];
    store_tail(&values[1..], &mut kept);
    kept.len()
}
pub fn borrowed_iter_len(values: &[Tile]) -> usize {
    values[..=1].iter().len()
}
pub fn nonclone_slice_sum(values: &[Tile]) -> i32 {
    if values.len() < 2 { return 0 }
    values[..=1].len() as i32 + values[1..].len() as i32 + values[0].left + values[1].right
}
pub fn probe(n: u64) -> i64 {
    let count = (n % 9) as usize;
    let mut points = Vec::new();
    for i in 0..count {
        let x = i as f64;
        let y = ((i * i + (n % 5) as usize) % 5) as f64;
        points.push(Point::new(x, y));
    }
    let epsilon = if n % 2 == 0 { 0.6 } else { 3.0 };
    let out = ramer_douglas_peucker(&points, epsilon);
    let mut acc = out.len() as i64;
    for p in out {
        acc = (acc * 31 + (p.x * 16.0) as i64) % 1000003;
        acc = (acc * 31 + (p.y * 16.0) as i64) % 1000003;
    }
    acc
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class NonCopySliceViews(unittest.TestCase):
    def test_recursive_noncopy_slices(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        source = root / "ramer.rs"
        source.write_text(SOURCE)
        oracle = root / "oracle.rs"
        oracle.write_text(SOURCE + """
fn main() {
    let one = vec![Point::new(1.0, 2.0)];
    let out = ramer_douglas_peucker(&one, 0.5);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].x, 1.0);
    assert_eq!(out[0].y, 2.0);
    let triangle = vec![Point::new(0.0, 0.0), Point::new(1.0, 2.0), Point::new(2.0, 0.0)];
    assert_eq!(ramer_douglas_peucker(&triangle, 3.0).len(), 2);
    assert_eq!(ramer_douglas_peucker(&triangle, 0.5).len(), 3);
    let degenerate = vec![Point::new(1.0, 1.0), Point::new(2.0, 3.0), Point::new(1.0, 1.0)];
    assert_eq!(ramer_douglas_peucker(&degenerate, 0.5).len(), 2);
    let tiles = vec![Tile { left: 7, right: 11 }, Tile { left: 13, right: 17 }, Tile { left: 19, right: 23 }];
    assert_eq!(nonclone_slice_sum(&tiles), 7 + 17 + 2 + 2);
    assert_eq!(nonclone_slice_sum(&tiles[..1]), 0);
    assert_eq!(borrowed_iter_len(&tiles), 2);
}
""")
        binary = root / "oracle"
        subprocess.run(["rustc", f"+{TOOLCHAIN}", oracle, "-o", binary], check=True)
        subprocess.run([binary], check=True, capture_output=True)

        port = root / "port"
        subprocess.run([*CLI, source, port, "--verify", "--edges", "--count", "32"], check=True)
        report = json.loads((port / "translation.json").read_text())
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        self.assertIsNone(todos["ramer_douglas_peucker"])
        self.assertIsNone(todos["nonclone_slice_sum"])
        self.assertIn("non-Copy slice element", todos["escape_through_call"])
        self.assertIn("non-Copy slice element", todos["escape_through_out"])
        self.assertIn("non-Copy slice element", todos["borrowed_iter_len"])
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], 32)
        subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check.db"], cwd=port, check=True)
        (port / "noncopy_slice_test.blood").write_text("""
namespace baport
test "recursive non-copy slice views" {
    let one: Vec<Point> = [Point_new(1.0, 2.0)]
    let single = ramer_douglas_peucker(one, 0.5)
    assert single.len() == 1
    assert single[0].x == 1.0
    assert single[0].y == 2.0
    let triangle: Vec<Point> = [Point_new(0.0, 0.0), Point_new(1.0, 2.0), Point_new(2.0, 0.0)]
    assert ramer_douglas_peucker(triangle, 3.0).len() == 2
    assert ramer_douglas_peucker(triangle, 0.5).len() == 3
    let degenerate: Vec<Point> = [Point_new(1.0, 1.0), Point_new(2.0, 3.0), Point_new(1.0, 1.0)]
    assert ramer_douglas_peucker(degenerate, 0.5).len() == 2
    let tiles: Vec<Tile> = [Tile { left: 7, right: 11 }, Tile { left: 13, right: 17 }, Tile { left: 19, right: 23 }]
    assert nonclone_slice_sum(tiles) == 28
    assert nonclone_slice_sum(tiles[..1]) == 0
}
""")
        if os.name == "nt":
            fixture = port / "noncopy_slice_test.blood"
            if "BaFfi" in (port / "module.blood").read_text():
                code = fixture.read_text()
                fixture.write_text(code.replace('test "recursive non-copy slice views" {', 'test "recursive non-copy slice views" {\n    provide { BaFfi } {', 1).rstrip() + "}\n")
        env = os.environ.copy()
        env["BLOOD_NO_VERDICT_CACHE"] = "1"
        subprocess.run(["blood", "test", "--engine", "native", "--db", root / "native.db"], cwd=port, check=True, env=env)

    def test_real_crate_ramer(self):
        checkout = Path(os.environ.get("THEALGORITHMS_CHECKOUT", "/home/ubuntu/repos/clones/Rust"))
        if not (checkout / "Cargo.toml").is_file():
            self.skipTest("pinned TheAlgorithms checkout unavailable")
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        oracle = root / "oracle"
        (oracle / "src").mkdir(parents=True)
        (oracle / "Cargo.toml").write_text(f"""
[package]
name = "ramer-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
the_algorithms_rust = {{ path = {str(checkout)!r} }}
""")
        (oracle / "src/main.rs").write_text("""
use the_algorithms_rust::geometry::{ramer_douglas_peucker, Point};
fn main() {
    let polygon = vec![
        Point::new(0.0, 0.0), Point::new(1.0, 0.0), Point::new(2.0, 0.0),
        Point::new(2.0, 1.0), Point::new(2.0, 2.0), Point::new(1.0, 2.0),
        Point::new(0.0, 2.0), Point::new(0.0, 1.0),
    ];
    let out = ramer_douglas_peucker(&polygon, 0.7);
    let xy: Vec<(f64, f64)> = out.iter().map(|p| (p.x, p.y)).collect();
    assert_eq!(xy, vec![(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0), (0.0, 1.0)]);
}
""")
        subprocess.run(["cargo", f"+{TOOLCHAIN}", "run", "-q"], cwd=oracle, check=True)

        port = root / "port"
        subprocess.run([*CLI, checkout / "Cargo.toml", port], check=True)
        report = json.loads((port / "translation.json").read_text())
        item = next(item for item in report["functions"] if item["name"] == "ramer_douglas_peucker")
        self.assertIsNone(item["todo"])
        subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check.db"], cwd=port, check=True)
        (port / "ramer_real_test.blood").write_text("""
namespace baport
test "real crate ramer polygon" {
    let polygon: Vec<Point> = [
        geometry__point__Point_new(0.0, 0.0), geometry__point__Point_new(1.0, 0.0), geometry__point__Point_new(2.0, 0.0),
        geometry__point__Point_new(2.0, 1.0), geometry__point__Point_new(2.0, 2.0), geometry__point__Point_new(1.0, 2.0),
        geometry__point__Point_new(0.0, 2.0), geometry__point__Point_new(0.0, 1.0)
    ]
    let out = ramer_douglas_peucker(polygon, 0.7)
    assert out.len() == 5
    assert out[0].x == 0.0
    assert out[0].y == 0.0
    assert out[1].x == 2.0
    assert out[1].y == 0.0
    assert out[2].x == 2.0
    assert out[2].y == 2.0
    assert out[3].x == 0.0
    assert out[3].y == 2.0
    assert out[4].x == 0.0
    assert out[4].y == 1.0
}
""")
        if "BaFfi" in item["needs"]:
            fixture = port / "ramer_real_test.blood"
            code = fixture.read_text()
            fixture.write_text(code.replace('test "real crate ramer polygon" {', 'test "real crate ramer polygon" {\n    provide { BaFfi } {', 1).rstrip() + "}\n")
        env = os.environ.copy()
        env["BLOOD_NO_VERDICT_CACHE"] = "1"
        subprocess.run(["blood", "test", "--engine", "native", "--db", root / "native.db", "-k", "real crate ramer"], cwd=port, check=True, env=env)


if __name__ == "__main__":
    unittest.main()
