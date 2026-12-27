import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


DEP = r"""
use std::slice::ChunksExact;
pub trait Read: Copy {
    type Unit: Copy;
    const WIDTH: u8;
    fn read(items: &[Self::Unit]) -> &Self;
    fn cells(&self) -> &[Self::Unit];
}
#[repr(transparent)]
#[derive(Copy, Clone)]
pub struct Pair(pub [u8; 2]);
impl Read for Pair {
    type Unit = u8;
    const WIDTH: u8 = 2;
    #[inline(never)]
    fn read(items: &[u8]) -> &Self {
        assert_eq!(items.len(), 2);
        assert_ne!(items[0], 99);
        unsafe { &*(items.as_ptr() as *const Self) }
    }
    fn cells(&self) -> &[u8] { &self.0 }
}
pub struct Storage<T>(pub Vec<T>);
pub struct Records<'a, R: Read>(ChunksExact<'a, R::Unit>);
impl<'a, R: Read + 'a> Iterator for Records<'a, R> {
    type Item = &'a R;
    fn next(&mut self) -> Option<&'a R> {
        self.0.next().map(|s| R::read(s))
    }
}
impl<T: Copy> Storage<T> {
    pub fn records<R: Read<Unit=T>>(&self) -> Records<'_, R> {
        Records(self.0.chunks_exact(R::WIDTH as usize))
    }
}
pub struct Grid<'a, R: Read> {
    inner: Records<'a, R>,
    x: u32,
    y: u32,
    width: u32,
}
impl<'a, R: Read + 'a> Iterator for Grid<'a, R> {
    type Item = (u32, u32, &'a R);
    fn next(&mut self) -> Option<Self::Item> {
        if self.x >= self.width {
            self.x = 0;
            self.y += 1;
        }
        let (column, row) = (self.x, self.y);
        self.x += 1;
        self.inner.next().map(|r| (column, row, r))
    }
}
impl<T: Copy> Storage<T> {
    pub fn grid<R: Read<Unit=T>>(&self) -> Grid<'_, R> {
        Grid { inner: self.records(), x: 0, y: 4, width: 2 }
    }
    pub fn final_row<R: Read<Unit=T>>(&self) -> Grid<'_, R> {
        Grid { inner: self.records(), x: 0, y: u32::MAX, width: 1 }
    }
}
pub struct After<'a, R: Read>(Records<'a, R>, u32);
impl<'a, R: Read + 'a> Iterator for After<'a, R> {
    type Item = (u32, u32, &'a R);
    fn next(&mut self) -> Option<Self::Item> {
        let item = self.0.next();
        self.1 += 1;
        item.map(|r| (self.1, 0, r))
    }
}
impl<T: Copy> Storage<T> {
    pub fn after<R: Read<Unit=T>>(&self) -> After<'_, R> {
        After(self.records(), u32::MAX)
    }
}
impl Read for u8 {
    type Unit = u8;
    const WIDTH: u8 = 1;
    #[inline(never)]
    fn read(items: &[u8]) -> &Self { &items[0] }
    fn cells(&self) -> &[u8] { std::slice::from_ref(self) }
}

impl Read for u16 {
    type Unit = u8;
    const WIDTH: u8 = 0;
    fn read(_: &[u8]) -> &Self { &0 }
    fn cells(&self) -> &[u8] { &[] }
}
pub struct Skipping<'a, R: Read>(ChunksExact<'a, R::Unit>);
pub struct Dropping<'a, R: Read>(ChunksExact<'a, R::Unit>);
impl<'a, R: Read + 'a> Iterator for Skipping<'a, R> {
    type Item = &'a R;
    fn next(&mut self) -> Option<&'a R> {
        self.0.next();
        self.0.next().map(|s| R::read(s))
    }
}
impl<'a, R: Read + 'a> Iterator for Dropping<'a, R> {
    type Item = &'a R;
    fn next(&mut self) -> Option<&'a R> {
        self.0.next().map(|s| R::read(s))
    }
}
impl<R: Read> Drop for Dropping<'_, R> {
    fn drop(&mut self) { panic!("drop observed") }
}
impl<T: Copy> Storage<T> {
    pub fn skipping<R: Read<Unit=T>>(&self) -> Skipping<'_, R> {
        Skipping(self.0.chunks_exact(R::WIDTH as usize))
    }
    pub fn dropping<R: Read<Unit=T>>(&self) -> Dropping<'_, R> {
        Dropping(self.0.chunks_exact(R::WIDTH as usize))
    }
}
"""

