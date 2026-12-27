"""Function pointer calls reading Copy elements during recursive mutation."""

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = ROOT / "skills/blood-anything/scripts/ba.py"

SOURCE = """
pub struct Buffer<T> {
    data: Vec<T>,
}
impl<T: Copy> Buffer<T> {
    pub fn fold(&mut self, idx: usize, depth: usize, merge: fn(T, T) -> T) {
        if depth == 0 { return; }
        self.fold(idx * 2, depth - 1, merge);
        self.fold(idx * 2 + 1, depth - 1, merge);
        self.data[idx] = merge(self.data[idx * 2], self.data[idx * 2 + 1]);
    }
}
pub fn diff(a: i32, b: i32) -> i32 { a - b }
pub fn caller(b: &mut Buffer<i32>) -> i32 {
    b.fold(1, 2, diff);
    b.data[1]
}
pub fn order(items: &mut Vec<i32>, op: fn(i32, i32) -> i32, trace: &mut u32) -> i32 {
    let result = op(
        items[{ *trace = *trace * 10 + 1; 0 }],
        items[{ *trace = *trace * 10 + 2; 1 }],
    );
    items[0] = result;
    result
}
pub fn borrowed<'a>(items: &[&'a i32], op: fn(&'a i32) -> &'a i32) -> &'a i32 {
    op(items[0])
}
"""

RUST = """
fn main() {
    let mut b = Buffer { data: vec![0,0,0,0,12,3,8,4] };
    b.fold(1, 2, diff);
    assert_eq!(b.data[1], 5);
    b.data[4] = 13;
    b.fold(1, 2, diff);
    assert_eq!(b.data[1], 6);
    b.data[6] = 11;
    assert_eq!(caller(&mut b), 3);
    assert_eq!(b.data[1], 3);
    let mut events = 0;
    let mut items = vec![4,6];
    assert_eq!(order(&mut items, diff, &mut events), -2);
    assert_eq!(items[0], -2);
    assert_eq!(events, 12);
}
"""

BLOOD = """
namespace baport
test "recursive function pointer" {
    let b = Buffer<i32> { data: [0,0,0,0,12,3,8,4] }
    Buffer_T__fold<i32>(mut b, 1, 2, diff)
    assert b.data[1] == 5
    b.data[4] = 13
    Buffer_T__fold__i32(mut b, 1, 2, diff)
    assert b.data[1] == 6
    b.data[6] = 11
    assert caller(mut b) == 3
    assert b.data[1] == 3
    let events: u32 = 0
    let items: Vec<i32> = [4,6]
    assert order(mut items, diff, mut events) == -2
    assert items[0] == -2
    assert events == 12
}
"""


class RecursiveMerge(unittest.TestCase):
    def test_indexed_copy_arguments(self):
        with tempfile.TemporaryDirectory() as tmp:
            source, port = Path(tmp) / "probe.rs", Path(tmp) / "port"
            source.write_text(SOURCE + RUST)
            subprocess.run(["rustc", "--edition=2021", source], cwd=tmp, check=True)
            subprocess.run([Path(tmp) / "probe"], check=True)
            source.write_text(SOURCE)
            subprocess.run([sys.executable, CLI, "translate", "--rustc", source, port],
                           check=True, stdout=subprocess.PIPE)
            self.assertIn("TODO borrowed", (port / "port.blood").read_text())
            subprocess.run(["blood", "check", "--json", "--all-errors"], cwd=port,
                           check=True, stdout=subprocess.PIPE)
            (port / "merge_test.blood").write_text(BLOOD)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "merge_test.blood"],
                env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), cwd=port,
                text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            )
            self.assertEqual(result.returncode, 0, result.stdout)
            self.assertIn("executed=1 passed=1", result.stdout)
