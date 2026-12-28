"""Row-major immutable chunk cursor proof with generic conversion witnesses."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


DEP_RS = r'''
pub trait Pix: Copy {
    type Sub: Copy;
    const WIDTH: u8;
    fn read(items: &[Self::Sub]) -> &Self;
    fn first(&self) -> Self::Sub;
}
impl Pix for u8 {
    type Sub = u8;
    const WIDTH: u8 = 1;
    fn read(items: &[u8]) -> &Self { &items[0] }
    fn first(&self) -> u8 { *self }
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct Pair(pub u8, pub u8);
impl Pix for Pair {
    type Sub = u8;
    const WIDTH: u8 = 2;
    fn read(items: &[u8]) -> &Self {
        assert!(items.len() == 2);
        assert!(items[0] != 99);
        unsafe { &*(items.as_ptr() as *const Pair) }
    }
    fn first(&self) -> u8 { self.0 }
}
pub struct Px<'a, P: Pix> {
    chunks: std::slice::ChunksExact<'a, P::Sub>,
}
impl<'a, P: Pix + 'a> Iterator for Px<'a, P> {
    type Item = &'a P;
    fn next(&mut self) -> Option<Self::Item> {
        self.chunks.next().map(|v| P::read(v))
    }
}
pub struct En<'a, P: Pix> {
    pixels: Px<'a, P>,
    x: u32,
    y: u32,
    width: u32,
}
impl<'a, P: Pix + 'a> Iterator for En<'a, P> {
    type Item = (u32, u32, &'a P);
    fn next(&mut self) -> Option<Self::Item> {
        if self.x >= self.width {
            self.x = 0;
            self.y += 1;
        }
        let (x, y) = (self.x, self.y);
        self.x += 1;
        self.pixels.next().map(|p| (x, y, p))
    }
}
pub struct EnSwap<'a, P: Pix> {
    pixels: Px<'a, P>, x: u32, y: u32, width: u32,
}
impl<'a, P: Pix + 'a> Iterator for EnSwap<'a, P> {
    type Item = (u32, u32, &'a P);
    fn next(&mut self) -> Option<Self::Item> {
        if self.x >= self.width { self.x = 0; self.y += 1; }
        let (x, y) = (self.x, self.y);
        self.x += 1;
        self.pixels.next().map(|p| (y, x, p))
    }
}
pub struct EnDouble<'a, P: Pix> {
    pixels: Px<'a, P>, x: u32, y: u32, width: u32,
}
impl<'a, P: Pix + 'a> Iterator for EnDouble<'a, P> {
    type Item = (u32, u32, &'a P);
    fn next(&mut self) -> Option<Self::Item> {
        if self.x >= self.width { self.x = 0; self.y += 1; }
        let (x, y) = (self.x, self.y);
        self.x += 1;
        let _ = self.pixels.next();
        self.pixels.next().map(|p| (x, y, p))
    }
}
pub struct EnWriteWidth<'a, P: Pix> {
    pixels: Px<'a, P>, x: u32, y: u32, width: u32,
}
impl<'a, P: Pix + 'a> Iterator for EnWriteWidth<'a, P> {
    type Item = (u32, u32, &'a P);
    fn next(&mut self) -> Option<Self::Item> {
        if self.x >= self.width { self.x = 0; self.y += 1; }
        let (x, y) = (self.x, self.y);
        self.x += 1;
        self.width += 0;
        self.pixels.next().map(|p| (x, y, p))
    }
}
pub struct Store<P: Pix> {
    pub data: Vec<P::Sub>,
    pub width: u32,
    pub height: u32,
}
impl<P: Pix> Store<P> {
    pub fn pixels(&self) -> Px<'_, P> {
        Px { chunks: self.data.chunks_exact(P::WIDTH as usize) }
    }
    pub fn enumerate(&self) -> En<'_, P> {
        En { pixels: self.pixels(), x: 0, y: 0, width: self.width }
    }
    pub fn enumerate_swap(&self) -> EnSwap<'_, P> {
        EnSwap { pixels: self.pixels(), x: 0, y: 0, width: self.width }
    }
    pub fn enumerate_double(&self) -> EnDouble<'_, P> {
        EnDouble { pixels: self.pixels(), x: 0, y: 0, width: self.width }
    }
    pub fn enumerate_write_width(&self) -> EnWriteWidth<'_, P> {
        EnWriteWidth { pixels: self.pixels(), x: 0, y: 0, width: self.width }
    }
}

pub struct En8<'a> {
    pixels: Px<'a, u8>,
    x: u8,
    y: u8,
    width: u8,
}
impl<'a> Iterator for En8<'a> {
    type Item = (u8, u8, &'a u8);
    fn next(&mut self) -> Option<Self::Item> {
        if self.x >= self.width {
            self.x = 0;
            self.y += 1;
        }
        let (x, y) = (self.x, self.y);
        self.x += 1;
        self.pixels.next().map(|p| (x, y, p))
    }
}
pub struct Store8 {
    pub data: Vec<u8>,
    pub width: u8,
    pub y0: u8,
}
impl Store8 {
    pub fn pixels(&self) -> Px<'_, u8> {
        Px { chunks: self.data.chunks_exact(1) }
    }
    pub fn enumerate(&self) -> En8<'_> {
        En8 { pixels: self.pixels(), x: 0, y: self.y0, width: self.width }
    }
}
'''

APP_RS = r'''
use dep::{Pix, Store};

pub fn scan<P: Pix<Sub = u8>>(store: &Store<P>, out: &mut Vec<(u32, u32, u8)>) {
    for (x, y, pixel) in store.enumerate() {
        out.push((x, y, pixel.first()));
    }
}
pub fn scan_u8(store: &Store<u8>, out: &mut Vec<(u32, u32, u8)>) {
    scan(store, out)
}
pub fn filtered<P: Pix<Sub = u8>>(store: &Store<P>, threshold: u8) -> Vec<(u32, u32, u8)> {
    store.enumerate()
        .filter(|&(_, _, p)| p.first() >= threshold)
        .map(|(x, y, p)| (x, y, p.first()))
        .collect()
}
pub fn filtered_u8(store: &Store<u8>, threshold: u8) -> Vec<(u32, u32, u8)> {
    filtered(store, threshold)
}
pub fn filtered_effect<P: Pix<Sub = u8>>(store: &Store<P>, log: &mut Vec<u8>) -> Vec<(u32, u32, u8)> {
    store.enumerate()
        .filter(|&(_, _, p)| {
            log.push(1);
            p.first() != 0
        })
        .map(|(x, y, p)| (x, y, p.first()))
        .collect()
}
pub fn filtered_effect_u8(store: &Store<u8>, log: &mut Vec<u8>) -> Vec<(u32, u32, u8)> {
    filtered_effect(store, log)
}
pub fn filtered_panic<P: Pix<Sub = u8>>(store: &Store<P>) -> Vec<(u32, u32, u8)> {
    store.enumerate()
        .filter(|&(_, _, p)| if p.first() == 9 { panic!("pred") } else { true })
        .map(|(x, y, p)| if p.first() == 8 { panic!("map") } else { (x, y, p.first()) })
        .collect()
}
pub fn filtered_swap(store: &Store<u8>, threshold: u8) -> Vec<(u32, u32, u8)> {
    store.enumerate_swap()
        .filter(|&(_, _, p)| p.first() >= threshold)
        .map(|(x, y, p)| (x, y, p.first()))
        .collect()
}
pub fn scan_swap(store: &Store<u8>, out: &mut Vec<(u32, u32, u8)>) {
    for (x, y, pixel) in store.enumerate_swap() {
        out.push((x, y, pixel.first()));
    }
}
pub fn scan_double(store: &Store<u8>, out: &mut Vec<(u32, u32, u8)>) {
    for (x, y, pixel) in store.enumerate_double() {
        out.push((x, y, pixel.first()));
    }
}
pub fn scan_write_width(store: &Store<u8>, out: &mut Vec<(u32, u32, u8)>) {
    for (x, y, pixel) in store.enumerate_write_width() {
        out.push((x, y, pixel.first()));
    }
}

pub fn scan8(store: &dep::Store8, out: &mut Vec<(u8, u8, u8)>) {
    for (x, y, pixel) in store.enumerate() {
        out.push((x, y, pixel.first()));
    }
}
pub fn scan8_take(store: &dep::Store8, out: &mut Vec<(u8, u8, u8)>) {
    for (x, y, pixel) in store.enumerate().take(1) {
        out.push((x, y, pixel.first()));
    }
}
pub fn scan8_break(store: &dep::Store8, out: &mut Vec<(u8, u8, u8)>) {
    for (x, y, pixel) in store.enumerate() {
        out.push((x, y, pixel.first()));
        break;
    }
}
'''

ORACLE_RS = r'''
use dep::{Pair, Pix, Store};

fn blood_vec(data: &[u8]) -> String {
    data.iter().map(|value| format!("{value}u8")).collect::<Vec<_>>().join(", ")
}
fn print_out<P: Pix<Sub = u8>>(label: &str, store: &Store<P>) {
    let mut out = Vec::new();
    app::scan(store, &mut out);
    println!("    assert {label}.len() == {}u64", out.len());
    for (index, (x, y, value)) in out.iter().enumerate() {
        println!("    assert {label}[{index}] == ({x}u32, {y}u32, {value}u8)");
    }
}
fn print_u8_case(case: usize, width: u32, height: u32, data: &[u8]) {
    let store: Store<u8> = Store { data: data.to_vec(), width, height };
    println!("    let input{case} = Ext_dep__Store<u8, u8> {{ data: [{}], width: {width}u32, height: {height}u32 }}", blood_vec(data));
    println!("    let direct{case}: Vec<(u32, u32, u8)> = []");
    println!("    scan<u8>(input{case}, mut direct{case})");
    print_out(&format!("direct{case}"), &store);
    println!("    let instanced{case}: Vec<(u32, u32, u8)> = []");
    println!("    scan__u8(input{case}, mut instanced{case})");
    print_out(&format!("instanced{case}"), &store);
    println!("    let caller{case}: Vec<(u32, u32, u8)> = []");
    println!("    scan_u8(input{case}, mut caller{case})");
    print_out(&format!("caller{case}"), &store);
}
fn print_pair_case(case: usize, width: u32, height: u32, data: &[u8]) {
    let store: Store<Pair> = Store { data: data.to_vec(), width, height };
    println!("    let pair_input{case} = Ext_dep__Store<Pair, u8> {{ data: [{}], width: {width}u32, height: {height}u32 }}", blood_vec(data));
    println!("    let pair_out{case}: Vec<(u32, u32, u8)> = []");
    println!("    scan<Pair>(pair_input{case}, mut pair_out{case})");
    print_out(&format!("pair_out{case}"), &store);
}

fn print_vec(label: &str, values: &[(u32, u32, u8)]) {
    println!("    assert {label}.len() == {}u64", values.len());
    for (index, (x, y, value)) in values.iter().enumerate() {
        println!("    assert {label}[{index}] == ({x}u32, {y}u32, {value}u8)");
    }
}
fn print_filtered_case(case: usize, width: u32, height: u32, threshold: u8, data: &[u8]) {
    let store: Store<u8> = Store { data: data.to_vec(), width, height };
    let expected = app::filtered(&store, threshold);
    println!("    let filter_input{case} = Ext_dep__Store<u8, u8> {{ data: [{}], width: {width}u32, height: {height}u32 }}", blood_vec(data));
    println!("    let filter_direct{case} = filtered<u8>(filter_input{case}, {threshold}u8)");
    print_vec(&format!("filter_direct{case}"), &expected);
    println!("    let filter_instance{case} = filtered__u8(filter_input{case}, {threshold}u8)");
    print_vec(&format!("filter_instance{case}"), &expected);
    println!("    let filter_caller{case} = filtered_u8(filter_input{case}, {threshold}u8)");
    print_vec(&format!("filter_caller{case}"), &expected);
}
fn print_effect_case(case: usize, width: u32, height: u32, data: &[u8]) {
    let store: Store<u8> = Store { data: data.to_vec(), width, height };
    let mut rust_log = Vec::new();
    let expected = app::filtered_effect(&store, &mut rust_log);
    println!("    let effect_input{case} = Ext_dep__Store<u8, u8> {{ data: [{}], width: {width}u32, height: {height}u32 }}", blood_vec(data));
    for flavor in ["direct", "instance", "caller"] {
        println!("    let {flavor}_log{case}: Vec<u8> = []");
        let call = match flavor {
            "direct" => "filtered_effect<u8>",
            "instance" => "filtered_effect__u8",
            _ => "filtered_effect_u8",
        };
        println!("    let {flavor}_out{case} = {call}(effect_input{case}, mut {flavor}_log{case})");
        print_vec(&format!("{flavor}_out{case}"), &expected);
        println!("    assert {flavor}_log{case}.len() == {}u64", rust_log.len());
        for (index, value) in rust_log.iter().enumerate() {
            println!("    assert {flavor}_log{case}[{index}] == {value}u8");
        }
    }
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}enumerated chunk cursor coordinates\u{22} {{");
    for (case, width, height, data) in [
        (0usize, 0u32, 0u32, &[][..]),
        (1, 2, 2, &[5u8, 6, 7, 8, 9][..]),
        (2, 0, 3, &[4u8, 5][..]),
        (3, 1, 4, &[3u8, 1, 4, 1][..]),
        (4, 3, 1, &[8u8, 7, 6, 5][..]),
    ] {
        print_u8_case(case, width, height, data);
    }
    for (case, width, height, data) in [
        (0usize, 2u32, 2u32, &[10u8, 11, 12, 13, 14, 15, 16, 17][..]),
        (1, 0, 1, &[20u8, 21, 22, 23][..]),
        (2, 1, 3, &[30u8, 31, 32, 33, 34, 35][..]),
    ] {
        print_pair_case(case, width, height, data);
    }
    for (case, width, height, threshold, data) in [
        (0usize, 2u32, 2u32, 6u8, &[5u8, 6, 7, 8, 9][..]),
        (1, 0, 3, 5u8, &[4u8, 5][..]),
        (2, 3, 2, 8u8, &[8u8, 7, 9, 2, 10, 1][..]),
        (3, 1, 4, 10u8, &[3u8, 1, 4, 1][..]),
    ] {
        print_filtered_case(case, width, height, threshold, data);
    }
    print_effect_case(0, 2, 2, &[0u8, 3, 0, 4, 5]);
    print_effect_case(1, 0, 2, &[7u8, 8]);
    println!("}}");

    for data in [vec![1u8, 9], vec![1u8, 8]] {
        let store: Store<u8> = Store { data, width: 1, height: 2 };
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            app::filtered_panic(&store)
        })).is_err());
    }

    let mut out = Vec::new();
    let store: Store<Pair> = Store { data: vec![1u8, 2, 99, 4], width: 1, height: 2 };
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        app::scan::<Pair>(&store, &mut out)
    })).is_err());
    assert_eq!(out, vec![(0, 0, 1)]);
    for (len, y0) in [(1usize, 255u8), (256, 0)] {
        let store = dep::Store8 { data: vec![7u8; len], width: 1, y0 };
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut out = Vec::new();
            app::scan8(&store, &mut out);
        })).is_err());
    }
    for len in [1usize, 256] {
        let store = dep::Store8 { data: vec![7u8; len], width: 1, y0: 255 };
        let mut out = Vec::new();
        app::scan8_take(&store, &mut out);
        assert_eq!(out.len(), 1);
        let mut out = Vec::new();
        app::scan8_break(&store, &mut out);
        assert_eq!(out.len(), 1);
    }

}
'''

WITNESSES = r'''
@derive(Copy)
struct Pair { first: u8, second: u8 }
impl BaTrait_dep_Pix<u8> for u8 {
    fn WIDTH() -> u8 { 1u8 }
    fn read(data: [u8]) -> Self {
        assert data.len() == 1
        data[0]
    }
    fn first(value: Self) -> u8 { value }
}
impl BaTrait_dep_Pix<u8> for Pair {
    fn WIDTH() -> u8 { 2u8 }
    fn read(data: [u8]) -> Self {
        assert data.len() == 2
        assert data[0] != 99u8
        Pair { first: data[0], second: data[1] }
    }
    fn first(value: Self) -> u8 { value.first }
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class EnumeratedChunkCursor(unittest.TestCase):
    def test_enumerated_chunk_cursor_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            dep = root / "dep"
            app = root / "app"
            (dep / "src").mkdir(parents=True)
            (app / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text('''[package]
name = "dep"
version = "0.1.0"
edition = "2021"
[workspace]
''')
            (dep / "src/lib.rs").write_text(DEP_RS)
            (app / "Cargo.toml").write_text('''[package]
name = "app"
version = "0.1.0"
edition = "2021"
[workspace]
[dependencies]
dep = { path = "../dep" }
''')
            (app / "src/lib.rs").write_text(APP_RS)
            (app / "src/main.rs").write_text(ORACLE_RS)
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=app, capture_output=True, text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            translated = subprocess.run(
                [*CLI, app / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(functions["scan"]["todo"])
            self.assertIsNone(functions["scan_u8"]["todo"])
            self.assertIsNone(functions["filtered"]["todo"])
            self.assertIsNone(functions["filtered_u8"]["todo"])
            self.assertIsNone(functions["filtered_effect"]["todo"])
            self.assertIsNone(functions["filtered_effect_u8"]["todo"])
            self.assertIsNone(functions["filtered_panic"]["todo"])
            self.assertIsNotNone(functions["filtered_swap"]["todo"])
            self.assertIsNotNone(functions["scan_swap"]["todo"])
            self.assertIsNotNone(functions["scan_double"]["todo"])
            self.assertIsNotNone(functions["scan_write_width"]["todo"])
            self.assertIsNone(functions["scan8"]["todo"])
            self.assertIsNone(functions["scan8_take"]["todo"])
            self.assertIsNone(functions["scan8_break"]["todo"])
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIn("scan__u8", instances)
            self.assertIsNone(instances["scan__u8"]["todo"])
            self.assertIn("filtered__u8", instances)
            self.assertIsNone(instances["filtered__u8"]["todo"])
            self.assertIn("filtered_effect__u8", instances)
            self.assertIsNone(instances["filtered_effect__u8"]["todo"])
            generated = (port / "port.blood").read_text()
            self.assertIn("let baGridX: u32 = 0u32", generated)
            self.assertIn("BaTrait_dep_Pix.read<P>(baChunk)", generated)
            function_body = generated[generated.index("pub fn scan<"):]
            conversion = function_body.index("BaTrait_dep_Pix.read<P>(baChunk)")
            increment = function_body.index("baGridX = baGridX + 1u32")
            self.assertLess(increment, conversion)

            blood = generated + WITNESSES
            (port / "port.blood").write_text(blood)
            (port / "enumerated_test.blood").write_text(oracle.stdout)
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
                ["blood", "test", "enumerated_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

            (port / "conversion_panic_test.blood").write_text('''namespace baport
test "conversion panic before second body" {
    let input = Ext_dep__Store<Pair, u8> { data: [1u8, 2u8, 99u8, 4u8], width: 1u32, height: 2u32 }
    let out: Vec<(u32, u32, u8)> = []
    scan<Pair>(input, mut out)
}
''')
            trapped = subprocess.run(
                ["blood", "test", "conversion_panic_test.blood", "--engine", "native", "--db", root / "panic.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            panic_output = trapped.stdout + trapped.stderr
            self.assertNotEqual(trapped.returncode, 0, panic_output)
            self.assertIn("blood trap:", panic_output)

            for name, data in [
                ("predicate panic after conversion", "[1u8, 9u8]"),
                ("mapper panic after successful predicate", "[1u8, 8u8]"),
            ]:
                body = (
                    'namespace baport\n'
                    + f'test "{name}" {{\n'
                    + f'    let input = Ext_dep__Store<u8, u8> {{ data: {data}, width: 1u32, height: 2u32 }}\n'
                    + '    let _ = filtered_panic<u8>(input)\n'
                    + '}\n'
                )
                (port / "callback_panic_test.blood").write_text(body)
                trapped = subprocess.run(
                    ["blood", "test", "callback_panic_test.blood", "--engine", "native", "--db", root / ("cb" + str(len(name)) + ".db")],
                    cwd=port, env=env, capture_output=True, text=True,
                )
                callback_output = trapped.stdout + trapped.stderr
                self.assertNotEqual(trapped.returncode, 0, (name, callback_output))
                self.assertIn("blood trap:", callback_output)

            data256 = "[" + ", ".join(["7u8"] * 256) + "]"
            for name, data, y0 in [
                ("final coordinate overflow after one item", "[7u8]", 255),
                ("final coordinate overflow after 256 items", data256, 0),
            ]:
                body = (
                    'namespace baport\n'
                    + f'test "{name}" {{\n'
                    + f'    let input = Ext_dep__Store8 {{ data: {data}, width: 1u8, y0: {y0}u8 }}\n'
                    + '    let out: Vec<(u8, u8, u8)> = []\n'
                    + '    scan8(input, mut out)\n'
                    + '}\n'
                )
                (port / "coordinate_overflow_test.blood").write_text(body)
                trapped = subprocess.run(
                    ["blood", "test", "coordinate_overflow_test.blood", "--engine", "native", "--db", root / ("coord" + str(len(name)) + ".db")],
                    cwd=port, env=env, capture_output=True, text=True,
                )
                coordinate_output = trapped.stdout + trapped.stderr
                self.assertNotEqual(trapped.returncode, 0, (name, coordinate_output))
                self.assertIn("blood trap:", coordinate_output)

            early_body = (
                'namespace baport\n'
                'test "take and break stop before final coordinate overflow" {\n'
                '    let input = Ext_dep__Store8 { data: [7u8], width: 1u8, y0: 255u8 }\n'
                '    let taken: Vec<(u8, u8, u8)> = []\n'
                '    scan8_take(input, mut taken)\n'
                '    assert taken.len() == 1u64\n'
                '    assert taken[0] == (0u8, 255u8, 7u8)\n'
                '    let stopped: Vec<(u8, u8, u8)> = []\n'
                '    scan8_break(input, mut stopped)\n'
                '    assert stopped.len() == 1u64\n'
                '    assert stopped[0] == (0u8, 255u8, 7u8)\n'
                '}\n'
            )
            (port / "coordinate_early_test.blood").write_text(early_body)
            early = subprocess.run(
                ["blood", "test", "coordinate_early_test.blood", "--engine", "native", "--db", root / "early.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            early_output = early.stdout + early.stderr
            self.assertEqual(early.returncode, 0, early_output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", early_output)


if __name__ == "__main__":
    unittest.main()
