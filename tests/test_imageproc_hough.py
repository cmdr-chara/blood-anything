"""Compare Rust and native Blood for local maxima and Hough voting."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

from test_imageproc_edges import image
from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed


BUFFER = "Ext_image__ImageBuffer<Ext_image__Luma<u32>, Vec<u32>>"
DIRECT = f"suppress_non_maximum<{BUFFER}, u32>"
SUFFIX = "__image__ImageBuffer_image__Luma_u32___std__vec__Vec_u32___u32"
SPECIALIZED = "suppress_non_maximum" + SUFFIX
PROBES = """
/// A second alignment and a narrower scalar in a concrete Rust caller.
pub fn maxima16(buf: &Image<Luma<u16>>, r: u32) -> Image<Luma<u16>> {
    suppress_non_maximum(buf, r)
}

/// Exercise the two argument effects in the translated caller.
pub fn maxima_order(buf: &Image<Luma<u32>>, r: u32) -> (Image<Luma<u32>>, u32) {
    let mut trace = 0;
    let result = suppress_non_maximum(
        { trace = trace * 10 + 1; buf },
        { trace = trace * 10 + 2; next_radius(r) },
    );
    (result, trace)
}

/// Overflow before entering suppression.
pub fn next_radius(r: u32) -> u32 {
    r + 1
}

/// Return the complete table, including angles that get no votes.
pub fn angle_table(n: u32) -> Vec<(f32, f32)> {
    (0..n).map(|i| (i as f32).to_radians()).map(f32::sin_cos).collect()
}

/// Exercise the f64 function item on a sequence with a recorded effect.
pub fn double_table(n: u32) -> (Vec<(f64, f64)>, u32) {
    let mut trace = 0;
    let table = (0..n).map(|i| {
        trace = trace * 10 + i + 1;
        i as f64
    }).map(f64::sin_cos).collect();
    (table, trace)
}

/// A local function named like a float intrinsic, with different results.
pub fn sin_cos(x: f32) -> (f32, f32) {
    (x, -x)
}

/// A local function item must not acquire the standard library semantics.
pub fn other_table(n: u32) -> Vec<(f32, f32)> {
    (0..n).map(|i| i as f32).map(sin_cos).collect()
}
"""

# Provide the concrete trait dictionary for direct invocation of the generic
# function. The specialized function separately translates the dependency MIR.
def witness(channel, maximum):
    buffer = BUFFER.replace("u32", channel)
    return """
