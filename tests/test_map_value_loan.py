import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from string import Template

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

SOURCE = r"""
use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::ops::{Index, IndexMut};

pub struct Table<T> { pub entries: BTreeMap<String, T> }
impl<T> Table<T> {
    pub fn lookup<Q: ?Sized + Ord>(&mut self, key: &Q) -> Option<&mut T>
    where String: Borrow<Q> {
        self.entries.get_mut(key)
    }
    pub fn required(&mut self, key: &str) -> &mut T {
        self.entries.get_mut(key).unwrap()
    }
}
impl<T> Index<&str> for Table<T> {
    type Output = T;
    fn index(&self, key: &str) -> &T { &self.entries[key] }
}
impl<T> IndexMut<&str> for Table<T> {
    fn index_mut(&mut self, key: &str) -> &mut T {
        self.entries.get_mut(key).expect("missing")
    }
}
pub fn patch<T>(t: &mut Table<T>, key: &str, value: T) {
    if let Some(item) = t.lookup(key) { *item = value; }
}
pub fn write<T>(t: &mut Table<T>, key: &str, value: T) { t[key] = value; }
pub fn caller(t: &mut Table<u64>) {
    patch(t, "a", 17);
    write(t, "é", 19);
    let slot = t.required("c");
    *slot = 23;
}
pub fn sequence(t: &mut Table<u64>, key: &str) -> u64 {
    let mut log = 0;
    t[{ log = log * 10 + 2; key }] = { log = log * 10 + 1; log };
    match t.lookup({log = log * 10 + 3; key}) {
        Some(item) => { *item = log; log }
        None => 0,
    }
}
pub fn by_number<T>(m: &mut BTreeMap<u32, T>, n: u32) -> Option<&mut T> {
    m.get_mut(&n)
}
pub fn by_number_write(m: &mut BTreeMap<u32, u64>, n: u32) {
    if let Some(x) = by_number(m, n) { *x = 4; }
}
pub struct Cell { pub value: u64 }
impl Cell {
    pub fn modify(&mut self) -> Result<(), u8> { self.value += 19; Err(1) }
}
pub fn fallible(t: &mut Table<Cell>, key: &str) -> Result<(), u8> {
    if let Some(item) = t.lookup(key) { item.modify()?; }
    Ok(())
}
pub fn early(t: &mut Table<Cell>, key: &str) -> Result<(), u8> {
    return t.required(key).modify();
}

pub fn overlap(t: &mut Table<u64>) -> usize {
    if let Some(item) = t.lookup("a") { *item = 3; t.entries.len() } else { 0 }
}
pub fn rebound(t: &mut Table<u64>) {
    if let Some(item) = t.lookup("a") { let other = item; *other = 5; }
}
pub fn guarded(t: &mut Table<u64>) {
    match t.lookup("a") { Some(x) if *x == 3 => *x = 8, _ => () }
}
pub fn eager(t: &mut Table<u64>) -> &mut u64 {
    t.entries.get_mut("a").expect({ assert!(false); "bad" })
}
#[derive(PartialOrd, Ord, PartialEq, Eq)]
pub struct Custom;
impl Borrow<Custom> for String {
    fn borrow(&self) -> &Custom { panic!("custom borrow") }
}
pub fn custom(t: &mut Table<u64>) {
    if let Some(x) = t.lookup(&Custom) { *x = 3; }
}
pub struct Droppable;
impl Drop for Droppable { fn drop(&mut self) { panic!("drop") } }
pub fn forbidden(t: &mut Table<Droppable>) {
    if let Some(x) = t.lookup("a") { *x = Droppable; }
}
trait Alternative {
    fn project(&mut self, key: &u32) -> Option<&mut u64>;
}
impl Alternative for BTreeMap<u32, u64> {
    fn project(&mut self, _: &u32) -> Option<&mut u64> { panic!("custom") }
}
pub fn shadow(m: &mut BTreeMap<u32, u64>, n: u32) -> Option<&mut u64> {
    m.project(&n)
}
pub fn fallback<'a>(t: &'a mut Table<u64>, other: &'a mut u64) -> &'a mut u64 {
    t.entries.get_mut("a").unwrap_or(other)
}
"""

MAIN = r"""
fn main() {
    let mut t = Table { entries: BTreeMap::from([("a".into(), 1u64), ("c".into(), 2), ("é".into(), 3)]) };
    *t.lookup("c").unwrap() = 7;
    *t.required("é") = 9;
    *t.index_mut("a") = 4;
    assert!(t.lookup("b").is_none());
    println!("{} {} {}", t["a"], t["c"], t["é"]);
    caller(&mut t);
    println!("{} {} {}", t["a"], t["c"], t["é"]);
    println!("{} {}", sequence(&mut t, "é"), t["é"]);
    let mut m = BTreeMap::from([(3u32, 0u64), (5, 0)]);
    *by_number(&mut m, 3).unwrap() = 11;
    by_number_write(&mut m, 5);
    println!("{} {}", m[&3], m[&5]);
    let mut cells = Table { entries: BTreeMap::from([("a".into(), Cell { value: 1 })]) };
    assert_eq!(fallible(&mut cells, "a"), Err(1));
    assert_eq!(fallible(&mut cells, "b"), Ok(()));
    assert_eq!(early(&mut cells, "a"), Err(1));
    println!("{}", cells["a"].value);
    assert!(std::panic::catch_unwind(move || t["b"] = 2).is_err());
}
"""

