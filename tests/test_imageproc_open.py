"""Image opening is a dependency operation, the lazy failure path stays in Blood."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, installed
from test_imageproc_projected_view import image_value


ORACLE = r"""
use imageproc::image::{DynamicImage, open};
use imageproc::utils::load_image_or_panic;
use std::{cell::Cell, path::Path};

struct Input<'a>(&'a str, &'a Cell<u32>);

impl std::fmt::Debug for Input<'_> {
    fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { panic!() }
}

impl AsRef<Path> for Input<'_> {
    fn as_ref(&self) -> &Path {
        self.1.set(self.1.get() + 1);
        Path::new(self.0)
    }
}

fn main() {
    std::fs::write("猫.pgm", b"P5\n3 1\n255\n\x00\x7f\xff").unwrap();
    std::fs::write("rgb.ppm", b"P6\n1 2\n255\n\xff\x20\x10\x02\x03\x04").unwrap();
    std::fs::write("broken.pgm", b"P5\n1 1\n255\n").unwrap();
    std::panic::set_hook(Box::new(|_| {}));
    for name in ["猫.pgm", "rgb.ppm", "missing.pgm", "broken.pgm"] {
        let calls = Cell::new(0);
        let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
            || load_image_or_panic(Input(name, &calls))
        ));
        let expected = open(name);
        assert_eq!(calls.get(), if expected.is_ok() { 1 } else { 2 });
        match (expected, got) {
            (Ok(decoded), Ok(image)) => {
                let kind = match &decoded {
                    DynamicImage::ImageLuma8(_) => "Luma",
                    DynamicImage::ImageRgb8(_) => "Rgb",
                    _ => unreachable!(),
                };
                assert_eq!(decoded, image);
                println!("{name}|{kind}|{}|{}|{:?}|{:?}",
                         decoded.width(), decoded.height(), decoded.as_bytes(), image.as_bytes());
            }
            (Err(_), Err(_)) => println!("{name}|error"),
            _ => panic!("unexpected loader outcome"),
        }
    }
}
"""


def translate(root, source):
    port = root / "port"
    result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
    if result.returncode:
        raise AssertionError(result.stdout + result.stderr)
    report = json.loads((port / "translation.json").read_text())
    return port, {item["name"]: item for item in report["functions"]}


def native(port, name, test, passed, failed):
    path = port / (name + ".blood")
    path.write_text("namespace baport\n" + test)
    run = subprocess.run(
        ["blood", "--db", str(port.parent / (name + ".db")), "test", "--engine", "native", path.name],
        cwd=port, capture_output=True, text=True, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
    )
    output = run.stdout + run.stderr
    if (run.returncode == 0) != (failed == 0) or (
        f"executed={passed + failed} passed={passed} failed={failed} skipped=0 refused=0"
    ) not in output:
        raise AssertionError(output[-4000:])


@unittest.skipUnless(installed() and os.name == "posix", "requires pinned rustc, Blood and imageproc on Unix")
class ImageprocOpen(unittest.TestCase):
    def test_dynamic_images_and_lazy_traps(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, items = translate(root, IMAGEPROC / "Cargo.toml")
            item = items["load_image_or_panic"]
            self.assertIsNone(item["todo"], item["todo"])
            self.assertEqual(item["needs"], ["BaImageOpen"])
            generated = (port / "port.blood").read_text()
            body = generated.split("fn load_image_or_panic", 1)[1].split("\n}", 1)[0]
            before, after = body.split("BaImageOpen.open(")
            accessor = "BaTrait_std_convert_AsRef.as_ref_std__path__Path"
            self.assertEqual(before.count(accessor), 1)
            success, failure = after.split(".None =>")
            self.assertNotIn(accessor, success)
            self.assertEqual(failure.count(accessor), 1)
            self.assertLess(failure.index(accessor), failure.index("assert false"))
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(f"""
[package]
name = "open-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
imageproc = {{ path = {json.dumps(str(IMAGEPROC.resolve()))}, default-features = false }}
image = {{ version = "=0.25.9", default-features = false, features = ["pnm"] }}
""")
            (root / "src/main.rs").write_text(ORACLE)
            run = subprocess.run(["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr)
            rows = run.stdout.splitlines()
            self.assertEqual(len(rows), 4)
            choices = "\n".join(
                f"        if value.id == {index} {{ return Ext_std__path__Path {{ encoded: {list(row.split('|')[0].encode())} }} }}"
                for index, row in enumerate(rows)
            )
            cases = [f"""
