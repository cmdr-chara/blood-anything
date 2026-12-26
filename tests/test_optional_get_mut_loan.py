import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

SOURCE = r"""
pub struct Entry { pub value: u64 }
impl Entry {
    pub fn add(&mut self, n: u64) { self.value += n; }
    pub fn get(&self) -> &u64 { &self.value }
}
pub struct Bag<T> { pub items: Vec<T> }
impl<T> Bag<T> {
    pub fn at_mut(&mut self, at: usize) -> Option<&mut T> { self.items.get_mut(at) }
}
pub fn replace_in_place<T>(bag: &mut Bag<T>, at: usize, value: T) {
    if let Some(x) = bag.at_mut(at) { *x = value; }
}
pub fn replace_len<T>(mut bag: Bag<T>, at: usize, value: T) -> usize {
    if let Some(x) = bag.at_mut(at) { *x = value; }
    bag.items.len()
}
pub struct Entries { pub items: Vec<Entry> }
impl Entries {
    pub fn at_mut(&mut self, at: usize) -> Option<&mut Entry> { self.items.get_mut(at) }
}
pub fn consume_entry(mut bag: Entries, at: usize) -> u64 {
    if let Some(x) = bag.at_mut(at) { x.add(7); }
    bag.items[0].value
}
pub fn indexed_write(seed: u64) -> u64 {
    let mut bag = Bag { items: vec![3u64, 4, 5] };
    replace_in_place(&mut bag, (seed % 5) as usize, 8);
    bag.items[0] * 100 + bag.items[1] * 10 + bag.items[2]
}
pub fn index_effects(seed: u64) -> u64 {
    let mut bag = Entries { items: vec![Entry{value: 9}, Entry{value: 3}] };
    let mut log = 0;
    if let Some(x) = bag.at_mut({ log += 1; (seed % 4) as usize }) {
        x.add(7);
        log += 2;
    } else { log += 4; }
    log * 10000 + bag.items[0].value * 100 + bag.items[1].value
}
pub fn owner_overlap(mut bag: Entries, at: usize) -> u64 {
    if let Some(x) = bag.at_mut(at) {
        x.add(1);
        bag.items[0].value
    } else {
        0
    }
}
pub fn rebinding_escape(mut bag: Entries, at: usize) -> u64 {
    if let Some(x) = bag.at_mut(at) {
        let y = x;
        y.add(1);
    }
    bag.items[0].value
}
pub struct Sparse { pub items: Vec<Option<Entry>> }
impl Sparse {
    pub fn sparse_mut(&mut self, at: usize) -> Option<&mut Entry> {
        self.items.get_mut(at)?.as_mut()
    }
}
pub fn read_escape<'a>(bag: &'a mut Entries, at: usize) -> Option<&'a u64> {
    if let Some(x) = bag.at_mut(at) { Some(x.get()) } else { None }
}
"""


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup"), "requires Blood and rustup")
class OptionalGetMutLoan(unittest.TestCase):
    def test_forwarded_get_mut_consumed_in_the_caller(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(SOURCE)
            port = root / "port"
            subprocess.run(
                [*CLI, source, port, "--verify", "--edges", "--count", "128"],
                check=True,
            )
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(set(report["verified_symbols"]), {"indexed_write", "index_effects"})
            items = {item["name"]: item for item in report["functions"]}
            for name in (
                "Entry_add",
                "Entry_get",
                "Bag_T__at_mut",
                "replace_in_place",
                "replace_len",
                "Entries_at_mut",
                "consume_entry",
            ):
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["owner_overlap"]["todo"], "mutable loan owner overlap")
            self.assertEqual(items["rebinding_escape"]["todo"], "mutable loan binding escape")
            self.assertEqual(items["Sparse_sparse_mut"]["todo"], "mutable loan projection")
            self.assertEqual(items["read_escape"]["todo"], "mutable loan escape")

            generated = "\n".join(path.read_text() for path in port.glob("*.blood"))
            self.assertIn("pub fn Bag_T__at_mut<T>(mut this: Bag<T>, at: u64) -> Option<[T]>", generated)
            self.assertIn("pub fn Entries_at_mut(mut this: Entries, at: u64) -> Option<[Entry]> from { this }", generated)

            (port / "direct_test.blood").write_text(r"""namespace baport

test "optional get_mut loan consumed immediately" {
    let projected = Bag<u64> { items: [3u64, 4u64] }
    if Bag_T__at_mut<u64>(mut projected, 1u64) is .Some(x) { x[0] = 5u64 }
    assert projected.items[1] == 5u64
    if Bag_T__at_mut__u64(mut projected, 0u64) is .Some(y) { y[0] = 6u64 }
    assert projected.items[0] == 6u64
    replace_in_place__u64(mut projected, 0u64, 8u64)
    assert projected.items[0] == 8u64
    let bag = Bag<u64> { items: [3u64] }
    replace_in_place<u64>(mut bag, 0u64, 9u64)
    assert bag.items[0] == 9u64
    let bag2 = Bag<u64> { items: [3u64] }
    replace_in_place<u64>(mut bag2, 1u64, 9u64)
    assert bag2.items[0] == 3u64
    let ebag = Bag<Entry> { items: [Entry { value: 4u64 }] }
    replace_in_place<Entry>(mut ebag, 0u64, Entry { value: 11u64 })
    assert ebag.items[0].value == 11u64
    let owned = Bag<u64> { items: [5u64] }
    assert replace_len<u64>(move owned, 0u64, 8u64) == 1u64
    let entries = Entries { items: [Entry { value: 3u64 }] }
    assert consume_entry(move entries, 0u64) == 10u64
    let entries2 = Entries { items: [Entry { value: 3u64 }] }
    assert consume_entry(move entries2, 1u64) == 3u64
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "native-db"), "test", "--engine", "native", "direct_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1 passed=1 failed=0", runtime.stdout + runtime.stderr)

            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + r"""
fn main() {
    let mut bag = Bag { items: vec![3u64] };
    replace_in_place(&mut bag, 0, 9u64);
    println!("{}", bag.items[0]);
    let mut bag = Bag { items: vec![3u64] };
    replace_in_place(&mut bag, 1, 9u64);
    println!("{}", bag.items[0]);
    let mut ebag = Bag { items: vec![Entry { value: 4 }] };
    replace_in_place(&mut ebag, 0, Entry { value: 11 });
    println!("{}", ebag.items[0].value);
    println!("{}", replace_len(Bag { items: vec![5u64] }, 0, 8u64));
    println!("{}", consume_entry(Entries { items: vec![Entry { value: 3 }] }, 0));
    println!("{}", consume_entry(Entries { items: vec![Entry { value: 3 }] }, 1));
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            self.assertEqual(
                subprocess.check_output([binary], text=True),
                "9\n3\n11\n1\n10\n3\n",
            )

            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors", "port.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
