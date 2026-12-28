"""Compare row construction, traversal and counts against pinned image."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, ROOT, TOOLCHAIN, installed


ORACLE = r"""
use image::{GrayImage, ImageBuffer, LumaA, Rgba};

fn main() {
    macro_rules! pixel_case {
        ($pixel:ident, $channel:ty, $channels:expr) => {{
            let data = (1..=6 * $channels).map(|v| v as $channel).collect::<Vec<_>>();
            let image = ImageBuffer::<$pixel<$channel>, _>::from_raw(3, 2, data).unwrap();
            let mut rows = image.rows();
            print!("{} {} {}", stringify!($pixel), stringify!($channel), rows.len());
            let first = rows.next().unwrap();
            let last = rows.next_back().unwrap();
            assert!(rows.next().is_none() && rows.next_back().is_none());
            for pixel in first.iter().chain(last) {
                for value in pixel.0 { print!(" {value}"); }
            }
            println!();
        }};
    }
    pixel_case!(LumaA, u8, 2);
    pixel_case!(LumaA, u16, 2);
    pixel_case!(Rgba, u8, 4);
    pixel_case!(Rgba, u16, 4);
    for (width, height) in [(0, 3), (3, 0), (1, 1), (2, 4), (5, 3)] {
        let image = GrayImage::new(width, height);
        let mut rows = image.rows();
        let mut numbered = image.enumerate_rows();
        for step in 0..=height + 1 {
            let (low, high) = rows.size_hint();
            let (first, last) = numbered.size_hint();
            println!("{width} {height} {step} {} {low} {} {} {first} {}",
                     rows.len(), high.unwrap(), numbered.len(), last.unwrap());
            if step % 2 == 0 {
                rows.next();
            } else {
                rows.next_back();
            }
            numbered.next();
        }
    }
    for (width, height) in [(0, 3), (3, 0), (1, 1), (1, 4), (3, 2), (5, 3)] {
        let image = GrayImage::from_fn(width, height, |x, y| image::Luma([(y * width + x + 7) as u8]));
        let mut numbered = image.enumerate_rows();
        print!("{width} {height}");
        for _ in 0..height + 2 {
            print!("|{} ", numbered.len());
            if let Some((row, pixels)) = numbered.next() {
                print!("{row}");
                for (x, y, pixel) in pixels {
                    print!(" {x} {y} {}", pixel.0[0]);
                }
            } else {
                print!("-1");
            }
        }
        println!();
        let mut pixels = image.enumerate_pixels();
        print!("{width} {height}");
        for _ in 0..width * height + 2 {
            let mut copy = pixels.clone();
            print!("|{copy:?}|");
            let cloned = copy.next();
            let (low, high) = pixels.size_hint();
            print!(" {} {low} {}", pixels.len(), high.unwrap());
            let original = pixels.next();
            assert_eq!(cloned, original);
            match original {
                Some((x, y, p)) => print!(" {x} {y} {}", p.0[0]),
                None => print!(" -1 -1 -1"),
            }
        }
        println!();
    }
}
"""


def constructor_case(line):
    pixel, channel, length, *expected = line.split()
    item = f"{pixel}<{channel}>"
    channels = len(expected) // 6
    data = []
    for index in range(6):
        values = ", ".join(f"{index * channels + offset + 1}{channel}" for offset in range(channels))
        data.append(f"{item} {{ field0: [{values}] }}")
    cases = []
    for suffix in (f"<{item}>", f"__color__{pixel}_{channel}_"):
        checks = [
            f"    assert {'first' if i < 3 * channels else 'last'}[{i // channels % 3}]"
            f".field0[{i % channels}] == {value}{channel}"
            for i, value in enumerate(expected)
        ]
        cases.append(f"""
