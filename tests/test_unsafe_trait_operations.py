"""Rust/Blood comparisons for unsafe trait operations with value-level ABIs."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, TOOLCHAIN, installed


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class UnsafeTraitOperations(unittest.TestCase):
    def test_read_write_writeback_and_raw_negative(self):
        source = r'''
pub trait UnsafeCells {
    unsafe fn read_unchecked(&self, at: u32) -> u32;
    unsafe fn write_unchecked(&mut self, at: u32, value: u32);
}

pub struct Cells { data: [u32; 4] }

impl UnsafeCells for Cells {
    unsafe fn read_unchecked(&self, at: u32) -> u32 {
        self.data[(at % 4) as usize]
    }
    unsafe fn write_unchecked(&mut self, at: u32, value: u32) {
        self.data[(at % 4) as usize] = value;
    }
}

pub fn generic_read<T: UnsafeCells>(x: &T, at: u32) -> u32 {
    unsafe { x.read_unchecked(at) }
}

pub fn generic_write<T: UnsafeCells>(x: &mut T, at: u32, value: u32) {
    unsafe { x.write_unchecked(at, value) }
}

pub fn caller(at: u32, value: u32) -> u32 {
    let mut cells = Cells { data: [10, 20, 30, 40] };
    generic_write(&mut cells, at, value);
    generic_read(&cells, at) + cells.data[0] + cells.data[1] + cells.data[2] + cells.data[3]
}


fn bump(counter: &mut [u32; 2], slot: usize) -> u32 {
    counter[slot] += 1;
    counter[slot]
}

pub fn ordered_write<T: UnsafeCells>(x: &mut T, counter: &mut [u32; 2]) {
    unsafe { x.write_unchecked(bump(counter, 0), bump(counter, 1)) }
}

pub trait UnsafeRaw {
    unsafe fn store_raw(&mut self, at: *mut u8) -> usize;
}

pub fn raw_user<T: UnsafeRaw>(x: &mut T, at: *mut u8) -> usize {
    unsafe { x.store_raw(at) }
}
'''
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "fixture.rs"
            fixture.write_text(source)
            port = root / "port"
            subprocess.run([*CLI, fixture, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["Cells_read_unchecked", "Cells_write_unchecked", "generic_read", "generic_write", "caller", "bump", "ordered_write"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["raw_user"]["todo"], "unsupported type *mut u8")

            oracle = root / "oracle.rs"
            oracle.write_text(source + r'''
fn main() {
    for &at in &[0u32, 1, 5, u32::MAX] {
        let value = at % 251;
        let cells = Cells { data: [10, 20, 30, 40] };
        let read = generic_read(&cells, at);
        let result = caller(at, value);
        let mut written = Cells { data: [10, 20, 30, 40] };
        generic_write(&mut written, at, value);
        let write_sum = written.data[0] + written.data[1] + written.data[2] + written.data[3];
        let mut ordered_cells = Cells { data: [10, 20, 30, 40] };
        let mut ordered_counter = [0, 0];
        ordered_write(&mut ordered_cells, &mut ordered_counter);
        println!(
            "{},{},{},{},{},{},{},{},{}",
            read,
            result,
            write_sum,
            ordered_counter[0],
            ordered_counter[1],
            ordered_cells.data[0],
            ordered_cells.data[1],
            ordered_cells.data[2],
            ordered_cells.data[3]
        );
    }
}
''')
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", oracle, "-o", root / "oracle"],
                check=True,
            )
            rows = subprocess.check_output([root / "oracle"], text=True).splitlines()
            samples = [0, 1, 5, (1 << 32) - 1]
            checks = ["namespace baport", 'test "unsafe trait operations" {']
            for at, row in zip(samples, rows):
                read, result, write_sum, ordered_c0, ordered_c1, ordered_d0, ordered_d1, ordered_d2, ordered_d3 = row.split(",")
                value = at % 251
                checks.extend([
                    f"    assert generic_read<Cells>(Cells {{ data: [10u32, 20u32, 30u32, 40u32] }}, {at}u32) == {read}u32",
                    f"    assert caller({at}u32, {value}u32) == {result}u32",
                    "    {",
                    "        let written = Cells { data: [10u32, 20u32, 30u32, 40u32] }",
                    f"        generic_write<Cells>(mut written, {at}u32, {value}u32)",
                    f"        assert (((written.data[0] + written.data[1]) + written.data[2]) + written.data[3]) == {write_sum}u32",
                    "    }",
                    "    {",
                    "        let ordered_cells = Cells { data: [10u32, 20u32, 30u32, 40u32] }",
                    "        let ordered_counter = [0u32, 0u32]",
                    "        ordered_write<Cells>(mut ordered_cells, mut ordered_counter)",
                    f"        assert ordered_counter == [{ordered_c0}u32, {ordered_c1}u32]",
                    f"        assert ordered_cells.data == [{ordered_d0}u32, {ordered_d1}u32, {ordered_d2}u32, {ordered_d3}u32]",
                    "    }",
                ])
            checks.append("}")
            (port / "unsafe_trait_test.blood").write_text("\n".join(checks) + "\n")

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "unsafe_trait_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                native.stdout,
            )

    def test_cross_crate_unsafe_trait_method_and_inherent_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            dep = root / "dep"
            app = root / "app"
            (dep / "src").mkdir(parents=True)
            (app / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text('''[package]
name = "depunsafe"
version = "0.1.0"
edition = "2021"
[workspace]
''')
            (dep / "src/lib.rs").write_text('''pub struct Counter { pub n: u32 }
impl Counter {
    pub unsafe fn inherent_bump(&mut self) { self.n += 1; }
}
pub trait UnsafeBump { unsafe fn trait_bump(&mut self); }
impl UnsafeBump for Counter {
    unsafe fn trait_bump(&mut self) { self.n += 1; }
}
''')
            (app / "Cargo.toml").write_text('''[package]
name = "appunsafe"
version = "0.1.0"
edition = "2021"
[workspace]
[dependencies]
depunsafe = { path = "../dep" }
''')
            (app / "src/lib.rs").write_text('''use depunsafe::{Counter, UnsafeBump};
pub fn inherent_user() -> u32 {
    let mut counter = Counter { n: 1 };
    unsafe { counter.inherent_bump() };
    counter.n
}
pub fn trait_user() -> u32 {
    let mut counter = Counter { n: 1 };
    unsafe { counter.trait_bump() };
    counter.n
}
''')
            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["inherent_user"]["todo"], "method depunsafe::Counter::inherent_bump")
            self.assertIsNone(items["trait_user"]["todo"])
            (port / "cross_crate_test.blood").write_text('''namespace baport

test "cross crate unsafe trait method" {
    assert trait_user() == 2u32
}
''')
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            native = subprocess.run(
                ["blood", "test", "cross_crate_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                native.stdout,
            )

    def test_real_local_binary_pattern_matches_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run([*CLI, checkout / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["local_binary_pattern"]["todo"])

            oracle_src = root / "src"
            oracle_src.mkdir()
            (oracle_src / "main.rs").write_text(r'''
use imageproc::image::{GenericImage, GenericImageView, Luma};
use imageproc::local_binary_patterns::local_binary_pattern;

struct Tiny {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl GenericImageView for Tiny {
    type Pixel = Luma<u8>;
    fn dimensions(&self) -> (u32, u32) { (self.width, self.height) }
    fn get_pixel(&self, x: u32, y: u32) -> Luma<u8> {
        Luma([self.data[(y * self.width + x) as usize]])
    }
}

impl GenericImage for Tiny {
    fn get_pixel_mut(&mut self, _x: u32, _y: u32) -> &mut Luma<u8> {
        unreachable!()
    }
    fn blend_pixel(&mut self, _x: u32, _y: u32, _pixel: Luma<u8>) {
        unreachable!()
    }
    fn put_pixel(&mut self, x: u32, y: u32, pixel: Luma<u8>) {
        self.data[(y * self.width + x) as usize] = pixel[0];
    }
}

fn print_case(image: Tiny, x: u32, y: u32) {
    println!("{:?}", local_binary_pattern(&image, x, y));
}

fn main() {
    print_case(Tiny { width: 3, height: 3, data: vec![6, 11, 14, 9, 10, 10, 19, 0, 22] }, 1, 1);
    print_case(Tiny { width: 3, height: 3, data: vec![6, 11, 14, 9, 10, 10, 19, 0, 22] }, 0, 1);
    print_case(Tiny { width: 3, height: 3, data: vec![1, 2, 3, 4, 5, 6, 7, 8, 9] }, 2, 2);
    print_case(Tiny { width: 0, height: 0, data: vec![] }, 0, 0);
}
''')
            (root / "Cargo.toml").write_text(f'''
[package]
name = "imageproc-lbp-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            expectations = oracle.stdout.splitlines()
            self.assertEqual(len(expectations), 4)

            def option(text):
                if text == "None":
                    return "Option<u8>.None"
                self.assertTrue(text.startswith("Some(") and text.endswith(")"), text)
                return f"Option<u8>.Some({text[5:-1]}u8)"

            cells3 = "[6u8, 11u8, 14u8, 9u8, 10u8, 10u8, 19u8, 0u8, 22u8]"
            inc3 = "[1u8, 2u8, 3u8, 4u8, 5u8, 6u8, 7u8, 8u8, 9u8]"
            cases = [
                (3, 3, cells3, 1, 1, expectations[0]),
                (3, 3, cells3, 0, 1, expectations[1]),
                (3, 3, inc3, 2, 2, expectations[2]),
                (0, 0, "[]", 0, 0, expectations[3]),
            ]
            lines = [
                "namespace baport",
                "",
                "pub struct TinyLbp { width: u32, height: u32, data: Vec<u8> }",
                "",
                "impl BaTrait_image_GenericImageView<Ext_image__Luma<u8>> for TinyLbp {",
                "    fn in_bounds(p: Self, move x: u32, move y: u32) -> bool { x < BaTrait_image_GenericImageView.width(p) && y < BaTrait_image_GenericImageView.height(p) }",
                "    fn pixels(p: Self) -> Ext_image__Pixels<TinyLbp> {",
                "        Ext_image__Pixels<TinyLbp> { image: p.clone(), x: 0u32, y: 0u32, width: p.width, height: p.height }",
                "    }",
                "    fn pixel_CHANNEL_COUNT() -> u8 { 1u8 }",
                "    fn dimensions(arg0: TinyLbp) -> (u32, u32) { (arg0.width, arg0.height) }",
                "    fn get_pixel(arg0: TinyLbp, move arg1: u32, move arg2: u32) -> Ext_image__Luma<u8> {",
                "        Ext_image__Luma<u8> { field0: [arg0.data[(arg2 * arg0.width + arg1).to_u64()]] }",
                "    }",
                "    fn height(arg0: TinyLbp) -> u32 { arg0.height }",
                "    fn pixel_black() -> Ext_image__Luma<u8> { Ext_image__Luma<u8> { field0: [0u8] } }",
                "    fn pixel_blend(mut arg0: Ext_image__Luma<u8>, arg1: Ext_image__Luma<u8>) -> () { () }",
                "    fn pixel_eq(arg0: Ext_image__Luma<u8>, arg1: Ext_image__Luma<u8>) -> bool { arg0.field0[0] == arg1.field0[0] }",
                "    fn pixel_white() -> Ext_image__Luma<u8> { Ext_image__Luma<u8> { field0: [255u8] } }",
                "    fn unsafe_get_pixel(arg0: TinyLbp, move arg1: u32, move arg2: u32) -> Ext_image__Luma<u8> {",
                "        BaTrait_image_GenericImageView.get_pixel(arg0, move arg1, move arg2)",
                "    }",
                "    fn width(arg0: TinyLbp) -> u32 { arg0.width }",
                "}",
                "",
                'test "real local binary pattern" {',
            ]
            for width, height, data, x, y, expected in cases:
                lines.extend([
                    "    {",
                    f"        let image = TinyLbp {{ width: {width}u32, height: {height}u32, data: {data} }}",
                    f"        assert local_binary_pattern<TinyLbp>(image, {x}u32, {y}u32) == {option(expected)}",
                    "    }",
                ])
            lines.append("}")
            (port / "local_binary_test.blood").write_text("\n".join(lines) + "\n")

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "local_binary_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                native.stdout,
            )


if __name__ == "__main__":
    unittest.main()
