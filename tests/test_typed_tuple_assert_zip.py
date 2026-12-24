import json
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


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedTupleAssertZipTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_assert_eq_and_chars_zip_differentially(self):
        source = self.root / "hamming.rs"
        source.write_text("""
pub fn hamming_distance_str(a: &str, b: &str) -> u64 {
    assert_eq!(
        a.len(),
        b.len(),
        "Strings must have the same length for Hamming distance calculation"
    );
    a.chars()
        .zip(b.chars())
        .filter(|(ch_a, ch_b)| ch_a != ch_b)
        .count() as u64
}
pub fn hamming_binary(n: i32) -> u64 {
    hamming_distance_str("1101", "1111").wrapping_add((n % 2) as u64)
}
fn pos(n: i32, m: i32) -> i32 { let r = n % m; if r < 0 { r + m } else { r } }
pub fn hamming_unicode(n: i32) -> u64 {
    let kind = pos(n, 4);
    let a = match kind {
        0 => "ßxα",
        1 => "abcd",
        2 => "dcba",
        _ => "",
    };
    let b = match kind {
        0 => "ßyα",
        1 => "abcd",
        2 => "abcd",
        _ => "",
    };
    hamming_distance_str(a, b)
}
""")
        report, items = self.translate(source, self.root / "hamming_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["hamming_binary", "hamming_unicode"])
        self.assertEqual(report["verified_samples"], 64)
        self.assertIsNone(items["hamming_distance_str"]["todo"])

    def test_real_pigeonhole_if_let_tuple_differentially(self):
        source = self.root / "pigeonhole.rs"
        source.write_text("""
fn pos(n: i32, m: i32) -> i32 { let r = n % m; if r < 0 { r + m } else { r } }
pub fn pigeonhole_sort(array: &mut [i32]) {
    if let (Some(min), Some(max)) = (array.iter().min(), array.iter().max()) {
        let holes_range: usize = (max - min + 1) as usize;
        let mut holes = vec![0; holes_range];
        let mut holes_repeat = vec![0; holes_range];
        for i in array.iter() {
            let index = *i - min;
            holes[index as usize] = *i;
            holes_repeat[index as usize] += 1;
        }
        let mut index = 0;
        for i in 0..holes_range {
            while holes_repeat[i] > 0 {
                array[index] = holes[i];
                index += 1;
                holes_repeat[i] -= 1;
            }
        }
    }
}
pub fn pigeonhole_real(n: i32) -> i32 {
    let mut array = [pos(n, 7), 3, 1, 3, 0, 5];
    pigeonhole_sort(&mut array);
    let mut hash = array.len() as i32;
    for value in &array { hash = hash.wrapping_mul(10).wrapping_add(*value); }
    hash
}
""")
        report, items = self.translate(source, self.root / "pigeon_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["pigeonhole_real"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["pigeonhole_sort"]["todo"])

    def test_real_sudoku_tuple_destructuring_differentially(self):
        source = self.root / "sudoku.rs"
        source.write_text("""
pub fn sudoku_solver(board: &[[u8; 9]; 9]) -> Option<[[u8; 9]; 9]> {
    let mut solver = SudokuSolver::new(*board);
    if solver.solve() { Some(solver.board) } else { None }
}
struct SudokuSolver { board: [[u8; 9]; 9] }
impl SudokuSolver {
    fn new(board: [[u8; 9]; 9]) -> SudokuSolver { SudokuSolver { board } }
    fn find_empty_cell(&self) -> Option<(usize, usize)> {
        for row in 0..9 {
            for column in 0..9 {
                if self.board[row][column] == 0 { return Some((row, column)); }
            }
        }
        None
    }
    fn is_value_valid(&self, coordinates: (usize, usize), value: u8) -> bool {
        let (row, column) = coordinates;
        for current_column in 0..9 {
            if self.board[row][current_column] == value { return false; }
        }
        for current_row in 0..9 {
            if self.board[current_row][column] == value { return false; }
        }
        let start_row = row / 3 * 3;
        let start_column = column / 3 * 3;
        for current_row in start_row..start_row + 3 {
            for current_column in start_column..start_column + 3 {
                if self.board[current_row][current_column] == value { return false; }
            }
        }
        true
    }
    fn solve(&mut self) -> bool {
        let empty_cell = self.find_empty_cell();
        if let Some((row, column)) = empty_cell {
            for value in 1..=9 {
                if self.is_value_valid((row, column), value) {
                    self.board[row][column] = value;
                    if self.solve() { return true; }
                    self.board[row][column] = 0;
                }
            }
        } else {
            return true;
        }
        false
    }
}
pub fn sudoku_real(n: i32) -> u64 {
    let mut board = [
        [5, 3, 0, 0, 7, 0, 0, 0, 0],
        [6, 0, 0, 1, 9, 5, 0, 0, 0],
        [0, 9, 8, 0, 0, 0, 0, 6, 0],
        [8, 0, 0, 0, 6, 0, 0, 0, 3],
        [4, 0, 0, 8, 0, 3, 0, 0, 1],
        [7, 0, 0, 0, 2, 0, 0, 0, 6],
        [0, 6, 0, 0, 0, 0, 2, 8, 0],
        [0, 0, 0, 4, 1, 9, 0, 0, 5],
        [0, 0, 0, 0, 8, 0, 0, 7, 9],
    ];
    let Some(solved) = sudoku_solver(&board) else { return 0; };
    let mut hash = 0u64;
    for row in &solved {
        for value in row { hash = hash.wrapping_mul(10).wrapping_add(*value as u64); }
    }
    hash.wrapping_add((n % 2) as u64)
}
""")
        report, items = self.translate(source, self.root / "sudoku_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["sudoku_real"])
        self.assertEqual(report["verified_samples"], 32)
        self.assertIsNone(items["sudoku_solver"]["todo"])

    def test_irrefutable_tuple_if_let_still_rejected(self):
        source = self.root / "irrefutable.rs"
        source.write_text("""
pub fn irrefutable_if(pair: (i32, i32)) -> i32 {
    if let (a, b) = pair { a + b } else { 0 }
}
""")
        output = self.root / "irrefutable_port"
        subprocess.run([*CLI, source, output], check=True)
        report = json.loads((output / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        self.assertEqual(items["irrefutable_if"]["todo"], "irrefutable tuple condition")


if __name__ == "__main__":
    unittest.main()