test "construct rows {suffix}" {{
    let data = [{', '.join(data)}]
    let rows = images__buffer__Rows__a__P__with_image{suffix}(data, 3u32, 2u32)
    assert images__buffer__Rows__a__P__len<{item}>(rows) == {length}u64
    assert rows.pixels.chunk_size == 3u64
    assert rows.pixels.rem.len() == 0u64
    assert rows.pixels.v.len() == 6u64
    let first = images__buffer__Rows__a__P__next{suffix}(mut rows) ?? data[..0]
    assert first.len() == 3u64
{chr(10).join(checks[:3 * channels])}
    assert images__buffer__Rows__a__P__len<{item}>(rows) == 1u64
    let last = images__buffer__Rows__a__P__next_back<{item}>(mut rows) ?? data[..0]
    assert last.len() == 3u64
{chr(10).join(checks[3 * channels:])}
    assert images__buffer__Rows__a__P__len<{item}>(rows) == 0u64
    assert (images__buffer__Rows__a__P__next{suffix}(mut rows) ?? data[..1]).len() == 1u64
    assert (images__buffer__Rows__a__P__next_back<{item}>(mut rows) ?? data[..1]).len() == 1u64
}}
""")
    return "".join(cases)


def row_case(line):
    width, height, step, length, low, high, count, first, last = map(int, line.split())
    pixels = width * height
    advances = []
    for index in range(step):
        method = "next" if index % 2 == 0 else "next_back"
        size = width if index < height else 0
        advances.append(
            f"    assert (images__buffer__Rows__a__P__{method}<Luma<u8>>(mut rows)"
            f" ?? data[..0]).len() == {size}u64"
        )
    return f"""
test "remaining rows {width} by {height} after {step}" {{
    let data = [Luma<u8> {{ field0: [0u8] }}; {max(1, pixels)}]
    let rows = images__buffer__Rows__a__P__with_image<Luma<u8>>(
        data[..{pixels}], {width}u32, {height}u32
    )
{chr(10).join(advances)}
    assert rows.pixels.chunk_size == {max(1, width)}u64
    assert images__buffer__Rows__a__P__len<Luma<u8>>(rows) == {length}u64
    assert images__buffer__Rows__a__P__size_hint<Luma<u8>>(rows) == ({low}u64, Option<u64>.Some({high}u64))
    let numbered = EnumerateRows<Luma<u8>> {{ rows: rows, y: {step}u32, width: {width}u32 }}
    assert images__buffer__EnumerateRows__a__P__len<Luma<u8>>(numbered) == {count}u64
    assert images__buffer__EnumerateRows__a__P__size_hint<Luma<u8>>(numbered) == ({first}u64, Option<u64>.Some({last}u64))
}}
"""


def numbered_case(line):
    dimensions, *states = line.split("|")
    width, height = map(int, dimensions.split())
    assert len(states) == height + 2
    data = ", ".join(f"Luma<u8> {{ field0: [{i + 7}u8] }}" for i in range(max(1, width * height)))
    prefix = "images__buffer__EnumerateRows__a__P"
    pixel = "images__buffer__EnumeratePixels__a__P__next<Luma<u8>>"
    checks = []
    for index, state in enumerate(states):
        count, row, *values = map(int, state.split())
        checks.extend([
            f"    assert {prefix}__len<Luma<u8>>(it) == {count}u64",
            f"    let item{index} = {prefix}__next<Luma<u8>>(mut it)",
            f"    assert it.y == {index + 1}u32",
        ])
        if row == -1:
            checks.append(f"    assert match move item{index} {{ .None => true, .Some(_) => false }}")
            continue
        assert len(values) == 3 * width
        checks.extend([
            f"    match move item{index} {{ .None => {{ assert false }}, .Some(pair) => {{",
            f"        assert pair.0 == {row}u32",
            "        let pixels = move pair.1",
        ])
        for offset in range(0, len(values), 3):
            x, y, value = values[offset:offset + 3]
            checks.append(
                f"        assert match {pixel}(mut pixels) {{ .None => false, .Some(p) => "
                f"p.0 == {x}u32 && p.1 == {y}u32 && p.2.field0[0] == {value}u8 }}"
            )
        checks.extend([
            f"        assert match {pixel}(mut pixels) {{ .None => true, .Some(_) => false }}",
            "    } }",
        ])
    return f"""
