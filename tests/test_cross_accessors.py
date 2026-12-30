import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
IMAGE = Path(os.environ.get("BA_IMAGE_CHECKOUT", ROOT.parent / "clones" / "image"))


def installed():
    return (
        IMAGE.exists()
        and shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


def gray_helper():
    return """fn gray(width: u32, height: u32) -> Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {
    Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {
        width: width,
        height: height,
        _phantom: (),
        color: Ext_image__metadata__cicp__CicpRgb {
            primaries: .SRgb,
            transfer: .SRgb,
            luminance: .Constant,
        },
        data: [],
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and the pinned image checkout")
class CrossAccessors(unittest.TestCase):
    def test_dependency_accessors_match_rust_and_panic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            app = root / "app"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "crossprobe"\nversion = "0.1.0"\nedition = "2021"\n'
                f'[dependencies]\nimage = {{ path = "{IMAGE.as_posix()}", default-features = false }}\n'
            )
            shutil.copy(ROOT / "benchmarks/cross_accessors_probe.rs", app / "src/lib.rs")
            (app / "src/main.rs").write_text(r'''
use crossprobe::{mask_dims, template_dims};
use image::GrayImage;
use std::panic;

fn main() {
    let image = GrayImage::new(8, 6);
    let template = GrayImage::new(4, 3);
    let mask = GrayImage::new(4, 3);
    println!("valid {:?}", template_dims(&image, &template));
    println!("mask {:?}", mask_dims(&image, &template, &mask));
    let small = GrayImage::new(3, 3);
    println!(
        "smallpanic {}",
        panic::catch_unwind(|| template_dims(&small, &template)).is_err()
    );
    let wrong_mask = GrayImage::new(4, 2);
    println!(
        "maskpanic {}",
        panic::catch_unwind(|| mask_dims(&image, &template, &wrong_mask)).is_err()
    );
}
''')
            oracle_lines = subprocess.check_output(
                ["cargo", "run", "--quiet", "--manifest-path", str(app / "Cargo.toml")],
                text=True,
                stderr=subprocess.DEVNULL,
            ).splitlines()
            oracle = {line.split()[0]: line.split(None, 1)[1] for line in oracle_lines}
            self.assertEqual(oracle["smallpanic"], "true")
            self.assertEqual(oracle["maskpanic"], "true")

            port = root / "port"
            result = subprocess.run(
                [*CLI, app / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for rust in [
                "ImageTemplate::<'a>::new",
                "<ImageTemplate<'_> as OutputDims>::output_dims",
                "ImageTemplateMask::<'a>::new",
                "<ImageTemplateMask<'_> as OutputDims>::output_dims",
            ]:
                self.assertFalse(functions[rust].get("todo"), functions[rust])
            subprocess.run(["blood", "check"], cwd=port, check=True)

            valid_tuple = oracle["valid"].strip("()").split(", ")
            mask_tuple = oracle["mask"].strip("()").split(", ")
            test = port / "cross_test.blood"
            test.write_text(
                "namespace baport\n\n"
                + gray_helper()
                + f'''
test "template and mask dimensions" {{
    let d = template_dims(gray(8u32, 6u32), gray(4u32, 3u32))
    assert d.0 == {valid_tuple[0]}u32 && d.1 == {valid_tuple[1]}u32
    let m = mask_dims(gray(8u32, 6u32), gray(4u32, 3u32), gray(4u32, 3u32))
    assert m.0 == {mask_tuple[0]}u32 && m.1 == {mask_tuple[1]}u32
}}
'''
            )
            subprocess.run(["blood", "test"], cwd=port, check=True)
            coverage = subprocess.run(
                [
                    sys.executable,
                    ROOT / "benchmarks/body_test_coverage.py",
                    port / "translation.json",
                    test,
                    ROOT / "benchmarks/body_coverage/cross_accessors_expected.tsv",
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(coverage.returncode, 0, coverage.stdout + coverage.stderr)

            for label, body in [
                (
                    "small image panics",
                    "let d = template_dims(gray(3u32, 3u32), gray(4u32, 3u32))",
                ),
                (
                    "mask mismatch panics",
                    "let d = mask_dims(gray(8u32, 6u32), gray(4u32, 3u32), gray(4u32, 2u32))",
                ),
            ]:
                test.write_text(
                    "namespace baport\n\n"
                    + gray_helper()
                    + f'\ntest "{label}" {{ {body} }}\n'
                )
                blood = subprocess.run(
                    ["blood", "test"], cwd=port, capture_output=True, text=True
                )
                self.assertNotEqual(blood.returncode, 0)
                self.assertIn("failed=1", blood.stdout + blood.stderr)


if __name__ == "__main__":
    unittest.main()