DIRECT = r"""
namespace baport

test "project the map value and preserve its key" {
    let t = Table<u64> { entries: [("a", 1u64), ("c", 2u64), ("é", 3u64)] }
    if Table_T__lookup<u64>(mut t, "c") is .Some(x) { x[0].1 = 7 } else { assert false }
    let y = Table_T__required<u64>(mut t, "é")
    y[0].1 = 9
    let z = Table_T__index_mut<u64>(mut t, "a")
    z[0].1 = 4
    assert Table_T__lookup<u64>(mut t, "b") is .None
    assert t.entries[0].1 == $first && t.entries[1].1 == $middle && t.entries[2].1 == $last
    patch<u64>(mut t, "a", 17)
    write<u64>(mut t, "é", 19)
    assert t.entries[0].1 == $patched && t.entries[2].1 == $written
    t.entries[0].1 = 0
    t.entries[2].1 = 0
    patch__u64(mut t, "a", 17)
    write__u64(mut t, "é", 19)
    assert t.entries[0].1 == $patched && t.entries[2].1 == $written
    t.entries[0].1 = 0
    t.entries[2].1 = 0
    caller(mut t)
    assert t.entries[0].1 == $patched && t.entries[1].1 == $required && t.entries[2].1 == $written
    assert sequence(mut t, "é") == $order
    assert t.entries[2].1 == $stored
    assert t.entries.len() == 3
    assert t.entries[0].0 == "a" && t.entries[1].0 == "c" && t.entries[2].0 == "é"
}

test "generic lookup and specialization" {
    let m: Vec<(u32, u64)> = [(3, 0), (5, 0)]
    if by_number<u64>(mut m, 3) is .Some(x) { x[0].1 = 11 }
    if by_number__u64(mut m, 5) is .Some(x) { x[0].1 = 4 }
    assert m[0].1 == $three && m[1].1 == $five
    m[1].1 = 0
    by_number_write(mut m, 5)
    assert m[1].1 == $five
    assert by_number__u64(mut m, 4) is .None
}

test "mutate before propagation and inside return" {
    let cells = Table<Cell> { entries: [("a", Cell { value: 1 })] }
    assert (try fallible(mut cells, "a")) is .Err(BaError0 { value: 1 })
    assert (try fallible(mut cells, "b")) is .Ok(_)
    assert (try early(mut cells, "a")) is .Err(BaError0 { value: 1 })
    assert cells.entries[0].1.value == $final_value
}
"""

NEGATIVE = r"""
namespace baport
test "missing key" {
    let t = Table<u64> { entries: [("a", 1u64), ("c", 2u64)] }
    write<u64>(mut t, "b", 2)
}
"""


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup"), "requires Blood and rustup")
class MapValueLoan(unittest.TestCase):
    def test_map_value_projection(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            status = {f["name"]: f["todo"] for f in report["functions"] + report["instances"]}
            for name in (
                "Table_T__lookup", "Table_T__required", "Table_T__index_mut",
                "patch", "write", "caller", "sequence", "by_number", "by_number_write",
                "patch__u64", "write__u64", "by_number__u64", "fallible", "early",
            ):
                self.assertIsNone(status[name], name)
            for name in (
                "overlap", "rebound", "guarded", "eager", "custom", "forbidden",
                "shadow", "fallback", "Table_T__lookup__u64_Custom",
            ):
                self.assertTrue(status[name], name)

            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + MAIN)
            binary = root / "oracle"
            subprocess.run(
                ["rustc", "+nightly-2026-10-01", "--edition=2024", oracle, "-o", binary],
                check=True,
            )
            rust = subprocess.run([binary], check=True, capture_output=True, text=True)
            keys = (
                "first", "middle", "last", "patched", "required", "written",
                "order", "stored", "three", "five", "final_value",
            )
            expected = dict(zip(keys, rust.stdout.split(), strict=True))
            (port / "direct_test.blood").write_text(Template(DIRECT).substitute(expected))
            (port / "negative_test.blood").write_text(NEGATIVE)

            def blood(db, *args):
                return subprocess.run(
                    ["blood", "--db", root / db, *args],
                    cwd=port,
                    env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                    capture_output=True,
                    text=True,
                )

            check = blood("check-db", "check", "--json", "--all-errors")
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            run = blood("native-db", "test", "--engine", "native", "direct_test.blood")
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn(
                "picked=3 executed=3 passed=3 failed=0 skipped=0 refused=0", run.stdout + run.stderr
            )
            missing = blood("panic-db", "test", "--engine", "native", "negative_test.blood")
            self.assertNotEqual(missing.returncode, 0)
            result = missing.stdout + missing.stderr
            self.assertIn("assertion_failed", result)
            self.assertIn("Table_T__index_mut", result)
            self.assertIn("picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", result)


if __name__ == "__main__":
    unittest.main()
