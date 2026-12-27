import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = """[package]
name = "{}"
version = "0.1.0"
edition = "2021"
[workspace]
"""

DEP = r"""
pub trait Marker {}
impl Marker for u32 {}
pub trait Rows {
    type Item;
    fn rows(&self) -> &[Self::Item];
}
#[derive(Copy, Clone)]
pub struct Table<T>(pub [T; 2], pub [T; 2]);
impl<T: Marker + Copy> Rows for Table<T> {
    type Item = T;
    fn rows(&self) -> &[T] { &self.1 }
}

pub trait Pick {
    fn pick(&self) -> &u32;
}
pub struct Choice<T>(pub T, pub u32, pub u32);
impl<T: Marker> Pick for Choice<T> {
    fn pick(&self) -> &u32 { &self.1 }
}
impl Pick for Choice<u8> {
    fn pick(&self) -> &u32 { &self.2 }
}
"""

APP = r"""
use dep::{Table, Rows, Choice, Pick};

pub trait Read {
    type Value;
    fn read(&self, at: usize) -> Self::Value;
}
impl<T: Copy> Read for Table<T> where Table<T>: Rows<Item = T> {
    type Value = T;
    fn read(&self, at: usize) -> T { self.rows()[at] }
}

pub fn uncertain<T: Copy>(a: &Choice<T>) -> u32 where Choice<T>: Pick {
    *a.pick()
}

pub fn not_copy<T>(a: &Table<T>) -> usize where Table<T>: Rows<Item = T> {
    a.rows().len()
}

pub fn run(x: u32) -> u32 {
    let mut state = 0;
    let result = { state += 1; Table([9, 8], [state, x]) }
        .read({ state *= 2; 1 });
    result + state
}
"""

ORACLE = r"""
use app::{Read, run};
use dep::{Rows, Table};

fn main() {
    let table = Table([11, 13], [17, 23]);
    for i in 0..2 {
        assert_eq!(table.read(i), table.rows()[i]);
        println!("{} {}", table.read(i), run(table.read(i)));
    }
}
"""


class LocalSharedWitness(unittest.TestCase):
    def test_hidden_bound_on_unique_shared_method(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name, code in [("app", APP), ("dep", DEP)]:
                package = root / name
                (package / "src").mkdir(parents=True)
                (package / "Cargo.toml").write_text(MANIFEST.format(name))
                (package / "src/lib.rs").write_text(code)
            with (root / "app/Cargo.toml").open("a") as manifest:
                manifest.write('[dependencies]\ndep = { path = "../dep" }\n')
            (root / "app/src/main.rs").write_text(ORACLE)
            rust = subprocess.check_output(["cargo", "run", "--quiet"], cwd=root / "app", text=True)
            port = root / "port"
            subprocess.run(
                [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate",
                 "--rustc", root / "app/Cargo.toml", port], check=True, capture_output=True,
            )
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f["todo"] for f in report["functions"] + report["instances"]}
            for name in ("dep__Table_T__read", "dep__Table_T__read__u32", "run"):
                self.assertIsNone(functions[name])
            for name in ("uncertain", "not_copy"):
                self.assertIsNotNone(functions[name])

            samples = rust.splitlines()
            self.assertEqual(len(samples), 2)
            with (port / "rows_test.blood").open("w") as out:
                out.write('namespace baport\ntest "read through manual impl" {\n')
                out.write('    let table = Ext_dep__Table<u32> { field0: [11, 13], field1: [17, 23] }\n')
                for index, sample in enumerate(samples):
                    value, called = sample.split()
                    for name in ("dep__Table_T__read<u32>", "dep__Table_T__read__u32"):
                        out.write(f"    assert {name}(table, {index}) == {value}u32\n")
                    out.write(f"    assert run({value}) == {called}u32\n")
                out.write("}\n")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db"], cwd=port,
                env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
                capture_output=True, text=True,
            )
            output = result.stdout + result.stderr
            self.assertEqual(result.returncode, 0, output)
            self.assertIn("executed=1 passed=1 failed=0", output, output)
