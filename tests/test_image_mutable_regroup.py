"""Compare indexed mutable pixel loans with writes through Rust's Pixel API."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, TOOLCHAIN, installed


PIXELS = ("Luma", "LumaA", "Rgb", "Rgba")
TYPES = ("u8", "u16", "f32")

ORACLE = """
use image::{Pixel, Luma, LumaA, Rgb, Rgba};

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    macro_rules! check {
        ($pixel:ident, $t:ty, $n:literal) => {{
            type P = $pixel<$t>;
            for len in [0, $n - 1, $n, 2 * $n, 3 * $n + 1] {
                let mut src: Vec<$t> = (1..=len).map(|i| i as $t).collect();
                let rows = P::pixels_from_channels_mut(&mut src);
                let count = rows.len();
                for (i, pixel) in rows.iter_mut().enumerate() {
                    let mut row = pixel.0;
                    for channel in &mut row { *channel += (10 + i) as $t; }
                    *pixel = $pixel(row);
                }
                println!("{count}|{src:?}");
                let mut pixels = P::pixels_from_channels(&src).to_vec();
                let channels = P::pixels_as_channels_mut(&mut pixels);
                for (i, value) in channels.iter_mut().enumerate() {
                    *value += (20 + i) as $t;
                }
                println!("{:?}", P::pixels_as_channels(&pixels));
            }
            let mut src: Vec<$t> = (1..=$n).map(|i| i as $t).collect();
            let p = P::from_slice_mut(&mut src);
            let mut row = p.0;
            row[$n - 1] += 50 as $t;
            *p = $pixel(row);
            println!("{src:?}");
            for len in [$n - 1, $n + 1] {
                assert!(std::panic::catch_unwind(|| {
                    P::from_slice_mut(&mut vec![0 as $t; len]);
                }).is_err());
            }
        }};
    }
    CHECKS
}
"""


def values(numbers, ty):
    return "[" + ", ".join(f"{n}{ty}" for n in numbers) + "]"


def comparisons(pixel, width, ty, rows):
    prefix = f"color__{pixel}_T__"
    pack = prefix + "pixels_from_channels_mut"
    flat = prefix + "pixels_as_channels_mut"
    single = prefix + "from_slice_mut"
    literal = ".0" if ty == "f32" else ""
    for case, size in enumerate([0, width - 1, width, 2 * width, 3 * width + 1]):
        count, expected = next(rows).split("|")
        packed = json.loads(expected)
        flattened = json.loads(next(rows))
        source = [i + 1.0 if literal else i + 1 for i in range(size)]
        yield f'test "{pixel} {ty} loan {case}" {{'
        yield f"let src: Vec<{ty}> = {values(source, ty)}"
        yield f"let view = {pack}<{ty}>(mut src[..])"
        yield f"assert view.length == {count}u64"
        pixels = []
        for i in range(int(count)):
            yield f"let p{i} = baGet_{pack}<{ty}>(view, {i})"
            for j in range(width):
                yield f"p{i}.field0[{j}] = p{i}.field0[{j}] + {10+i}{literal}{ty}"
            yield f"baSet_{pack}<{ty}>(mut view, {i}, p{i})"
            data = values(packed[i * width:(i + 1) * width], ty)
            pixels.append(f"{pixel}<{ty}> {{ field0: {data} }}")
        for i, value in enumerate(packed):
            yield f"assert src[{i}] == {value}{ty}"
        yield f"let pixels: Vec<{pixel}<{ty}>> = [{', '.join(pixels)}]"
        yield f"let channels = {flat}<{ty}>(mut pixels[..])"
        yield f"assert channels.length == {len(flattened)}u64"
        for i in range(len(flattened)):
            yield f"let c{i} = baGet_{flat}<{ty}>(channels, {i})"
            yield f"baSet_{flat}<{ty}>(mut channels, {i}, c{i} + {20+i}{literal}{ty})"
        for i, value in enumerate(flattened):
            yield f"assert pixels[{i // width}].field0[{i % width}] == {value}{ty}"
        yield "}"
    yield f'test "{pixel} {ty} single" {{'
    yield f"let src: Vec<{ty}> = {values(source[:width], ty)}"
    yield f"let view = {single}<{ty}>(mut src[..])"
    yield f"let p = baGet_{single}<{ty}>(view, 0)"
    yield f"p.field0[{width-1}] = p.field0[{width-1}] + 50{literal}{ty}"
    yield f"baSet_{single}<{ty}>(mut view, 0, p)"
    for i, value in enumerate(json.loads(next(rows))):
        yield f"assert src[{i}] == {value}{ty}"
    yield "}"


@unittest.skipUnless(installed(), "requires Blood, rustc and the pinned image checkout")
class PixelRegroup(unittest.TestCase):
    def test_write_through(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            cases = [(p, w, t) for w, p in enumerate(PIXELS, 1) for t in TYPES]
            checks = "\n".join(f"check!({p}, {t}, {w});" for p, w, t in cases)
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(ORACLE.replace("CHECKS", checks))
            (root / "Cargo.toml").write_text(f"""
[package]
name = "pixel-regroup-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
image = {{ path = "{IMAGE.as_posix()}", default-features = false }}
""")
            rows = iter(subprocess.check_output(
                ["cargo", "+" + TOOLCHAIN, "run", "--quiet"], cwd=root, text=True
            ).splitlines())
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(CLI + [IMAGE / "Cargo.toml", port], check=True, env=env,
                           stdout=subprocess.DEVNULL)
            tests = ["namespace baport"]
            for pixel, width, ty in cases:
                tests.extend(comparisons(pixel, width, ty, rows))
            self.assertIsNone(next(rows, None))
            (port / "loan_test.blood").write_text("\n".join(tests) + "\n")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db"],
                cwd=port, env=env, text=True, capture_output=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("executed=72 passed=72 failed=0 skipped=0 refused=0",
                          result.stdout + result.stderr)
