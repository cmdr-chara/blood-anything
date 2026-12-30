"""Differential coverage for lexicographic ordering of scalar tuples."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_unsafe_function_bodies import CLI, TOOLCHAIN, installed
from test_imageproc_mir_oracle import IMAGEPROC, ROOT, installed as imageproc_installed


SOURCE = r'''
fn bump(counter: &mut u32, value: u32) -> u32 {
    *counter += 1;
    value
}

pub fn tuple_lt(a: (u32, u32), b: (u32, u32)) -> bool { a < b }
pub fn tuple_le(a: (u32, u32), b: (u32, u32)) -> bool { a <= b }
pub fn tuple_gt(a: (u32, u32), b: (u32, u32)) -> bool { a > b }
pub fn tuple_ge(a: (u32, u32), b: (u32, u32)) -> bool { a >= b }
pub fn tuple_nested(a: (u32, (u8, bool)), b: (u32, (u8, bool))) -> bool { a < b }
pub fn tuple_unit(a: ((), u32), b: ((), u32)) -> bool { a < b }
pub fn tuple_float_lt(a: (f64, u32), b: (f64, u32)) -> bool { a < b }
pub fn tuple_float_le(a: (f64, u32), b: (f64, u32)) -> bool { a <= b }
pub fn tuple_float_ge(a: (f64, u32), b: (f64, u32)) -> bool { a >= b }

pub fn ordered_effect(counter: &mut u32) -> bool {
    (bump(counter, 1), bump(counter, 2)) < (bump(counter, 1), bump(counter, 3))
}

pub fn caller(a: u32, b: u32) -> bool {
    tuple_lt((a, b), (a, b + 1))
}

pub fn tuple_wide(a: (u128, u32), b: (u128, u32)) -> bool { a < b }
pub fn tuple_char(a: (char, u32), b: (char, u32)) -> bool { a < b }
pub fn tuple_generic<T: PartialOrd>(a: (T, T), b: (T, T)) -> bool { a < b }
'''


@unittest.skipUnless(installed(), "requires Blood and pinned rustc")
class TupleOrdering(unittest.TestCase):
    def test_scalar_tuple_ordering_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "fixture.rs"
            fixture.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, fixture, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            positive = [
                "tuple_lt", "tuple_le", "tuple_gt", "tuple_ge", "tuple_nested",
                "tuple_unit", "tuple_float_lt", "tuple_float_le", "tuple_float_ge",
                "ordered_effect", "caller",
            ]
            for name in positive:
                self.assertIsNone(items[name]["todo"], name)
            for name in ["tuple_wide", "tuple_char", "tuple_generic"]:
                self.assertEqual(items[name]["todo"], "overloaded binary operation", name)

            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + r'''
fn print_u32(name: &str, a: (u32, u32), b: (u32, u32)) {
    println!("{}:{},{},{},{}", name, tuple_lt(a, b), tuple_le(a, b), tuple_gt(a, b), tuple_ge(a, b));
}

fn main() {
    print_u32("forward", (1, 2), (1, 3));
    print_u32("equal", (1, 2), (1, 2));
    print_u32("first", (2, 0), (1, 99));
    print_u32("backward", (1, 3), (1, 2));
    println!("nested:{}", tuple_nested((7, (2, false)), (7, (2, true))));
    println!("unit:{}", tuple_unit(((), 1), ((), 2)));
    println!("float_nan:{},{},{}", tuple_float_lt((f64::NAN, 1), (f64::NAN, 2)), tuple_float_le((f64::NAN, 1), (f64::NAN, 1)), tuple_float_ge((f64::NAN, 1), (f64::NAN, 1)));
    println!("float_forward:{},{},{}", tuple_float_lt((1.0, 2), (1.0, 3)), tuple_float_le((1.0, 2), (1.0, 2)), tuple_float_ge((1.0, 2), (1.0, 2)));
    println!("float_zero:{},{},{}", tuple_float_lt((-0.0, 2), (0.0, 1)), tuple_float_le((-0.0, 2), (0.0, 2)), tuple_float_ge((-0.0, 2), (0.0, 2)));
    println!("float_inf:{},{},{}", tuple_float_lt((f64::NEG_INFINITY, 9), (f64::INFINITY, 0)), tuple_float_le((f64::INFINITY, 0), (f64::INFINITY, 0)), tuple_float_ge((f64::INFINITY, 0), (f64::NEG_INFINITY, 9)));
    let mut counter = 0;
    let ordered = ordered_effect(&mut counter);
    println!("effect:{},{}", ordered, counter);
    println!("caller:{}", caller(9, 4));
}
''')
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", oracle, "-o", root / "oracle"],
                check=True,
            )
            rows = {}
            for line in subprocess.check_output([root / "oracle"], text=True).splitlines():
                name, values = line.split(":", 1)
                rows[name] = values.split(",")

            lines = ["namespace baport", 'test "tuple ordering" {']
            u32_cases = {
                "forward": ((1, 2), (1, 3)),
                "equal": ((1, 2), (1, 2)),
                "first": ((2, 0), (1, 99)),
                "backward": ((1, 3), (1, 2)),
            }
            for name, (a, b) in u32_cases.items():
                expected = rows[name]
                for index, function in enumerate(["tuple_lt", "tuple_le", "tuple_gt", "tuple_ge"]):
                    lines.append(
                        f"    assert {function}(({a[0]}u32, {a[1]}u32), ({b[0]}u32, {b[1]}u32)) == {expected[index]}"
                    )
            lines.extend([
                f"    assert tuple_nested((7u32, (2u8, false)), (7u32, (2u8, true))) == {rows['nested'][0]}",
                f"    assert tuple_unit(((), 1u32), ((), 2u32)) == {rows['unit'][0]}",
            ])
            nan = rows["float_nan"]
            lines.extend([
                f"    assert tuple_float_lt((std.f64.NAN, 1u32), (std.f64.NAN, 2u32)) == {nan[0]}",
                f"    assert tuple_float_le((std.f64.NAN, 1u32), (std.f64.NAN, 1u32)) == {nan[1]}",
                f"    assert tuple_float_ge((std.f64.NAN, 1u32), (std.f64.NAN, 1u32)) == {nan[2]}",
            ])
            forward = rows["float_forward"]
            lines.extend([
                f"    assert tuple_float_lt((1f64, 2u32), (1f64, 3u32)) == {forward[0]}",
                f"    assert tuple_float_le((1f64, 2u32), (1f64, 2u32)) == {forward[1]}",
                f"    assert tuple_float_ge((1f64, 2u32), (1f64, 2u32)) == {forward[2]}",
            ])
            zero = rows["float_zero"]
            lines.extend([
                f"    assert tuple_float_lt((-0f64, 2u32), (0f64, 1u32)) == {zero[0]}",
                f"    assert tuple_float_le((-0f64, 2u32), (0f64, 2u32)) == {zero[1]}",
                f"    assert tuple_float_ge((-0f64, 2u32), (0f64, 2u32)) == {zero[2]}",
            ])
            inf = rows["float_inf"]
            lines.extend([
                f"    assert tuple_float_lt((std.f64.NEG_INFINITY, 9u32), (std.f64.INFINITY, 0u32)) == {inf[0]}",
                f"    assert tuple_float_le((std.f64.INFINITY, 0u32), (std.f64.INFINITY, 0u32)) == {inf[1]}",
                f"    assert tuple_float_ge((std.f64.INFINITY, 0u32), (std.f64.NEG_INFINITY, 9u32)) == {inf[2]}",
                "    {",
                "        let counter = 0u32",
                "        let ordered = ordered_effect(mut counter)",
                f"        assert ordered == {rows['effect'][0]}",
                f"        assert counter == {rows['effect'][1]}u32",
                "    }",
                f"    assert caller(9u32, 4u32) == {rows['caller'][0]}",
                "}",
            ])
            (port / "tuple_ordering_test.blood").write_text("\n".join(lines) + "\n")

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "tuple_ordering_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                native.stdout,
            )

    @unittest.skipUnless(imageproc_installed(), "requires the pinned imageproc checkout")
    def test_real_contains_greater_value_matches_rust(self):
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
            self.assertIsNone(items["contains_greater_value"]["todo"])

            oracle_src = root / "src"
            oracle_src.mkdir()
            source = (checkout / "src/suppress.rs").read_text()
            start = source.index("fn contains_greater_value<")
            end = source.index("\n}", start) + 2
            (oracle_src / "main.rs").write_text(r'''
use imageproc::image::{GenericImage, ImageBuffer, Luma, Primitive};

''' + source[start:end] + r'''

fn image() -> ImageBuffer<Luma<u32>, Vec<u32>> {
    ImageBuffer::from_raw(3, 3, vec![5u32, 1, 2, 3, 4, 6, 7, 8, 9]).unwrap()
}

fn main() {
    let cases = [
        (1, 1, 4, 0, 3, 0, 3),
        (2, 2, 9, 0, 3, 0, 3),
        (1, 1, 9, 0, 3, 0, 3),
        (0, 0, 5, 0, 3, 0, 3),
        (1, 1, 4, 1, 1, 1, 1),
    ];
    for case in cases {
        println!("{}", contains_greater_value(&image(), case.0, case.1, case.2, case.3, case.4, case.5, case.6));
    }
}
''')
            (root / "Cargo.toml").write_text(f'''
[package]
name = "imageproc-contains-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
''')
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            expectations = oracle.stdout.splitlines()
            self.assertEqual(len(expectations), 5)

            data = "[5u32, 1u32, 2u32, 3u32, 4u32, 6u32, 7u32, 8u32, 9u32]"
            cases = [
                (1, 1, 4, 0, 3, 0, 3),
                (2, 2, 9, 0, 3, 0, 3),
                (1, 1, 9, 0, 3, 0, 3),
                (0, 0, 5, 0, 3, 0, 3),
                (1, 1, 4, 1, 1, 1, 1),
            ]
            lines = [
                "namespace baport",
                "",
                "pub struct TinyContains { width: u32, height: u32, data: Vec<u32> }",
                "",
                "impl BaTrait_image_GenericImageView<Ext_image__Luma<u32>> for TinyContains {",
                "    fn in_bounds(p: Self, move x: u32, move y: u32) -> bool { x < BaTrait_image_GenericImageView.width(p) && y < BaTrait_image_GenericImageView.height(p) }",
                "    fn pixels(p: Self) -> Ext_image__Pixels<TinyContains> {",
                "        Ext_image__Pixels<TinyContains> { image: p.clone(), x: 0u32, y: 0u32, width: p.width, height: p.height }",
                "    }",
                "    fn pixel_CHANNEL_COUNT() -> u8 { 1u8 }",
                "    fn dimensions(arg0: TinyContains) -> (u32, u32) { (arg0.width, arg0.height) }",
                "    fn get_pixel(arg0: TinyContains, move arg1: u32, move arg2: u32) -> Ext_image__Luma<u32> {",
                "        Ext_image__Luma<u32> { field0: [arg0.data[(arg2 * arg0.width + arg1).to_u64()]] }",
                "    }",
                "    fn height(arg0: TinyContains) -> u32 { arg0.height }",
                "    fn pixel_black() -> Ext_image__Luma<u32> { Ext_image__Luma<u32> { field0: [0u32] } }",
                "    fn pixel_blend(mut arg0: Ext_image__Luma<u32>, arg1: Ext_image__Luma<u32>) -> () { () }",
                "    fn pixel_eq(arg0: Ext_image__Luma<u32>, arg1: Ext_image__Luma<u32>) -> bool { arg0.field0[0] == arg1.field0[0] }",
                "    fn pixel_white() -> Ext_image__Luma<u32> { Ext_image__Luma<u32> { field0: [255u32] } }",
                "    fn unsafe_get_pixel(arg0: TinyContains, move arg1: u32, move arg2: u32) -> Ext_image__Luma<u32> {",
                "        BaTrait_image_GenericImageView.get_pixel(arg0, move arg1, move arg2)",
                "    }",
                "    fn width(arg0: TinyContains) -> u32 { arg0.width }",
                "}",
                "",
                'test "real contains greater value" {',
            ]
            for case, expected in zip(cases, expectations):
                x, y, v, y0, y1, x0, x1 = case
                lines.extend([
                    "    {",
                    f"        let image = TinyContains {{ width: 3u32, height: 3u32, data: {data} }}",
                    f"        assert contains_greater_value<TinyContains, u32>(image, {x}u32, {y}u32, {v}u32, {y0}u32, {y1}u32, {x0}u32, {x1}u32) == {expected}",
                    "    }",
                ])
            lines.append("}")
            (port / "contains_test.blood").write_text("\n".join(lines) + "\n")

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "contains_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                native.stdout,
            )


if __name__ == "__main__":
    unittest.main()