test "numbered rows {width} by {height}" {{
    let data = [{data}]
    let rows = images__buffer__Rows__a__P__with_image<Luma<u8>>(
        data[..{width * height}], {width}u32, {height}u32
    )
    let it = EnumerateRows<Luma<u8>> {{ rows: rows, y: 0u32, width: {width}u32 }}
{chr(10).join(checks)}
}}
"""


def pixel_case(line):
    dimensions, *states = line.split("|")
    width, height = map(int, dimensions.split())
    assert len(states) == 2 * (width * height + 2)
    data = ", ".join(f"Luma<u8> {{ field0: [{i + 7}u8] }}" for i in range(width * height))
    prefix = "images__buffer__EnumeratePixels__a__P"
    checks = []
    for index in range(0, len(states), 2):
        debug, values = states[index:index + 2]
        length, low, high, x, y, value = map(int, values.split())
        checks.extend([
            f"    let copy{index} = images__buffer__EnumeratePixels_____P__clone<Luma<u8>>(it)",
            f'    assert images__buffer__EnumeratePixels_____P__fmt_debug<Luma<u8>>(copy{index}) == "{debug}"',
            f"    let cloned{index} = {prefix}__next<Luma<u8>>(mut copy{index})",
            f'    assert images__buffer__EnumeratePixels_____P__fmt_debug<Luma<u8>>(it) == "{debug}"',
            f"    assert {prefix}__len<Luma<u8>>(it) == {length}u64",
            f"    assert {prefix}__size_hint<Luma<u8>>(it) == ({low}u64, Option<u64>.Some({high}u64))",
            f"    let item{index} = {prefix}__next<Luma<u8>>(mut it)",
        ])
        for item in (f"cloned{index}", f"item{index}"):
            if value < 0:
                checks.append(f"    assert match {item} {{ .None => true, .Some(_) => false }}")
            else:
                checks.append(
                    f"    assert match {item} {{ .None => false, .Some(p) => "
                    f"p.0 == {x}u32 && p.1 == {y}u32 && p.2.field0[0] == {value}u8 }}"
                )
    return f"""
test "enumerate pixels {width} by {height}" {{
    let data: Vec<Luma<u8>> = [{data}]
    let it = EnumeratePixels<Luma<u8>> {{
        pixels: (move data, (0u64, {width * height}u64)), x: 0u32, y: 0u32, width: {width}u32
    }}
{chr(10).join(checks)}
}}
"""


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageRowCounts(unittest.TestCase):
    def test_remaining_rows(self):
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=IMAGE, text=True)
        self.assertEqual(head.strip(), pinned["image-rs/image"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(ORACLE)
            (root / "Cargo.toml").write_text(f"""[package]
name = "image-row-counts"
version = "0.1.0"
edition = "2021"
[dependencies]
image = {{ path = "{IMAGE.resolve().as_posix()}", default-features = false }}
""")
            lines = subprocess.check_output(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"], cwd=root, text=True
            ).splitlines()
            self.assertEqual(len(lines), 37)
            port = root / "port"
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            snapshots = [
                entry["todo"] for entry in report["instances"]
                if entry["rust"] == "images::buffer::ImageBuffer::<P, Container>::rows"
            ]
            self.assertEqual(snapshots, ["borrowed aggregate from temporary slice snapshot"] * 4)
            fixture = port / "rows_test.blood"
            fixture.write_text("""namespace baport
impl BaTrait_std_marker_Copy for Luma<u8> {
    fn copy_value(value: Luma<u8>) -> Luma<u8> { value }
}
impl BaTrait_std_fmt_Debug for Luma<u8> {
    fn debug_text(value: Luma<u8>) -> str { color__Luma_T__fmt_debug<u8>(value) }
}
""" + "".join(map(constructor_case, lines[:4]))
                + "".join(map(row_case, lines[4:25]))
                + "".join(map(numbered_case, lines[25::2]))
                + "".join(map(pixel_case, lines[26::2])))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--all-errors", "--json", "--db", root / "check.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            result = json.loads(check.stdout)
            self.assertTrue(result["ok"])
            self.assertEqual(result["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", fixture.name, "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output)
            self.assertIn("picked=41 executed=41 passed=41 failed=0 skipped=0 refused=0", output)
