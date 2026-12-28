import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


DEP = r"""
#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct Frame<T>(pub [T; 2]);
impl<T> std::ops::Index<usize> for Frame<T> {
    type Output = T;
    #[inline(always)]
    fn index(&self, i: usize) -> &T { &self.0[i ^ 1] }
}
pub trait Fetch<T> {
    unsafe fn fetch(&self, start: usize, end: usize) -> Frame<T>;
}
impl<T: Copy> Fetch<T> for [T] {
    #[inline(always)]
    unsafe fn fetch(&self, start: usize, end: usize) -> Frame<T> {
        *Frame::read(self.get_unchecked(start..end))
    }
}
impl<T: Copy> Frame<T> {
    pub unsafe fn single(values: &[T], i: usize) -> Frame<T> {
        Frame([*values.get_unchecked(i); 2])
    }
    #[inline(never)]
    pub fn read(values: &[T]) -> &Self {
        assert_eq!(values.len(), 2);
        unsafe { &*(values.as_ptr() as *const Self) }
    }
    pub fn prefix(values: &[T]) -> &Self {
        assert_eq!(values.len(), 3);
        unsafe { &*(values.as_ptr() as *const Self) }
    }
    pub fn identity(values: &[T]) -> usize {
        assert_eq!(values.len(), 2);
        values.as_ptr() as usize
    }
}
#[derive(Clone, Copy)]
pub struct Opaque<T>(pub [T; 2]);
impl<T: Copy> Opaque<T> {
    pub fn read(values: &[T]) -> &Self {
        assert_eq!(values.len(), 2);
        unsafe { &*(values.as_ptr() as *const Self) }
    }
}
"""

APP = r"""
use dep::{Fetch, Frame, Opaque};

pub trait Select {
    type Item;
    fn at(&self, index: usize) -> Self::Item;
}
impl<T: Copy> Select for Frame<T> {
    type Item = T;
    fn at(&self, index: usize) -> T { self.0[index] }
}
pub fn choose<F: Select + Copy>(frame: &F, index: usize) -> F::Item {
    frame.at(index)
}
pub fn run(values: &[u32], index: usize) -> u32 {
    let mut state = 5;
    let selected = choose(Frame::read({ state *= 2; values }), { state += 1; index });
    selected + state
}
pub fn prefix(values: &[u32]) -> u32 { Frame::prefix(values).0[0] }
pub fn opaque(values: &[u32]) -> u32 { Opaque::read(values).0[0] }
pub fn identity(values: &[u32]) -> usize { Frame::identity(values) }
pub fn range_read(values: &[u32], n: usize, i: usize) -> u32 {
    assert!(n <= values.len());
    assert!(n >= 1);
    let mut state = 1;
    let value = unsafe { values.fetch({ state += 1; 1 }, { state *= 3; n }) }
        [{ state += 2; i }];
    value + state
}
pub fn scalar(values: &[u32], i: usize) -> u32 {
    assert!(i < values.len());
    unsafe { Frame::single(values, i).0[0] }
}
unsafe fn pair(values: &[u32], pos: (usize, usize)) -> [u32; 2] {
    [values.fetch(pos.0, pos.1)[0], values.fetch(pos.0, pos.1)[1]]
}
pub fn select_pair(values: &[u32], i: usize) -> u32 {
    assert!(values.len() >= 3);
    unsafe { pair(values, (1, 3))[i] }
}
unsafe fn mixed(values: &[u32], i: usize) -> u32 {
    values.fetch(i, i + 2)[0] + *values.as_ptr()
}
pub unsafe fn changed(values: &mut [u32], i: usize) -> u32 {
    values[i] = 0;
    values.fetch(i, i + 2)[0]
}
pub unsafe fn unrelated(values: &[u32], i: usize) -> u32 { values[i] }
"""

ORACLE = r"""
use app::{choose, range_read, run, select_pair};
use dep::Frame;

fn main() {
    let values = [11, 23];
    for i in 0..2 {
        let mut buffer = [11, 23, 41];
        let changed = unsafe { app::changed(&mut buffer, i) };
        println!("{} {} {} {} {} {} {} {} {}", choose(Frame::read(&values), i), run(&values, i),
                 range_read(&[5, 11, 23, 37], 3, i), select_pair(&[5, 11, 23], i),
                 unsafe { app::unrelated(&values, i) }, changed, buffer[0], buffer[1], buffer[2]);
    }
    assert!(std::panic::catch_unwind(|| range_read(&[5, 11, 23], 3, 2)).is_err());
    assert!(std::panic::catch_unwind(|| range_read(&[5, 11, 23], 2, 0)).is_err());
    for invalid in [&[11][..], &[11, 23, 41][..]] {
        assert!(std::panic::catch_unwind(|| run(invalid, 0)).is_err());
    }
}
"""