impl BaTrait_num_Zero for @T {
    fn zero() -> Self { 0@T }
}
impl BaTrait_image_GenericImageView<Ext_image__Luma<@T>> for BUFFER {
    fn in_bounds(p: Self, move x: u32, move y: u32) -> bool { x < BaTrait_image_GenericImageView.width(p) && y < BaTrait_image_GenericImageView.height(p) }
    fn pixels(p: Self) -> Ext_image__Pixels<BUFFER> {
        Ext_image__Pixels<BUFFER> { image: p.clone(), x: 0u32, y: 0u32, width: p.width, height: p.height }
    }
    fn dimensions(src: BUFFER) -> (u32, u32) { (src.width, src.height) }
    fn width(src: BUFFER) -> u32 { src.width }
    fn height(src: BUFFER) -> u32 { src.height }
    fn get_pixel(src: BUFFER, move x: u32, move y: u32) -> Ext_image__Luma<@T> {
        assert x < src.width && y < src.height
        Ext_image__Luma<@T> { field0: [src.data[(y * src.width + x).to_u64()]] }
    }
    fn unsafe_get_pixel(src: BUFFER, move x: u32, move y: u32) -> Ext_image__Luma<@T> {
        BaTrait_image_GenericImageView.get_pixel(src, move x, move y)
    }
    fn pixel_CHANNEL_COUNT() -> u8 { 1 }
    fn pixel_black() -> Ext_image__Luma<@T> { Ext_image__Luma<@T> { field0: [0] } }
    fn pixel_white() -> Ext_image__Luma<@T> { Ext_image__Luma<@T> { field0: [MAXIMUM] } }
    fn pixel_eq(a: Ext_image__Luma<@T>, b: Ext_image__Luma<@T>) -> bool { a.field0[0] == b.field0[0] }
    fn pixel_blend(mut dst: Ext_image__Luma<@T>, src: Ext_image__Luma<@T>) -> () { dst = src }
}
""".replace("BUFFER", buffer).replace("@T", channel).replace("MAXIMUM", str(maximum))


def maxima():
    data = [0, 65535, 7, 12345, 65535, 1000]
    rust = f"&ImageBuffer::<Luma<u16>, _>::from_raw(3, 2, vec!{data}).unwrap()"
    for r in [0, 1, 3]:
        for name in [DIRECT.replace("u32", "u16"), "maxima16"]:
            yield "u16", f"(maxima16({rust}, {r}), 0)", f"({name}({image('u16', 3, 2, data)}, {r}), 0u32)"
    for w, h, data in [
        (0, 3, []), (4, 0, []), (1, 1, [0]), (1, 1, [4294967295]),
        (4, 1, [7, 7, 3, 7]), (1, 4, [2, 4, 8, 8]),
        # Row-major traversal encounters (1, 0) before the winner (0, 1).
        (3, 2, [0, 9, 2, 9, 3, 9]), (4, 4, [3] * 16),
        (7, 5, [(i * i * 19 + 31 * i) % 13 for i in range(35)]),
    ]:
        rust = f"&ImageBuffer::<Luma<u32>, _>::from_raw({w}, {h}, vec!{data}).unwrap()"
        blood = image("u32", w, h, data)
        for r in [0, 1, 2, 6, 4294967295]:
            for name in [DIRECT, SPECIALIZED]:
                yield "u32", f"(suppress_non_maximum({rust}, {r}), 0)", f"({name}({blood}, {r}), 0u32)"
        yield "u32", f"maxima_order({rust}, 0)", f"maxima_order({blood}, 0)"


def detections():
    for w, h, data, votes, radius in [
        (0, 0, [], 0, 0), (2, 0, [], 1, 0), (0, 3, [], 1, 1),
        (1, 1, [1], 1, 0), (1, 1, [255], 1, 1), (3, 4, [0] * 12, 1, 0),
        (5, 4, [255 if i // 5 == 1 else 0 for i in range(20)], 5, 0),
        (4, 5, [7 if i % 4 == 2 else 0 for i in range(20)], 4, 1),
        (5, 5, [1 if i % 6 == 0 else 0 for i in range(25)], 3, 2),
        (5, 5, [1 if i % 4 == 0 else 0 for i in range(25)], 2, 0),
        (6, 4, [i % 3 for i in range(24)], 1, 4294967295),
        (6, 3, [255] * 18, 4294967295, 0),
    ]:
        opts = f"LineDetectionOptions {{ vote_threshold: {votes}, suppression_radius: {radius} }}"
        rust = f"&GrayImage::from_raw({w}, {h}, vec!{data}).unwrap()"
        yield f"detect_lines({rust}, {opts})", f"detect_lines({image('u8', w, h, data)}, {opts})"


def traps():
    for w, h in [(65536, 0), (0, 65536)]:
        opts = "LineDetectionOptions { vote_threshold: 1, suppression_radius: 1 }"
        yield (f"detect_lines(&GrayImage::new({w}, {h}), {opts})",
               f"detect_lines({image('u8', w, h, [])}, {opts})", "detect_lines")
    for name in [DIRECT, SPECIALIZED]:
        yield ("suppress_non_maximum(&ImageBuffer::<Luma<u32>, Vec<u32>>::new(1, 1), next_radius(u32::MAX))",
               f"{name}({image('u32', 1, 1, [0])}, next_radius(4294967295))", "next_radius")
    yield ("maxima_order(&ImageBuffer::new(1, 1), u32::MAX)",
           f"maxima_order({image('u32', 1, 1, [0])}, 4294967295)", "next_radius")


def rust_main():
    lines = ["use imageproc::{suppress::*, hough::*}; use image::{GrayImage, ImageBuffer, Luma};",
             "fn main() {"]
    for _, call, _ in maxima():
        lines += [f"let (val, trace) = {call};",
                  'println!("[{},{},{:?},{}]", val.width(), val.height(), val.as_raw(), trace);']
    for call, _ in detections():
        lines.append(f'println!("{{:?}}", {call}.iter().map(|p| [p.r.to_bits(), p.angle_in_degrees]).collect::<Vec<_>>());')
    for call in ["angle_table(180)", "other_table(5)"]:
        lines.append(f'println!("{{:?}}", {call}.iter().map(|(s,c)| [s.to_bits(), c.to_bits()]).collect::<Vec<_>>());')
    lines.append('let (table, trace) = double_table(5);')
    lines.append('println!("[{:?},{}]", table.iter().map(|(s,c)| [s.to_bits(), c.to_bits()]).collect::<Vec<_>>(), trace);')
    for call, _, _ in traps():
        lines.append(f"assert!(std::panic::catch_unwind(|| {call}).is_err());")
    return "\n".join(lines + ["}"])


def blood_tests(rows, negative):
    lines = ["namespace baport", witness("u32", 4294967295), witness("u16", 65535)]
    if negative:
        for index, (_, call, _) in enumerate(traps()):
            lines.append(f'test "overflow {index}" {{ let _ = provide {{ BaFfi }} {{ {call} }} }}')
    else:
        for index, (channel, _, call) in enumerate(maxima()):
            w, h, data, trace = next(rows)
            lines.append(f"""test "maxima {index}" {{
    let (actual, trace) = {call}
    assert actual.width == {w} && actual.height == {h} && trace == {trace}
    let expected: Vec<{channel}> = {data}
    assert actual.data == expected
}}""")
        checks = [(call, "actual[i].r.to_bits()", "actual[i].angle_in_degrees") for _, call in detections()]
        for table in ["angle_table(180)", "other_table(5)"]:
            checks.append((table, "actual[i].0.to_bits()", "actual[i].1.to_bits()"))
        for index, (call, first, second) in enumerate(checks):
            pairs = next(rows)
            lines.append(f"""test "angles and lines {index}" {{
    let actual = provide {{ BaFfi }} {{ {call} }}
    let first: Vec<u32> = {[a for a, _ in pairs]}
    let second: Vec<u32> = {[b for _, b in pairs]}
    assert actual.len() == {len(pairs)}
    let i: u64 = 0
    while i < actual.len() {{
        assert {first} == first[i] && {second} == second[i]
        i += 1
    }}
}}""")
        pairs, trace = next(rows)
        lines.append(f"""test "double table and effects" {{
    let (actual, trace) = provide {{ BaFfi }} {{ double_table(5) }}
    assert trace == {trace} && actual.len() == {len(pairs)}
    let first: Vec<u64> = {[a for a, _ in pairs]}
    let second: Vec<u64> = {[b for _, b in pairs]}
    let i: u64 = 0
    while i < actual.len() {{
        assert actual[i].0.to_bits() == first[i] && actual[i].1.to_bits() == second[i]
        i += 1
    }}
}}""")
    return "\n".join(lines)


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocHough(unittest.TestCase):
    def test_hough(self):
        checkout = IMAGEPROC.resolve()
        pin = json.loads((ROOT / "benchmarks/sources.json").read_text())["image-rs/imageproc"]
        self.assertEqual(subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=checkout, text=True
        ).strip(), pin)
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            shutil.copytree(checkout / "src", root / "src")
            for name in ["Cargo.toml", "Cargo.lock", "README.md"]:
                if (checkout / name).exists():
                    shutil.copy(checkout / name, root)
            manifest = root / "Cargo.toml"
            manifest.write_text(manifest.read_text().replace('version = "0.25.8"', 'version = "=0.25.9"'))
            with (root / "src/hough.rs").open("a") as source:
                source.write(PROBES)
            subprocess.run([*CLI, manifest, port], check=True, env=env, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f["todo"] for f in report["functions"] + report["instances"]}
            for name in ["suppress_non_maximum", "detect_lines", SPECIALIZED,
                         "contains_greater_value" + SUFFIX, "angle_table", "other_table", "double_table", "maxima_order",
                         "maxima16", SPECIALIZED.replace("u32", "u16")]:
                self.assertIsNone(items[name], (name, items[name]))
            (root / "src/main.rs").write_text(rust_main())
            rust = subprocess.run(["cargo", "run", "--quiet"], cwd=root, text=True, env=env, capture_output=True)
            self.assertEqual(rust.returncode, 0, rust.stderr[-2000:])
            rows = list(map(json.loads, rust.stdout.splitlines()))
            self.assertEqual(len(rows), len(list(maxima())) + len(list(detections())) + 3)
            expected = [site for _, _, site in traps()]
            self.assertEqual(rust.stderr.count("panicked at"), len(expected))
            self.assertEqual(rust.stderr.count("attempt to multiply with overflow"), 2)
            self.assertEqual(rust.stderr.count("attempt to add with overflow"), 3)
            for negative in [False, True]:
                tests = port / "hough_test.blood"
                tests.write_text(blood_tests(iter(rows), negative))
                run = subprocess.run(["blood", "test", tests.name, "--engine", "native",
                                      "--db", root / f"test-{negative}"],
                                     cwd=port, env=env, text=True, capture_output=True)
                output = run.stdout + run.stderr
                self.assertEqual(run.returncode, int(negative), output[:2000])
                passed, failed = (0, len(expected)) if negative else (len(rows), 0)
                self.assertIn(f"executed={passed + failed} passed={passed} failed={failed} "
                              "skipped=0 refused=0", output)
                if negative:
                    actual = re.findall(r"integer_overflow in [^ ]*?\.(\w+)(?:#[^ ]+)? at port.blood:", output)
                    self.assertCountEqual(actual, expected, output)


if __name__ == "__main__":
    unittest.main()