APP = r"""
use dep::{Read, Storage};
pub fn count<R: Read>(data: &Storage<R::Unit>) -> usize {
    let mut n = 0;
    for _item in data.records::<R>() { n += 1; }
    n
}
pub fn update_after_poll<R: Read>(data: &Storage<R::Unit>) -> u32 {
    let mut count = 0;
    for _item in data.after::<R>() { count += 1; }
    count
}
pub fn positions<R: Read>(data: &Storage<R::Unit>) -> u32 {
    let mut sum = 0;
    for (x, y, _item) in data.grid::<R>() { sum = sum * 5 + 2 * y + x; }
    sum
}
pub fn locate(data: &Storage<u8>) -> u32 { positions::<u8>(data) }
pub fn finish<R: Read>(data: &Storage<R::Unit>, stop: bool) -> u32 {
    let mut count = 0;
    for (_x, _y, _item) in data.final_row::<R>() {
        count += 1;
        if stop { break; }
    }
    count
}
pub fn run(data: &Storage<u8>) -> usize { count::<u8>(data) }
pub fn packed<R: Read>(data: &Storage<R::Unit>) -> Vec<R::Unit> {
    let mut out = Vec::new();
    for item in data.records::<R>() {
        out.extend_from_slice((*item).cells());
    }
    out
}
pub fn zipped<R: Read>(a: &Storage<R::Unit>, b: &Storage<R::Unit>) -> usize {
    let mut n = 0;
    for (_left, _right) in a.records::<R>().zip(b.records::<R>()) { n += 1; }
    n
}
pub fn paired(a: &Storage<u8>, b: &Storage<u8>) -> usize { zipped::<u8>(a, b) }
pub fn skipping<R: Read>(data: &Storage<R::Unit>) -> usize {
    let mut n = 0;
    for _item in data.skipping::<R>() { n += 1; }
    n
}
pub fn dropping<R: Read>(data: &Storage<R::Unit>) -> usize {
    let mut n = 0;
    for _item in data.dropping::<R>() { n += 1; }
    n
}
"""

ORACLE = r"""
fn main() {
    use dep::{Pair, Storage};
    for n in 0..=7 {
        let data = Storage(vec![1, 8, 3, 6, 5, 4, 7][..n].to_vec());
        let packed = app::packed::<Pair>(&data);
        let right = Storage(vec![1, 2, 3, 4]);
        let singles = app::paired(&data, &right);
        let pairs = app::zipped::<Pair>(&data, &right);
        println!("{n} {} {} {singles} {pairs} {} {} {packed:?}",
            app::run(&data), app::count::<Pair>(&data), app::locate(&data), app::positions::<Pair>(&data));
    }
    let short = Storage(vec![1, 2]);
    assert_eq!(app::finish::<Pair>(&short, true), 1);
    assert_eq!(app::finish::<Pair>(&Storage(vec![]), false), 0);
    assert!(std::panic::catch_unwind(|| app::finish::<Pair>(&short, false)).is_err());
    let longer = Storage(vec![1, 2, 99, 6]);
    assert_eq!(app::zipped::<Pair>(&short, &longer), 1);
    assert!(std::panic::catch_unwind(|| app::zipped::<Pair>(&longer, &short)).is_err());
    assert!(std::panic::catch_unwind(|| app::count::<u16>(&Storage(vec![]))).is_err());
    assert!(std::panic::catch_unwind(|| app::count::<Pair>(&Storage(vec![1, 8, 99, 6]))).is_err());
}
"""

