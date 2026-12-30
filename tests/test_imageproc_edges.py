"""Differential tests for complete chunk initialization and coordinate indexing."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

from test_imageproc_histogram import WITNESS
from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed
from test_imageproc_projected_view import RGB_WITNESS, mutable_view
from test_imageproc_unsafe_mutable_methods import CICP


PROBES = """

/// Exercise the generic fill and its concrete instantiation.
pub fn uniform<P: image::Pixel>(w: u32, h: u32, p: P) -> definitions::Image<P> {
    image::ImageBuffer::from_pixel(w, h, p)
}
/// Fill a gray image.
pub fn gray_fill(w: u32, h: u32, v: u8) -> image::GrayImage {
    uniform(w, h, image::Luma([v]))
}
/// Fill a three-channel image.
pub fn rgb_fill(w: u32, h: u32) -> image::RgbImage {
    uniform(w, h, image::Rgb([1, 7, 43]))
}
"""


def image(channel, width, height, data):
    return (
        f"Ext_image__ImageBuffer<Ext_image__Luma<{channel}>, Vec<{channel}>> {{ "
        f"width: {width}, height: {height}, data: {data}, _phantom: (), color: {CICP} }}"
    )


def cases():
    # Each tuple gives Rust and Blood expressions plus a possible trap site.
    for w, h in [(0, 3), (1, 1), (3, 2), (4, 7)]:
        for kind, values, wrapper in [
            ("Luma", [93], f"gray_fill({w}, {h}, 93)"),
            ("Rgb", [1, 7, 43], f"rgb_fill({w}, {h})"),
        ]:
            pixel = f"Ext_image__{kind}<u8>"
            direct = f"uniform<u8, {pixel}>({w}, {h}, move {pixel} {{ field0: {values} }})"
            typed = ", ".join(f"{n}u8" for n in values)
            yield f"crate::uniform({w}, {h}, image::{kind}([{typed}]))", direct, None
            yield "crate::" + wrapper, wrapper, None

    for w, h in [(0, 0), (0, 3), (2, 1), (3, 3), (7, 5), (9, 9)]:
        data = [(i * 53 + i * i * 13) % 256 for i in range(w * h)]
        rust = f"GrayImage::from_raw({w}, {h}, vec!{data}).unwrap()"
        blood = image("u8", w, h, data)
        for radius, delta in [(1, 0), (3, -12), (15, 25)]:
            yield (f"crate::contrast::adaptive_threshold(&{rust}, {radius}, {delta})",
                   f"adaptive_threshold({blood}, {radius}, {delta})", None)
        if w and h:
            for low, high in [(0, 0), (0, 50), (25, 70), (200, 300)]:
                yield (f"canny(&{rust}, {low}.0, {high}.0)",
                       f"canny({blood}, {low}.0f32, {high}.0f32)", None)

        levels = [float((n % 4) * 5) for n in data]
        rust = f"Image::<Luma<f32>>::from_raw({w}, {h}, vec!{levels}).unwrap()"
        blood = image("f32", w, h, levels)
        for low, high in [(0, 0), (0, 10), (5, 15), (10, 17), (-1, 0)]:
            yield (f"hysteresis(&{rust}, {low}.0, {high}.0)",
                   f"hysteresis({blood}, {low}.0f32, {high}.0f32)", None)

    # A high-contrast vertical step and a diagonal. At zero thresholds,
    # propagation visits all four borders, including (0, 0).
    for data in ([255 if i % 12 >= 6 else 0 for i in range(120)],
                 [255 if i % 12 >= i // 12 else 0 for i in range(120)]):
        for low, high in [(0, 0), (50, 100), (100, 100)]:
            yield (f"canny(&GrayImage::from_raw(12, 10, vec!{data}).unwrap(), {low}.0, {high}.0)",
                   f"canny({image('u8', 12, 10, data)}, {low}.0f32, {high}.0f32)", None)

    # Both signs of y, all four axes, near-boundary slopes and equal neighbors.
    for dx, dy in [(1, 0), (1, 1), (0, 1), (-1, 1), (1, -1), (-1, -1),
                   (0, 0), (100, 41), (100, 42), (41, 100), (42, 100), (-100, -42)]:
        levels = [float((i * 11) % 7) for i in range(25)]
        rust = f"Image::<Luma<f32>>::from_raw(5, 5, vec!{levels}).unwrap()"
        blood = image("f32", 5, 5, levels)
        for value in (dx, dy):
            rust += f", &Image::from_pixel(5, 5, Luma([{value}i16]))"
            blood += ", " + image("i16", 5, 5, [value] * 25)
        yield f"non_maximum_suppression(&{rust})", f"non_maximum_suppression({blood})", None

    gray = image("u8", 1, 1, [0])
    yield ("canny(&GrayImage::new(1, 1), f32::NAN, 1.0)",
           f"canny({gray}, f32.from_bits(2143289344u32), 1.0f32)", "canny")
    yield "canny(&GrayImage::new(1, 1), 2.0, 1.0)", f"canny({gray}, 2.0f32, 1.0f32)", "canny"
    yield ("crate::contrast::adaptive_threshold(&GrayImage::new(1, 1), 0, 0)",
           f"adaptive_threshold({gray}, 0, 0)", "adaptive_threshold")
    for w, h, gw in [(3, 0, 3), (0, 3, 0), (3, 3, 1)]:
        dims = [(w, h, "f32"), (gw, h, "i16"), (w, h, "i16")]
        rust = ", ".join(f"&Image::new({x}, {y})" for x, y, _ in dims)
        blood = ", ".join(image(t, x, y, [0.0 if t == "f32" else 0] * (x * y)) for x, y, t in dims)
        yield (f"non_maximum_suppression({rust})", f"non_maximum_suppression({blood})",
               "non_maximum_suppression")
    huge = "4294967295u32, 4294967295u32"
    yield f"crate::rgb_fill({huge})", f"rgb_fill({huge})", "uniform__image__Rgb_u8_"
    yield (f"crate::uniform({huge}, image::Rgb([1u8, 7, 43]))",
           f"uniform<u8, Ext_image__Rgb<u8>>({huge}, move Ext_image__Rgb<u8> {{ field0: [1, 7, 43] }})",
           "uniform")


def rust_oracle():
    # Append after translation so private stages are callable from the same
    # Rust module, without changing their visibility or MIR in the benchmark.
    lines = ["\n/// Native edge cases.\npub fn edge_oracle() {"]
    for expr, _, trap in cases():
        if trap:
            lines.append(f"assert!(std::panic::catch_unwind(|| {expr}).is_err());")
        else:
            lines.append(f"let result = {expr};")
            raw = "result.as_raw()"
            if expr.startswith("non_maximum"):
                raw += ".iter().map(|x| x.to_bits()).collect::<Vec<_>>()"
            lines.append('println!("[{},{},{:?}]", result.width(), result.height(), ' + raw + ');')
    return "\n".join(lines + ["}"])


def blood_oracle(rows, negative):
    tests = ["namespace baport", WITNESS, RGB_WITNESS,
             mutable_view("Ext_image__Luma<u8>", 1, "u8"),
             mutable_view("Ext_image__Rgb<u8>", 3, "u8")]
    for i, (_, call, trap) in enumerate(cases()):
        if bool(trap) != negative:
            continue
        tests.append(f'test "edge {i}" {{')
        tests.append(f"    let result = provide {{ BaFfi }} {{ {call} }}")
        if trap:
            tests.append("    let _ = result.width")
        else:
            w, h, data = next(rows)
            tests.append(f"    assert result.width == {w} && result.height == {h}")
            if call.startswith("non_maximum"):
                tests.append(f"    let expected: Vec<u32> = {data}")
                tests.append("    assert result.data.len() == expected.len()")
                tests.append("    for i in 0u64..expected.len() { assert result.data[i].to_bits() == expected[i] }")
            else:
                tests.append(f"    let expected: Vec<u8> = {data}")
                tests.append("    assert result.data == expected")
        tests.append("}")
    return "\n".join(tests)


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocEdges(unittest.TestCase):
    def test_edges(self):
        checkout = IMAGEPROC.resolve()
        pin = json.loads((ROOT / "benchmarks/sources.json").read_text())["image-rs/imageproc"]
        self.assertEqual(subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=checkout, text=True
        ).strip(), pin)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            shutil.copytree(checkout / "src", root / "src")
            for name in ("Cargo.toml", "README.md", "Cargo.lock"):
                if (checkout / name).exists():
                    shutil.copy(checkout / name, root / name)
            manifest = root / "Cargo.toml"
            manifest.write_text(manifest.read_text().replace('version = "0.25.8"', 'version = "=0.25.9"'))
            with (root / "src/lib.rs").open("a") as f:
                f.write(PROBES)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run([*CLI, manifest, port], check=True, env=env, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f["todo"] for f in report["functions"] + report["instances"]}
            for name in ("canny", "hysteresis", "non_maximum_suppression", "adaptive_threshold",
                         "uniform", "gray_fill", "rgb_fill", "uniform__image__Luma_u8_", "uniform__image__Rgb_u8_"):
                self.assertIsNone(items[name], name)
            with (root / "src/edges.rs").open("a") as f:
                f.write(rust_oracle())
            (root / "src/main.rs").write_text("fn main() { imageproc::edges::edge_oracle(); }")
            rust = subprocess.run(["cargo", "run", "--quiet"], cwd=root, text=True, env=env, capture_output=True)
            self.assertEqual(rust.returncode, 0, rust.stderr[-2000:])
            rows = list(map(json.loads, rust.stdout.splitlines()))
            traps = [trap for _, _, trap in cases() if trap]
            self.assertEqual(len(rows) + len(traps), len(list(cases())))
            self.assertEqual(rust.stderr.count("panicked at"), len(traps))
            self.assertEqual(rust.stderr.count("attempt to subtract with overflow"), 2)
            self.assertEqual(rust.stderr.count("overflows usize"), 2)
            self.assertIn("Image index (1, 1) out of bounds", rust.stderr)
            self.assertEqual(rust.stderr.count("assertion failed: high_threshold >= low_threshold"), 2)
            self.assertIn("assertion failed: block_radius > 0", rust.stderr)
            for negative in (False, True):
                tests = port / "edges_test.blood"
                tests.write_text(blood_oracle(iter(rows), negative))
                db = root / f"test-{negative}"
                run = subprocess.run(["blood", "test", tests.name, "--engine", "native", "--db", db],
                                     cwd=port, env=env, text=True, capture_output=True)
                output = run.stdout + run.stderr
                self.assertEqual(run.returncode, int(negative), output[:2500])
                passed, failed = (0, len(traps)) if negative else (len(rows), 0)
                self.assertIn(f"executed={passed + failed} passed={passed} failed={failed} "
                              "skipped=0 refused=0", output)
                if negative:
                    actual = re.findall(r"(?:assertion_failed|integer_overflow) in [^ ]*?\.(\w+)(?:#[^ ]+)? at port.blood:", output)
                    self.assertCountEqual(actual, traps, output)
                    self.assertEqual(output.count("blood trap: integer_overflow"), 2)


if __name__ == "__main__":
    unittest.main()