@derive(Copy)
struct Input {{ id: u32 }}

impl BaTrait_std_fmt_Debug for Input {{
    fn debug_text(value: Self) -> str {{ assert false }}
}}

impl BaTrait_std_convert_AsRef for Input {{
    fn as_ref_std__path__Path(value: Self) -> Ext_std__path__Path {{
{choices}
        assert false
    }}
}}
"""]
            failures = []
            for index, row in enumerate(rows):
                path, kind, *data = row.split("|")
                encoded = list(path.encode())
                if kind == "error":
                    result = ".None"
                else:
                    w, h, raw, expected = data
                    pixels = image_value(f"Ext_image__{kind}<u8>", w, h, json.loads(raw))
                    result = f".Some(.Image{kind}8 {{ field0: {pixels} }})"
                cases.append(f"""
layer Decoder{index}: BaImageOpen {{
    fn open(path: [u8]) -> Option<Ext_image__DynamicImage> {{
        assert path.to_vec() == {encoded}
        {result}
    }}
}}
""")
                load = f'provide {{ Decoder{index} }} {{ load_image_or_panic<Input>(Input {{ id: {index} }}) }}'
                if kind == "error":
                    failures.append(f'test "traps on {path}" {{ let image = {load} }}')
                else:
                    cases.append(f"""
test "open {index}" {{
    let image = {load}
    let wanted: Vec<u8> = {expected}
    assert match image {{
        .Image{kind}8 {{ field0: found }} => found.width == {w} && found.height == {h} && found.data == wanted,
        _ => false
    }}
}}
""")
            native(port, "loads", "\n".join(cases), 2, 0)
            native(port, "missing", "\n".join(failures), 0, 2)

    def test_handler_must_ignore_error_and_only_format_paths(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text("""
[package]
name = "open-negative"
version = "0.1.0"
edition = "2021"
[dependencies]
image = { version = "=0.25.9", default-features = false }
""")
            (root / "src/lib.rs").write_text("""
use image::{open, DynamicImage};
use std::path::Path;
pub fn checked<P: AsRef<Path>>(p: P) -> DynamicImage {
    open(p.as_ref()).unwrap_or_else(|_| panic!("missing {:?}", p.as_ref()))
}
pub fn error<P: AsRef<Path>>(p: P) -> DynamicImage {
    open(p.as_ref()).unwrap_or_else(|e| panic!("decoder failed {e}"))
}
pub fn more<P: AsRef<Path>>(p: P, n: &mut u32) -> DynamicImage {
    open(p.as_ref()).unwrap_or_else(|_| { *n += 1; panic!("missing {:?}", p.as_ref()) })
}
pub fn formatting<P: AsRef<Path> + std::fmt::Debug>(p: P) -> DynamicImage {
    open(p.as_ref()).unwrap_or_else(|_| panic!("missing {:?}", p))
}
pub fn callee<P: AsRef<Path>>(p: P, n: &mut u32) -> DynamicImage {
    ({ *n += 1; open })(p.as_ref()).unwrap_or_else(|_| panic!("missing {:?}", p.as_ref()))
}
""")
            _, items = translate(root, root / "Cargo.toml")
            self.assertIsNone(items["checked"]["todo"], items["checked"])
            for name in ("error", "more", "formatting", "callee"):
                self.assertIsNotNone(items[name]["todo"], name)


if __name__ == "__main__":
    unittest.main()
