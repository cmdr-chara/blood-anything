"""Preserve Rust's unstable selection and the live mutable prefix."""
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

from test_imageproc_compute_intensity import WITNESSES
from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, TOOLCHAIN, installed
from test_imageproc_unsafe_mutable_methods import gray_image, u32_vec
from test_sequence_cursors import installed as rustc_installed

SELECT = "BaSelectNthIndices_u64"
SOURCE = """
pub fn prefix(mut ids: Vec<usize>, keys: &[u64], n: usize) -> Vec<usize> {
    let (a, _, _) = ids.select_nth_unstable_by(n, |i,j| keys[*i].cmp(&keys[*j]));
    a.sort_unstable();
    ids
}
pub fn different(mut ids: Vec<usize>, keys: &[u64], other: &[u64], n: usize) -> Vec<usize> {
    let (a, _, _) = ids.select_nth_unstable_by(n, |i,j| keys[*i].cmp(&other[*j]));
    a.to_vec()
}
pub fn reversed(mut ids: Vec<usize>, keys: &[u64], n: usize) -> Vec<usize> {
    let (a, _, _) = ids.select_nth_unstable_by(n, |i,j| keys[*j].cmp(&keys[*i]));
    a.to_vec()
}
pub fn count(mut ids: Vec<usize>, keys: &[u64], n: usize, calls: &mut usize) -> Vec<usize> {
    let (a, _, _) = ids.select_nth_unstable_by(n, |i,j| {
        *calls += 1;
        keys[*i].cmp(&keys[*j])
    });
    a.to_vec()
}
pub fn owned(mut ids: Vec<usize>, keys: Vec<u64>, n: usize) -> Vec<usize> {
    let (a, _, _) = ids.select_nth_unstable_by(n, move |i,j| keys[*i].cmp(&keys[*j]));
    a.to_vec()
}
pub fn pivot(mut ids: Vec<usize>, keys: &[u64], n: usize) -> usize {
    let (_, p, _) = ids.select_nth_unstable_by(n, |i,j| keys[*i].cmp(&keys[*j]));
    *p
}
"""


def translated(source, port):
    subprocess.run([*CLI, source, port], check=True, stdout=subprocess.PIPE)
    items = json.loads((port / "translation.json").read_text())["functions"]
    return {f["name"]: f for f in items}


def native(case, port, tests, count):
    (port / "prefix_test.blood").write_text("namespace baport\n" + tests)
    run = subprocess.run(
        ["blood", "test", "--db", port.parent / "db", "--engine", "native", "prefix_test.blood"],
        cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), text=True, capture_output=True,
    )
    case.assertEqual(run.returncode, 0, (run.stdout + run.stderr)[-2300:])
    case.assertIn(f"executed={count} passed={count} failed=0 skipped=0 refused=0", run.stdout)


def service(name, n, keys, ids, partition):
    # Replay only the Rust partition. Check the lowered key expression on
    # every input, and trap on an unexpected call when n >= the full width.
    if n >= len(ids):
        steps = "assert false"
    else:
        steps = f"""
        let expected: Vec<u64> = {ids}
        let keys: Vec<u64> = {keys}
        let result: Vec<u64> = {partition}
        assert nth == {n} && values.len() == expected.len()
        for i in 0u64..values.len() {{
            assert values[i] == expected[i] && key(values[i]) == keys[expected[i]]
            values[i] = result[i]
        }}
"""
    return f"""
priv layer {name}: {SELECT} {{
    fn apply(mut values: [u64], nth: u64, key: (u64) -> u64) {{ {steps} }}
}}
"""


