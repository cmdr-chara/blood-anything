import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]


class VecEditTest(unittest.TestCase):
    def translate(self, source, *symbols):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        rust = Path(tmp.name) / "edits.rs"
        rust.write_text(source)
        port = rust.parent / "port"
        flags = ["--verify", "--edges", "--count", "40"] if symbols else []
        subprocess.run([*CLI, rust, port, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=port, check=True)
        report = json.loads((port / "translation.json").read_text())
        self.assertCountEqual(report["verified_symbols"], symbols)
        self.assertEqual(report["verified_samples"], 40 * len(symbols))
        if symbols:
            self.assertEqual(report["blocked"], 0)
        return port, {f["rust"]: f["todo"] for f in report["functions"]}

    def test_field_and_index_order(self):
        port, _ = self.translate("""
pub struct Row { pub data: Vec<u32> }
pub fn edit(row: &mut Row, i: usize) -> u32 {
    let value = row.data.remove(i);
    row.data.insert(0, value);
    value
}
pub fn fields(seed: u32) -> u32 {
    let mut row = Row { data: vec![1, 2, 3] };
    let old = edit(&mut row, (seed % 3) as usize);
    row.data.insert(row.data.len(), row.data[1]);
    old * 10000 + row.data[0] * 1000 + row.data[1] * 100
        + row.data[2] * 10 + row.data[3]
}
pub fn indexed(seed: u32) -> u32 {
    let mut rows = vec![Row { data: vec![1, 2] }, Row { data: vec![3, 4] }];
    let mut order = 0u32;
    let mut which = (seed % 2) as usize;
    rows[{ order += 1; which }].data.insert(
        { order *= 3; which = 1 - which; 1 },
        { order += 2; order }
    );
    let old = rows[{ order *= 2; which }].data.remove({ order += 1; 0 });
    order * 10000 + old * 1000 + rows[0].data[0] * 100
        + rows[1].data[0] * 10 + rows[1 - which].data[1]
}
pub fn insert_at(row: &mut Row, at: usize) { row.data.insert(at, 7); }
""", "fields", "indexed")
        (port / "bounds.blood").write_text("""namespace baport
test "append at length" {
    let row = Row { data: [1, 2] }
    insert_at(mut row, 2)
    assert edit(mut row, 2) == 7 && row.data[0] == 7
}
test "remove at length" {
    let row = Row { data: [1, 2] }
    let ignored = edit(mut row, 2)
}
test "insert past length" {
    let row = Row { data: [1, 2] }
    insert_at(mut row, 3)
}
""")
        result = subprocess.run(["blood", "test"], cwd=port, capture_output=True, text=True)
        output = result.stdout + result.stderr
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("passed=1 failed=2", output, output)
        self.assertIn("assertion_failed", output, output)

    def test_owned_elements(self):
        port, _ = self.translate("""
pub struct Entry { pub tag: String, pub values: Vec<u32> }
pub struct Store { pub entries: Vec<Entry> }
pub fn take_text(v: &mut Vec<String>, n: usize) -> String { v.remove(n) }
pub fn put_text(v: &mut Vec<String>, n: usize, s: String) { v.insert(n, s); }
pub fn transfer(a: &mut Store, b: &mut Store, n: usize) {
    let mut owned = a.entries.remove(n);
    owned.values.push(8);
    b.entries.insert(b.entries.len(), owned);
}
pub fn owned(seed: u32) -> u32 {
    let mut a = Store { entries: vec![
        Entry { tag: "ab".to_string(), values: vec![3] },
        Entry { tag: "xyz".to_string(), values: vec![5] }] };
    let mut b = Store { entries: Vec::new() };
    transfer(&mut a, &mut b, (seed % 2) as usize);
    let mut strings = vec!["alpha".to_string(), "beta".to_string()];
    let mut text = take_text(&mut strings, (seed % 2) as usize);
    text.push('x');
    put_text(&mut strings, 1, text);
    a.entries[0].values[0] * 100000 + b.entries[0].values[0] * 10000
        + b.entries[0].values[1] * 1000 + b.entries[0].tag.len() as u32 * 100
        + strings[0].len() as u32 * 10 + strings[1].len() as u32
}
""", "owned")
        (port / "owned.blood").write_text("""namespace baport
test "removed text moves back into a different position" {
    let names: Vec<str> = ["one", "two", "three"]
    let name = take_text(mut names, 1)
    put_text(mut names, 0, name)
    assert names.len() == 3
    assert names[0] == "two" && names[1] == "one" && names[2] == "three"
}
""")
        subprocess.run(["blood", "test"], cwd=port, check=True)

    def test_unsupported_places_and_elements(self):
        _, todos = self.translate("""
pub struct Row { pub data: Vec<u32> }
pub fn make() -> Row { Row { data: vec![3] } }
pub fn temporary() -> u32 { make().data.remove(0) }
pub fn cell(v: &mut Vec<std::cell::Cell<u32>>) { v.remove(0); }
pub fn borrowed(v: &mut Vec<&u32>) { v.remove(0); }
pub fn deque(v: &mut std::collections::VecDeque<u32>) -> Option<u32> { v.remove(0) }
""")
        self.assertIn("vector edit receiver", todos["temporary"])
        self.assertIn("vector edit", todos["borrowed"])
        self.assertIn("vector edit", todos["cell"])
        self.assertIn("VecDeque", todos["deque"])


if __name__ == "__main__":
    unittest.main()