BLOOD = r"""
namespace baport
@derive(Copy)
struct Pair { first: u8, second: u8 }
impl BaTrait_dep_Read<u8> for Pair {
    fn WIDTH() -> u8 { 2u8 }
    fn read(s: [u8]) -> Self {
        assert s.len() == 2
        assert s[0] != 99u8
        Pair { first: s[0], second: s[1] }
    }
}
impl BaOwned_BaTrait_dep_Read_cells<u8> for Pair {
    fn snapshot(p: Self) -> Vec<u8> { [p.first, p.second] }
}
impl BaTrait_dep_Read<u8> for u8 {
    fn WIDTH() -> u8 { 1u8 }
    fn read(s: [u8]) -> Self { s[0] }
}
impl BaTrait_dep_Read<u8> for u16 {
    fn WIDTH() -> u8 { 0u8 }
    fn read(s: [u8]) -> Self { 0u16 }
}
test "zero width" {
    let n = count<u8, u16>(Ext_dep__Storage<u8> { field0: [] })
}
test "second conversion" {
    let n = count<u8, Pair>(Ext_dep__Storage<u8> { field0: [1, 8, 99, 6] })
}
test "left conversion" {
    let n = zipped<u8, Pair>(Ext_dep__Storage<u8> { field0: [1, 2, 99, 6] },
                            Ext_dep__Storage<u8> { field0: [1, 2] })
}
test "overflow on exhaustion" {
    let n = finish<u8, Pair>(Ext_dep__Storage<u8> { field0: [1, 2] }, false)
}
test "chunks" {
    assert finish<u8, Pair>(Ext_dep__Storage<u8> { field0: [1, 2] }, true) == 1
    assert finish<u8, Pair>(Ext_dep__Storage<u8> { field0: [] }, false) == 0
    let right = Ext_dep__Storage<u8> { field0: [1, 2, 3, 4] }
    assert zipped<u8, Pair>(Ext_dep__Storage<u8> { field0: [1, 2] },
                            Ext_dep__Storage<u8> { field0: [1, 2, 99, 6] }) == 1
"""

@unittest.skipUnless(installed(), "requires Blood and pinned rustc-dev")
class MirMappedChunks(unittest.TestCase):
    def test_shared_cursor(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name, source in [("app", APP), ("dep", DEP)]:
                package = root / name
                (package / "src").mkdir(parents=True)
                (package / "Cargo.toml").write_text(
                    f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n[workspace]\n'
                )
                (package / "src/lib.rs").write_text(source)
            app = root / "app"
            with (app / "Cargo.toml").open("a") as manifest:
                manifest.write('[dependencies]\ndep = { path = "../dep" }\n')
            (app / "src/main.rs").write_text(ORACLE)
            rust = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=app, check=True, capture_output=True, text=True,
            )
            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True, capture_output=True)
            text = (port / "port.blood").read_text()
            for name in ["skipping", "dropping", "update_after_poll"]:
                self.assertIn(f"// TODO {name} at", text)
            samples = rust.stdout.splitlines()
            self.assertEqual(len(samples), 8)
            with (port / "chunks_test.blood").open("w") as out:
                out.write(BLOOD)
                for sample in samples:
                    size, single, pairs, zs, zp, pos, pair_pos, packed = sample.split(maxsplit=7)
                    data = [1, 8, 3, 6, 5, 4, 7][:int(size)]
                    out.write(f"let d{size} = Ext_dep__Storage<u8> {{ field0: {data} }}\n")
                    for call in ["positions<u8, u8>", "positions__u8", "locate"]:
                        out.write(f"assert {call}(d{size}) == {pos}u32\n")
                    out.write(f"assert positions<u8, Pair>(d{size}) == {pair_pos}u32\n")
                    for call in ["count<u8, u8>", "count__u8", "run"]:
                        out.write(f"assert {call}(d{size}) == {single}\n")
                    for call in ["zipped<u8, u8>", "zipped__u8", "paired"]:
                        out.write(f"assert {call}(d{size}, right) == {zs}\n")
                    out.write(f"assert zipped<u8, Pair>(d{size}, right) == {zp}\n")
                    out.write(f"assert count<u8, Pair>(d{size}) == {pairs}\n")
                    out.write(f"let p{size} = packed<u8, Pair>(d{size})\n")
                    values = json.loads(packed)
                    out.write(f"assert p{size}.len() == {len(values)}\n")
                    for i, value in enumerate(values):
                        out.write(f"assert p{size}[{i}] == {value}u8\n")
                out.write("}\n")
            result = subprocess.run(["blood", "check", "--json", "--all-errors"], cwd=port, capture_output=True).stdout
            self.assertTrue(json.loads(result)["ok"], result)
            for name, success in [
                ("chunks", True),
                ("zero width", False),
                ("second conversion", False),
                ("left conversion", False),
                ("overflow on exhaustion", False),
            ]:
                result = subprocess.run(
                    ["blood", "test", name, "--engine", "native", "--db", root / "db"], cwd=port,
                    env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
                    capture_output=True, text=True,
                )
                output = result.stdout + result.stderr
                self.assertEqual(result.returncode == 0, success, output)
                self.assertIn(f"executed=1 passed={int(success)} failed={int(not success)}", output)
                if not success:
                    self.assertIn("blood trap:", output)