BLOOD = """
namespace baport
impl BaTrait_Select<u32> for Ext_dep__Frame<u32> {
    fn at(arg0: Self, move arg1: u64) -> u32 { dep__Frame_T__at<u32>(arg0, arg1) }
}
test "short" {
    assert run([11], 0) == 22u32
}
test "long" {
    assert run([11, 23, 41], 0) == 22u32
}
test "badindex" {
    let value = range_read([5, 11, 23], 3, 2)
}
test "badwidth" {
    let value = range_read([5, 11, 23], 2, 0)
}
test "dispatch" {
    let frame = Ext_dep__Frame<u32> { field0: [11, 23] }
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class LocalSliceWitness(unittest.TestCase):
    def test_specialized_external_frame(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app = root / "app"
            for name, code in [("app", APP), ("dep", DEP)]:
                package = root / name
                (package / "src").mkdir(parents=True)
                (package / "Cargo.toml").write_text(
                    f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n'
                )
                (package / "src/lib.rs").write_text(code)
            with (app / "Cargo.toml").open("a") as manifest:
                manifest.write('[dependencies]\ndep = { path = "../dep" }\n')
                # Optimized MIR switches on the length itself.
                manifest.write('[profile.dev]\nopt-level = 1\n')
            (app / "src/main.rs").write_text(ORACLE)
            rust = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=app, check=True, capture_output=True, text=True,
            )
            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"] + report["instances"]}
            for name in ("choose", "choose__dep__Frame_u32_", "dep__Frame_T__at",
                         "dep__Frame_T__at__u32", "run", "range_read", "pair", "select_pair", "unrelated", "changed"):
                self.assertIsNone(todos[name], (name, todos))
            self.assertEqual(todos["mixed"], "unsafe or variadic function")
            for name in ("opaque", "prefix", "identity", "scalar"):
                self.assertTrue(todos[name], name)

            samples = rust.stdout.splitlines()
            self.assertEqual(len(samples), 2)
            with (port / "manual_test.blood").open("w") as out:
                out.write(BLOOD)
                for index, sample in enumerate(samples):
                    value, called, ranged, paired, indexed, changed, x, y, z = sample.split()
                    out.write(f"    let values{index}: [u32; 3] = [11, 23, 41]\n")
                    out.write(f"    assert changed(mut values{index}, {index}) == {changed}u32\n")
                    out.write(f"    assert values{index} == [{x}u32, {y}u32, {z}u32]\n")
                    out.write(f"    assert unrelated([11, 23], {index}) == {indexed}u32\n")
                    for name in ("choose<u32, Ext_dep__Frame<u32>>", "choose__dep__Frame_u32_",
                                 "dep__Frame_T__at<u32>", "dep__Frame_T__at__u32"):
                        out.write(f"    assert {name}(frame, {index}) == {value}u32\n")
                    out.write(f"    assert run([11, 23], {index}) == {called}u32\n")
                    out.write(f"    assert range_read([5, 11, 23, 37], 3, {index}) == {ranged}u32\n")
                    out.write(f"    assert pair([5, 11, 23], (1, 3))[{index}] == {paired}u32\n")
                    out.write(f"    assert select_pair([5, 11, 23], {index}) == {paired}u32\n")
                out.write("}\n")
            env = {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port, env=env, check=True, capture_output=True, text=True,
            )
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            for case in ("dispatch", "short", "long", "badindex", "badwidth"):
                result = subprocess.run(
                    ["blood", "test", case, "--engine", "native", "--db", root / f"{case}.db"], cwd=port,
                    env=env,
                    capture_output=True, text=True,
                )
                output = result.stdout + result.stderr
                if case == "dispatch":
                    self.assertEqual(result.returncode, 0, output)
                    self.assertIn("executed=1 passed=1 failed=0", output, output)
                else:
                    self.assertNotEqual(result.returncode, 0, output)
                    self.assertIn("executed=1 passed=0 failed=1", output, output)
                    name = "range_read" if case.startswith("bad") else "run"
                    self.assertIn(f"blood trap: assertion_failed in baport:baport.{name}", output, output)
