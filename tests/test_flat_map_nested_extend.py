import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


LIB_RS = r"""
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Pair {
    pub x: i16,
    pub y: i16,
}

impl Pair {
    pub fn new(x: i16, y: i16) -> Pair {
        Pair { x, y }
    }
}

pub fn stored_map_extend(output: &mut Vec<u8>, input: &[u8]) {
    let iter = input.iter().copied().map(|x| x + 1);
    output.extend(iter);
}

pub fn nested_ranges<T: Copy>(scale: i16, tag: T) -> (Vec<Pair>, T) {
    let mut out = Vec::new();
    let points = (-1i16..=1).flat_map(|y| {
        ((y - scale)..=(y + scale)).map(move |x| Pair::new(x, y))
    });
    out.extend(points);
    (out, tag)
}

pub fn tagged(scale: i16, tag: u32) -> (Vec<Pair>, u32) {
    nested_ranges(scale, tag)
}

pub fn delayed_range(mut start: i16) -> Vec<i16> {
    let mut out = Vec::new();
    let points = (start..=2).flat_map(|y| (0..=y).map(move |x| x + y));
    start = 50;
    out.extend(points);
    out.push(start);
    out
}

pub struct Special;
impl Iterator for Special {
    type Item = i16;
    fn next(&mut self) -> Option<i16> { None }
    fn flat_map<U, F>(self, _: F) -> std::iter::FlatMap<Self, U, F>
    where U: IntoIterator, F: FnMut(i16) -> U {
        panic!("custom flat_map")
    }
}

pub fn custom() -> Vec<i16> {
    let mut out = Vec::new();
    out.extend(Special.flat_map(|y| (0..=y).map(move |x| x + y)));
    out
}

pub fn nested_effect(scale: i16, log: &mut Vec<i16>) -> Vec<i16> {
    let mut out = Vec::new();
    let points = (0i16..=2).flat_map(|y| {
        log.push(y);
        (y..=(y + scale)).map(move |x| x + y)
    });
    out.extend(points);
    out
}

pub fn nested_move_capture(scale: i16) -> Vec<i16> {
    let mut out = Vec::new();
    let points = (0i16..=1).flat_map(move |y| (y..=(y + scale)).map(move |x| x));
    out.extend(points);
    out
}

pub fn nested_noncopy() -> Vec<String> {
    let mut out = Vec::new();
    let points = (0i16..=1).flat_map(|y| (0i16..=1).map(move |_| y.to_string()));
    out.extend(points);
    out
}
"""

ORACLE = r"""
fn main() {
    let mut stored = vec![9u8];
    flatprobe::stored_map_extend(&mut stored, &[1, 2]);
    assert_eq!(stored, vec![9, 2, 3]);
    assert_eq!(flatprobe::delayed_range(1), vec![1, 2, 2, 3, 4, 50]);
    assert!(std::panic::catch_unwind(flatprobe::custom).is_err());
    for scale in [-1i16, 0, 1, 3] {
        let (flat, tag) = flatprobe::tagged(scale, 17);
        assert_eq!((flat.clone(), tag), flatprobe::nested_ranges(scale, 17u32));
        for call in ["nested_ranges<u32>", "nested_ranges__u32", "tagged"] {
            println!("test \"{call} at {scale}\" {{");
            println!("    let result = {call}({scale}i16, 17u32)");
            println!("    assert result.1 == {tag}u32");
            println!("    assert result.0.len() == {}", flat.len());
            for (index, pair) in flat.iter().enumerate() {
                println!("    assert result.0[{index}].x == {}i16", pair.x);
                println!("    assert result.0[{index}].y == {}i16", pair.y);
            }
            println!("}}");
        }
    }
    let mut log = Vec::new();
    let effect = flatprobe::nested_effect(1, &mut log);
    assert_eq!(effect, vec![0, 1, 2, 3, 4, 5]);
    assert_eq!(log, vec![0, 1, 2]);
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class FlatMapNestedExtend(unittest.TestCase):
    def test_nested_flat_map_extend_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text("""[package]
name = "flatprobe"
version = "0.1.0"
edition = "2021"
""")
            (crate / "src/lib.rs").write_text(LIB_RS)
            (crate / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=crate, capture_output=True, text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            subprocess.run([*CLI, crate / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["stored_map_extend"]["todo"], items["stored_map_extend"]["todo"])
            self.assertIsNone(items["nested_ranges"]["todo"], items["nested_ranges"]["todo"])
            self.assertIsNone(items["tagged"]["todo"])
            self.assertTrue(items["delayed_range"]["todo"])
            self.assertEqual(items["custom"]["todo"], "flat_map dispatch")
            self.assertTrue(
                items["nested_effect"]["todo"].startswith("iterator source std::iter::Map<"),
                items["nested_effect"]["todo"],
            )
            self.assertEqual(items["nested_move_capture"]["todo"], "flat_map extend closure capture")
            self.assertEqual(items["nested_noncopy"]["todo"], "flat_map extend iterator item")

            (port / "flat_nested_test.blood").write_text('''namespace baport

test "flat_map nested iterator extend" {
    let stored: Vec<u8> = [9u8]
    stored_map_extend(mut stored, [1u8, 2u8])
    assert stored == [9u8, 2u8, 3u8]
}
''' + oracle.stdout)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            result = json.loads(check.stdout)
            self.assertTrue(result["ok"])
            self.assertEqual(result["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "flat_nested_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("picked=13 executed=13 passed=13 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
