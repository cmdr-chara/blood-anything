"""Structural proofs and conservative negatives for mutable projection for_each."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


DEP_RS = r'''
pub trait Pix: Copy {
    type Sub: Copy;
    const WIDTH: u8;
    fn write(items: &mut [Self::Sub]) -> &mut Self;
    fn inc(&mut self);
}
impl Pix for u8 {
    type Sub = u8;
    const WIDTH: u8 = 1;
    fn inc(&mut self) { *self = self.wrapping_add(1); }
    fn write(items: &mut [u8]) -> &mut Self {
        assert!(items.len() == 1);
        items[0] = items[0].wrapping_add(1);
        assert!(items[0] != 100);
        &mut items[0]
    }
}
pub struct Px<'a, P: Pix> {
    chunks: std::slice::ChunksExactMut<'a, P::Sub>,
}
impl<'a, P: Pix + 'a> Iterator for Px<'a, P> {
    type Item = &'a mut P;
    fn next(&mut self) -> Option<Self::Item> {
        self.chunks.next().map(|items| P::write(items))
    }
}
pub struct PxForEach<'a, P: Pix> {
    chunks: std::slice::ChunksExactMut<'a, P::Sub>,
}
impl<'a, P: Pix + 'a> Iterator for PxForEach<'a, P> {
    type Item = &'a mut P;
    fn next(&mut self) -> Option<Self::Item> { self.chunks.next().map(|items| P::write(items)) }
    fn for_each<F: FnMut(Self::Item)>(self, mut f: F) {
        let mut this = self;
        let _ = this.next();
        while let Some(item) = this.next() { f(item); }
    }
}
pub struct PxFold<'a, P: Pix> {
    chunks: std::slice::ChunksExactMut<'a, P::Sub>,
}
impl<'a, P: Pix + 'a> Iterator for PxFold<'a, P> {
    type Item = &'a mut P;
    fn next(&mut self) -> Option<Self::Item> { self.chunks.next().map(|items| P::write(items)) }
    fn fold<B, F: FnMut(B, Self::Item) -> B>(mut self, init: B, mut f: F) -> B {
        let mut acc = init;
        let _ = self.next();
        while let Some(item) = self.next() { acc = f(acc, item); }
        acc
    }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct Pair(pub u8, pub u8);
impl Pair {
    pub fn inc(&mut self) { self.0 = self.0.wrapping_add(1); }
}
impl Pix for Pair {
    type Sub = u8;
    const WIDTH: u8 = 2;
    fn inc(&mut self) { Pair::inc(self); }
    fn write(items: &mut [u8]) -> &mut Self {
        assert!(items.len() == 2);
        unsafe { &mut *(items.as_mut_ptr() as *mut Pair) }
    }
}
pub struct Store<P: Pix> {
    pub data: Vec<P::Sub>,
}
impl<P: Pix> Store<P> {
    pub fn pixels_mut(&mut self) -> Px<'_, P> {
        Px { chunks: self.data.chunks_exact_mut(P::WIDTH as usize) }
    }
    pub fn pixels_override_for_each(&mut self) -> PxForEach<'_, P> {
        PxForEach { chunks: self.data.chunks_exact_mut(P::WIDTH as usize) }
    }
    pub fn pixels_override_fold(&mut self) -> PxFold<'_, P> {
        PxFold { chunks: self.data.chunks_exact_mut(P::WIDTH as usize) }
    }
}
'''

APP_RS = r'''
use dep::{Pair, Pix, Store};

pub fn map<P: Pix<Sub = u8>, F: FnMut(P) -> P>(store: &mut Store<P>, mut f: F) {
    store.pixels_mut().for_each(|pixel| *pixel = f(*pixel));
}
pub fn map_caller<P: Pix<Sub = u8>, F: FnMut(P) -> P>(store: &mut Store<P>, f: F) {
    map(store, f);
}
pub fn map_two_writes(store: &mut Store<u8>) {
    store.pixels_mut().for_each(|pixel| {
        *pixel = 1;
        *pixel = 2;
    });
}
pub fn map_override_for_each(store: &mut Store<u8>) {
    store.pixels_override_for_each().for_each(|pixel| *pixel = 9);
}
pub fn map_override_fold(store: &mut Store<u8>) {
    store.pixels_override_fold().for_each(|pixel| *pixel = 9);
}

pub fn map_method_write<P: Pix<Sub = u8>>(store: &mut Store<P>) {
    store.pixels_mut().for_each(|pixel| *pixel = {
        (*pixel).inc();
        *pixel
    });
}
pub fn map_rhs_write(store: &mut Store<u8>) {
    store.pixels_mut().for_each(|pixel| *pixel = {
        let _ = &mut *pixel;
        7
    });
}
'''


ORACLE_RS = r"""
fn print_case(case: usize, data: &[u8]) {
    let mut store = dep::Store::<u8> { data: data.to_vec() };
    let input = store.data.clone();
    let mut count = 0u8;
    app::map(&mut store, |pixel| {
        count = count.wrapping_add(1);
        pixel.wrapping_add(count)
    });
    let input_text = input.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ");
    println!("    let input{case} = Ext_dep__Store<u8, u8> {{ data: [{input_text}] }}");
    println!("    let count{case}: u8 = 0u8");
    println!("    map<u8>(mut input{case}, {{ (p: u8) -> u8 => {{");
    println!("        count{case} = count{case}.wrapping_add(1u8)");
    println!("        p.wrapping_add(count{case})");
    println!("    }}}})");
    println!("    assert count{case} == {}u8", count);
    println!("    assert input{case}.data.len() == {}u64", store.data.len());
    for (index, value) in store.data.iter().enumerate() {
        println!("    assert input{case}.data[{index}] == {value}u8");
    }

    let mut caller_input = dep::Store::<u8> { data: data.to_vec() };
    let mut caller_count = 0u8;
    app::map_caller(&mut caller_input, |pixel| {
        caller_count = caller_count.wrapping_add(1);
        pixel.wrapping_add(caller_count)
    });
    println!("    let caller{case} = Ext_dep__Store<u8, u8> {{ data: [{input_text}] }}");
    println!("    let caller_count{case}: u8 = 0u8");
    println!("    map_caller<u8>(mut caller{case}, {{ (p: u8) -> u8 => {{");
    println!("        caller_count{case} = caller_count{case}.wrapping_add(1u8)");
    println!("        p.wrapping_add(caller_count{case})");
    println!("    }}}})");
    println!("    assert caller_count{case} == {}u8", caller_count);
    println!("    assert caller{case}.data.len() == {}u64", caller_input.data.len());
    for (index, value) in caller_input.data.iter().enumerate() {
        println!("    assert caller{case}.data[{index}] == {value}u8");
    }
}
fn main() {
    println!("namespace baport");
    println!("test \"mutable projection conversion effects\" {{");
    for (case, data) in [
        (0usize, &[][..]),
        (1, &[1u8][..]),
        (2, &[1u8, 2, 3, 255][..]),
    ] {
        print_case(case, data);
    }
    println!("}}");

    let mut panic_store = dep::Store::<u8> { data: vec![1, 99] };
    let mut panic_count = 0u8;
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        app::map(&mut panic_store, |pixel| {
            panic_count = panic_count.wrapping_add(1);
            pixel.wrapping_add(panic_count)
        });
    })).is_err();
    println!("//panic {panicked} {:?} {panic_count}", panic_store.data);
}
"""

WITNESSES = r"""
impl BaTrait_dep_Pix<u8> for u8 {
    fn WIDTH() -> u8 { 1u8 }
}
impl BaView_BaTrait_dep_Pix_write<u8> for u8 {
    fn prepare(mut data: [u8], start: u64, end: u64, tag: Option<Self>) -> () {
        assert end <= data.len()
        assert end == start + 1u64
        data[start] = data[start].wrapping_add(1u8)
        assert data[start] != 100u8
    }
    fn get(data: [u8], start: u64, end: u64) -> Self { data[start] }
    fn put(mut data: [u8], start: u64, end: u64, move value: Self) -> () {
        data[start] = value
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc toolchain")
class MutableProjectedForEach(unittest.TestCase):
    def test_projection_shape_and_negatives(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            dep = root / "dep"
            app = root / "app"
            (dep / "src").mkdir(parents=True)
            (app / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text('''
[package]
name = "dep"
version = "0.1.0"
edition = "2021"
''')
            (dep / "src/lib.rs").write_text(DEP_RS)
            (app / "Cargo.toml").write_text(f'''
[package]
name = "app"
version = "0.1.0"
edition = "2021"
[dependencies]
dep = {{ path = {json.dumps(str(dep))} }}
''')
            (app / "src/lib.rs").write_text(APP_RS)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, app / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["map"]["todo"], items["map"]["todo"])
            self.assertIsNone(items["map_caller"]["todo"], items["map_caller"]["todo"])
            for name in [
                "map_two_writes",
                "map_override_for_each",
                "map_override_fold",
                "map_rhs_write",
                "map_method_write",
            ]:
                self.assertIsNotNone(items[name]["todo"], name)

            generated = (port / "port.blood").read_text()
            body = generated[generated.index("pub fn map<"):]
            prepare = body.index("BaView_BaTrait_dep_Pix_write.prepare")
            get = body.index("BaView_BaTrait_dep_Pix_write.get")
            callback = body.index("baMutProjectionCurrent = f(baMutProjectionCurrent)")
            put = body.index("BaView_BaTrait_dep_Pix_write.put")
            self.assertLess(prepare, get)
            self.assertLess(get, callback)
            self.assertLess(callback, put)
            self.assertIn("fn get(data: [T], start: u64, end: u64) -> Self", generated)

            (app / "src/main.rs").write_text(ORACLE_RS)
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=app, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            self.assertIn("//panic true [3, 100] 1\n", oracle.stdout)
            (port / "port.blood").write_text(generated + WITNESSES)
            (port / "mutable_projection_test.blood").write_text(oracle.stdout)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            verdict = json.loads(check.stdout)
            self.assertTrue(verdict["ok"])
            self.assertEqual(verdict["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "mutable_projection_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )

            panic_source = 'namespace baport\ntest "mutable projection conversion panic" {\n    let input = Ext_dep__Store<u8, u8> { data: [1u8, 99u8] }\n    map<u8>(mut input, { (p: u8) -> u8 => { p }})\n}\n'
            (port / "mutable_projection_panic.blood").write_text(panic_source)
            panic = subprocess.run(
                ["blood", "test", "mutable_projection_panic.blood", "--engine", "native", "--db", root / "panic.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            panic_output = panic.stdout + panic.stderr
            self.assertNotEqual(panic.returncode, 0, panic_output)
            self.assertIn("listed=0 picked=1 executed=1 passed=0 failed=1 skipped=0 refused=0", panic_output)


if __name__ == "__main__":
    unittest.main()
