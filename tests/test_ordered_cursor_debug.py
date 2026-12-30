"""Debug output of map and vector cursors reflects their remaining sequence."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

SOURCE = r'''
use std::collections::BTreeMap;

#[derive(Debug)]
pub struct OuterIter<'a> { pub iter: std::collections::btree_map::Iter<'a, String, u32> }
#[derive(Debug)]
pub struct OuterKeys<'a> { pub iter: std::collections::btree_map::Keys<'a, String, u32> }
#[derive(Debug)]
pub struct OuterValues<'a> { pub iter: std::collections::btree_map::Values<'a, String, u32> }
#[derive(Debug)]
pub struct OuterIntoIter { pub iter: std::collections::btree_map::IntoIter<String, u32> }
#[derive(Debug)]
pub struct OuterIntoValues { pub iter: std::collections::btree_map::IntoValues<String, u32> }

#[derive(Debug)]
pub struct Groups<T> { pub buffer: Vec<std::vec::IntoIter<T>> }

pub fn show<T: std::fmt::Debug>(groups: &Groups<T>) -> String {
    format!("{groups:?}")
}
pub fn direct(groups: &Groups<u32>) -> String { show(groups) }
pub fn indirect(groups: &Groups<u32>) -> String { direct(groups) }
pub fn cursor(items: &std::vec::IntoIter<u32>) -> String {
    format!("{items:?}")
}

fn input() -> BTreeMap<String, u32> {
    let mut map = BTreeMap::new();
    map.insert("z".to_string(), 3);
    map.insert("a\n".to_string(), 2);
    map
}

pub fn debug_iter() -> String {
    let map = input();
    let mut iter = map.iter();
    iter.next();
    format!("{:?}", OuterIter { iter })
}
pub fn debug_keys() -> String {
    let map = input();
    let mut iter = map.keys();
    iter.next();
    format!("{:?}", OuterKeys { iter })
}
pub fn debug_values() -> String {
    let map = input();
    format!("{:?}", OuterValues { iter: map.values() })
}
pub fn debug_into_iter() -> String {
    let mut iter = input().into_iter();
    iter.next_back();
    format!("{:?}", OuterIntoIter { iter })
}
pub fn debug_into_values() -> String {
    format!("{:?}", OuterIntoValues { iter: input().into_values() })
}

#[derive(Debug)]
pub struct OuterCell<'a> {
    pub iter: std::collections::btree_map::Iter<'a, String, std::cell::Cell<u8>>,
}
pub fn debug_bad_cell() -> String {
    let mut map = BTreeMap::new();
    map.insert("x".to_string(), std::cell::Cell::new(1u8));
    format!("{:?}", OuterCell { iter: map.iter() })
}

#[derive(Clone)]
pub struct Plain(pub u8);
#[derive(Debug)]
pub struct Handwritten(pub u8);
impl Clone for Handwritten {
    fn clone(&self) -> Self { Handwritten(self.0 + 1) }
}
#[derive(Debug)]
pub struct OuterHandwritten<'a> {
    pub iter: std::collections::btree_map::Iter<'a, String, Handwritten>,
}
pub fn debug_bad_handwritten() -> String {
    let mut map = BTreeMap::new();
    map.insert("x".to_string(), Handwritten(1));
    format!("{:?}", OuterHandwritten { iter: map.iter() })
}
'''

RUNNER = r'''
extern crate sample;
fn main() {
    println!("{}", sample::debug_iter());
    println!("{}", sample::debug_keys());
    println!("{}", sample::debug_values());
    println!("{}", sample::debug_into_iter());
    println!("{}", sample::debug_into_values());
    let mut first = vec![99u32, 3, 5].into_iter();
    first.next();
    println!("{}", sample::cursor(&first));
    let groups = sample::Groups { buffer: vec![first, vec![].into_iter(), vec![7].into_iter()] };
    println!("{}", sample::indirect(&groups));
}
'''


def installed():
    return shutil.which("rustc") and shutil.which("blood")


@unittest.skipUnless(installed(), "requires rustc and Blood")
class OrderedCursorDebug(unittest.TestCase):
    def test_remaining_cursor_debug_matches_rust(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            port = root / "port"
            source.write_text(SOURCE)
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            blocked = {f["name"]: f["todo"] for f in report["functions"] if f["todo"]}
            self.assertIsNotNone(blocked.get("debug_bad_cell"))
            self.assertIsNotNone(blocked.get("debug_bad_handwritten"))
            for name in ("debug_iter", "debug_keys", "debug_values", "debug_into_iter", "debug_into_values"):
                self.assertIn(name, report["symbols"])
            derived = {f["name"]: f["todo"] for f in report["derived"]}
            for name in (
                "OuterIter__a__fmt_debug", "OuterKeys__a__fmt_debug", "OuterValues__a__fmt_debug",
                "OuterIntoIter_fmt_debug", "OuterIntoValues_fmt_debug",
            ):
                self.assertIn(name, derived)
                self.assertIsNone(derived[name])

            subprocess.run(
                ["rustc", "+nightly-2026-10-01", "--crate-type", "rlib", "--crate-name", "sample", source, "-o", root / "libsample.rlib"],
                check=True, capture_output=True,
            )
            runner = root / "runner.rs"
            runner.write_text(RUNNER)
            subprocess.run(
                ["rustc", "+nightly-2026-10-01", runner, "--extern", f"sample={root / 'libsample.rlib'}", "-o", root / "runner"],
                check=True, capture_output=True,
            )
            oracle = subprocess.check_output([root / "runner"], text=True).splitlines()
            self.assertEqual(len(oracle), 7)
            quoted = [json.dumps(line, ensure_ascii=False) for line in oracle]
            behavior = f'''namespace baport
test "ordered cursor debug oracle" {{
    assert debug_iter() == {quoted[0]}
    assert debug_keys() == {quoted[1]}
    assert debug_values() == {quoted[2]}
    assert debug_into_iter() == {quoted[3]}
    assert debug_into_values() == {quoted[4]}
    let remaining: Vec<u32> = [3, 5]
    assert cursor(remaining) == {quoted[5]}
    let groups = Groups<u32> {{ buffer: [[3, 5], [], [7]] }}
    assert show<u32>(groups) == {quoted[6]}
    assert show__u32(groups) == {quoted[6]}
    assert direct(groups) == {quoted[6]}
    assert indirect(groups) == {quoted[6]}
    let direct = OuterIter {{ iter: BaSeqCursor<(str, u32)> {{ items: [("x", 7)] }} }}
    assert OuterIter__a__fmt_debug(direct) == "OuterIter {{ iter: [(\\"x\\", 7)] }}"
    let keys = OuterKeys {{ iter: BaSeqCursor<str> {{ items: ["k"] }} }}
    assert OuterKeys__a__fmt_debug(keys) == "OuterKeys {{ iter: [\\"k\\"] }}"
    let values = OuterValues {{ iter: BaSeqCursor<u32> {{ items: [8] }} }}
    assert OuterValues__a__fmt_debug(values) == "OuterValues {{ iter: [8] }}"
}}
'''
            (port / "behavior.blood").write_text(behavior)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port, env=env, text=True, capture_output=True,
            )
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])
            tested = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, text=True, capture_output=True,
            )
            self.assertEqual(tested.returncode, 0, tested.stdout + tested.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", tested.stdout)


if __name__ == "__main__":
    unittest.main()