@unittest.skipUnless(rustc_installed(), "requires Blood and the pinned rustc-dev nightly")
class SelectedPrefix(unittest.TestCase):
    def test_partition_changes_reach_backing_vector(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, port = root / "input.rs", root / "port"
            source.write_text(SOURCE)
            functions = translated(source, port)
            self.assertIsNone(functions["prefix"]["todo"])
            self.assertEqual(functions["prefix"]["needs"], [SELECT])
            for name in ("different", "reversed", "count", "owned", "pivot"):
                self.assertTrue(functions[name]["todo"], name)

            source.write_text(SOURCE + """
fn main() {
    let ids = vec![6usize, 2, 4, 3, 5, 1, 0];
    let keys = [4u64, 3, 3, 1, 1, 2, 3];
    for n in 0..ids.len() {
        let mut partition = ids.clone();
        partition.select_nth_unstable_by(n, |i, j| keys[*i].cmp(&keys[*j]));
        println!("{n}|{keys:?}|{ids:?}|{partition:?}|{:?}", prefix(ids.clone(), &keys, n));
    }
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "+" + TOOLCHAIN, source, "-o", binary], check=True)
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertEqual(len(rows), 7)
            tests = []
            for row in rows:
                n, keys, ids, partition, expected = map(json.loads, row.split("|"))
                tests.append(service(f"Select{n}", n, keys, ids, partition))
                tests.append(f"""
test "select {n}" {{
    let data: Vec<u64> = {ids}
    let keys: Vec<u64> = {keys}
    let got = provide {{ Select{n} }} {{ prefix(move data, keys[..], {n}) }}
    let expected: Vec<u64> = {expected}
    assert got == expected
}}
""")
            native(self, port, "".join(tests), len(rows))

    def test_only_shared_direct_fields_and_verified_pixels(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, port = root / "input.rs", root / "port"
            source.write_text("""
use std::slice::ChunksExact;
pub struct Table { pub bytes: Vec<u8> }
pub fn direct(t: &Table, n: usize) -> ChunksExact<'_, u8> { t.bytes.chunks_exact(n) }
pub fn mutable(t: &mut Table, n: usize) -> ChunksExact<'_, u8> { t.bytes.chunks_exact(n) }
pub struct Proxy(Table);
impl std::ops::Deref for Proxy {
    type Target = Table;
    fn deref(&self) -> &Table { &self.0 }
}
pub fn indirect(t: &Proxy, n: usize) -> ChunksExact<'_, u8> { t.bytes.chunks_exact(n) }
pub struct Luma<T>(pub [T; 1]);
pub struct Rgb<T>(pub [T; 3]);
trait Pixel { fn to_rgb(&self) -> Rgb<u8>; }
impl Pixel for Luma<u8> { fn to_rgb(&self) -> Rgb<u8> { Rgb([33, 44, 55]) } }
pub fn custom(gray: Luma<u8>) -> Rgb<u8> { gray.to_rgb() }
""")
            items = translated(source, port)
            self.assertTrue(items["mutable"]["todo"])
            self.assertTrue(items["indirect"]["todo"])
            native(self, port, """
test "fixed field and local Pixel" {
    let table = Table { bytes: [3u8, 8u8, 10u8] }
    let chunks = direct(table, 2u64)
    assert chunks.v.len() == 2u64 && chunks.v[1] == 8u8
    assert chunks.rem.len() == 1u64 && chunks.rem[0] == 10u8
    let gray = Luma<u8> { field0: [17u8] }
    let rgb = custom(move gray)
    assert rgb.field0[0] == 33u8 && rgb.field0[1] == 44u8 && rgb.field0[2] == 55u8
}
""", 1)

    @unittest.skipUnless(installed(), "requires the pinned imageproc checkout")
    def test_only_direct_component_array_snapshots(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "parts/src").mkdir(parents=True)
            (root / "parts/Cargo.toml").write_text("""
[package]
name = "parts"
version = "0.1.0"
edition = "2021"
""")
            (root / "parts/src/lib.rs").write_text("""
pub trait View: Copy {
    type Element: Copy;
    fn parts(&self) -> &[Self::Element];
}
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct Full<T>(pub [T; 2]);
impl<T: Copy> View for Full<T> {
    type Element = T;
    fn parts(&self) -> &[T] { &self.0 }
}
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct Tail<T>(pub [T; 2]);
impl<T: Copy> View for Tail<T> {
    type Element = T;
    fn parts(&self) -> &[T] { &self.0[1..] }
}
""")
            manifest = root / "Cargo.toml"
            manifest.write_text(f"""
[package]
name = "component-reader"
version = "0.1.0"
edition = "2021"
[dependencies]
parts = {{ path = "parts" }}
imageproc = {{ path = {json.dumps(str(IMAGEPROC.resolve()))}, default-features = false }}
""")
            (root / "src/lib.rs").write_text("""
use imageproc::image::{ImageBuffer, Pixel};
use parts::{Full, Tail, View};
pub fn expand<P: Pixel, Q: View, F: Fn(P) -> Q>(
    data: &ImageBuffer<P, Vec<P::Subpixel>>, f: F,
) -> Vec<Q::Element> {
    let mut out = Vec::new();
    for pixel in data.pixels() {
        out.extend_from_slice(f(*pixel).parts());
    }
    out
}
pub fn both<P: Pixel<Subpixel = u8>>(data: &ImageBuffer<P, Vec<u8>>) -> Vec<u8> {
    expand(data, |_| Full([8, 9]))
}
pub fn tail<P: Pixel<Subpixel = u8>>(data: &ImageBuffer<P, Vec<u8>>) -> Vec<u8> {
    expand(data, |_| Tail([8, 9]))
}
""")
            port = root / "port"
            items = translated(manifest, port)
            self.assertIsNone(items["expand"]["todo"])
            self.assertIsNone(items["both"]["todo"])
            self.assertTrue(items["tail"]["todo"])
            subprocess.run(["blood", "check", "--json", "--all-errors"], cwd=port, check=True,
                           stdout=subprocess.DEVNULL)

    @unittest.skipUnless(installed(), "requires the pinned imageproc checkout")
    def test_pinned_vertical_seams_match_rust(self):
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=IMAGEPROC, text=True)
        self.assertEqual(actual.strip(), pinned["image-rs/imageproc"])
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "Cargo.toml").write_text(f"""
[package]
name = "selection-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
imageproc = {{ path = {json.dumps(str(IMAGEPROC.resolve()))}, default-features = false }}
""")
            (root / "src").mkdir()
            (root / "src/main.rs").write_text("""
#![allow(deprecated)]
use imageproc::image::{GrayImage, Luma};
use imageproc::seam_carving::{
    draw_vertical_seams, draw_vertical_seams_by_energy, find_vertical_seams, find_vertical_seam,
    remove_vertical_seam, remove_vertical_seams, shrink_width,
};
fn main() {
    for (w, h, k, flat) in [
        (2u32, 1u32, 0usize, false), (4, 3, 1, false), (7, 4, 3, false),
        (5, 6, 5, false), (5, 2, 8, false), (24, 3, 13, true), (32, 5, 1, true),
    ] {
        let image = GrayImage::from_fn(w, h, |x, y| {
            Luma([if flat { 27 } else { ((x * 53 + y * 29 + x * y * 11) % 251) as u8 }])
        });
        let seams = find_vertical_seams(&image);
        let keys = seams.seam_energies();
        let mut order: Vec<_> = (0..keys.len()).collect();
        if k < keys.len() {
            order.select_nth_unstable_by(k, |a, b| keys[*a].cmp(&keys[*b]));
        }
        let paths = seams.to_vec_lowest(k);
        if k == 1 {
            assert_eq!(format!("{:?}", find_vertical_seam(&image)), format!("{:?}", paths[0]));
        }
        // Drawing expects coordinates relative to each successively reduced image.
        let mut current = image.clone();
        let mut overlay = Vec::new();
        for start in [0, 2, 1].into_iter().take(k.min(w as usize - 1)) {
            let seam = find_vertical_seams(&current).get_seam(start);
            current = remove_vertical_seam(&current, &seam);
            overlay.push(seam);
        }
        let drawn = draw_vertical_seams(&image, &overlay).into_raw();
        let colored = draw_vertical_seams_by_energy(&image, &seams, k).into_raw();
        let reduced = if k < keys.len() {
            let removed = remove_vertical_seams(&image, &seams, k);
            assert_eq!(removed, shrink_width(&image, w - k as u32));
            removed.into_raw()
        } else {
            vec![]
        };
        println!("{w}|{h}|{k}|{:?}|{keys:?}|{order:?}|{:?}|{reduced:?}|{drawn:?}|{colored:?}|{paths:?}|{overlay:?}",
                 image.as_raw(), seams.lowest_energy_seams(k));
    }
}
""")
            rows = subprocess.check_output(
                ["cargo", "+" + TOOLCHAIN, "run", "--quiet"], cwd=root, text=True,
            ).splitlines()
            self.assertEqual(len(rows), 7)
            port = root / "port"
            methods = translated(IMAGEPROC / "Cargo.toml", port)
            prefix = "seam_carving__VerticalSeams_"
            for name in (prefix + "lowest_energy_seams", prefix + "to_vec_lowest", "find_vertical_seam",
                         "remove_vertical_seams", "shrink_width", "draw_vertical_seams_by_energy"):
                self.assertIsNone(methods[name]["todo"])
                self.assertEqual(methods[name]["needs"], [SELECT])
            self.assertIsNone(methods["draw_vertical_seams"]["todo"])
            tests = [WITNESSES]
            for i, row in enumerate(rows):
                *items, paths, overlay = row.split("|")
                w, h, n, data, keys, partition, expected, reduced, drawn, colored = map(json.loads, items)
                expected_paths = re.findall(r"VerticalSeam\((\[[^]]*\])\)", paths)
                self.assertEqual(len(expected_paths), len(expected))
                overlay_paths = re.findall(r"VerticalSeam\((\[[^]]*\])\)", overlay)
                self.assertEqual(len(overlay_paths), min(n, w - 1, 3))
                inputs = ", ".join(
                    f"VerticalSeam {{ field0: [{u32_vec(json.loads(path))}] }}" for path in overlay_paths
                )
                tests.append(service(f"Select{i}", n, keys, list(range(w)), partition))
                tests.append(f"""
test "vertical seams {i}" {{
    let image = {gray_image(w, h, data)}
    let seams = find_vertical_seams<Ext_image__Luma<u8>>(image)
    provide {{ Select{i} }} {{
        let expected: Vec<u64> = {expected}
        assert {prefix}lowest_energy_seams(seams, {n}) == expected
        let paths = {prefix}to_vec_lowest(seams, {n})
        assert paths.len() == {len(expected)}
""")
                for j, path in enumerate(expected_paths):
                    tests.append(f"        let path{j}: Vec<u32> = {path}\n")
                    tests.append(f"        assert paths[{j}].field0 == path{j}\n")
                if n == 1:
                    tests.append("        assert find_vertical_seam<Ext_image__Luma<u8>>(image).field0 == path0\n")
                tests.append(f"""
        let colored: Vec<u8> = {colored}
        let energy = draw_vertical_seams_by_energy<Ext_image__Luma<u8>>(image, seams, {n})
        assert energy.width == {w} && energy.height == {h} && energy.data == colored
        let drawn: Vec<u8> = {drawn}
        let overlay: Vec<VerticalSeam> = [{inputs}]
        let painted = draw_vertical_seams(image, overlay[..])
        assert painted.width == {w} && painted.height == {h} && painted.data == drawn
""")
                if n < w:
                    tests.append(f"""
        let reduced: Vec<u8> = {reduced}
        let removed = remove_vertical_seams<u8, Ext_image__Luma<u8>>(image, seams, {n})
        assert removed.width == {w-n} && removed.height == {h} && removed.data == reduced
        let shrunk = shrink_width<Ext_image__Luma<u8>>(image, {w-n})
        assert shrunk.width == {w-n} && shrunk.height == {h} && shrunk.data == reduced
""")
                tests.append("    }\n}\n")
            native(self, port, "".join(tests), len(rows))
