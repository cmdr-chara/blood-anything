import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
IMAGE = os.environ.get("BA_IMAGE_CHECKOUT", "/tmp/ba-clones/image")


def installed():
    return (
        shutil.which("blood")
        and shutil.which("rustup")
        and Path(IMAGE, "Cargo.toml").exists()
    )


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


MAIN_RS = r"""
use image::{ImageBuffer, Rgb};

pub fn new_small(width: u32, height: u32) -> ImageBuffer<Rgb<u8>, Vec<u8>> {
    ImageBuffer::new(width, height)
}

pub fn new_dimensions(width: u32, height: u32) -> (u32, u32, u64) {
    let img: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::new(width, height);
    (img.width(), img.height(), img.as_raw().len() as u64)
}

pub fn new_sum(width: u32, height: u32) -> u64 {
    let img: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::new(width, height);
img.as_raw().iter().map(|b| *b as u64).sum()
}
"""

ORACLE_MAIN = r"""
fn main() {
    println!("dim {:?}", mainprobe::new_dimensions(3, 2));
    println!("sum {}", mainprobe::new_sum(3, 2));
    println!("dim0 {:?}", mainprobe::new_dimensions(0, 0));
    println!("sum0 {}", mainprobe::new_sum(0, 0));
    println!("dim1 {:?}", mainprobe::new_dimensions(1, 1));
}
"""


@unittest.skipUnless(installed(), "blood/rustup/image missing")
class DependencyImage(unittest.TestCase):
    def build_crate(self):
        tmp = Path(tempfile.mkdtemp(prefix="ba-depimg-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        main = tmp / "main"
        (main / "src").mkdir(parents=True)
        (main / "Cargo.toml").write_text(
            '[package]\nname = "mainprobe"\nversion = "0.1.0"\nedition = "2021"\n\n'
            f'[dependencies]\nimage = {{ path = "{IMAGE}", default-features = false }}\n'
        )
        (main / "src/lib.rs").write_text(MAIN_RS)
        return tmp, main

    def test_image_buffer_new_matches_rust(self):
        tmp, main = self.build_crate()
        bin_src = main / "src/main.rs"
        bin_src.write_text(ORACLE_MAIN)
        built = subprocess.run(
            ["rustup", "run", TOOLCHAIN, "cargo", "build", "--quiet", "--offline"],
            cwd=main, capture_output=True, text=True,
        )
        self.assertEqual(built.returncode, 0, built.stderr[-1500:])
        run = subprocess.run(
            [str(main / "target/debug/mainprobe")], capture_output=True, text=True,
        )
        self.assertEqual(run.returncode, 0, run.stderr)
        rows = {}
        for line in run.stdout.splitlines():
            label, _, value = line.partition(" ")
            rows[label] = value
        bin_src.unlink()

        port = tmp / "port"
        result = subprocess.run(
            [*CLI, str(main / "Cargo.toml"), str(port), "--rustc"],
            capture_output=True, text=True, env=blood_env(),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-1500:])
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        for name in ["new_small", "new_dimensions", "new_sum"]:
            self.assertIsNone(items[name]["todo"], f"{name}: {items[name]['todo']}")

        def dims(text):
            inner = text.strip("()")
            parts = [p.strip() for p in inner.split(",")]
            return parts

        tests = []
        for label, w, h in [("dim", 3, 2), ("dim0", 0, 0), ("dim1", 1, 1)]:
            ow, oh, olen = dims(rows[label])
            tests.append(f"""
test "new dimensions {w}x{h}" {{
    let got = new_dimensions({w}u32, {h}u32)
    assert got.0 == {ow}u32
    assert got.1 == {oh}u32
    assert got.2 == {olen}u64
}}
""")
        for label, w, h in [("sum", 3, 2), ("sum0", 0, 0)]:
            tests.append(f"""
test "new zero sum {w}x{h}" {{
    assert new_sum({w}u32, {h}u32) == {rows[label]}u64
}}
""")
        test = port / "depimg_test.blood"
        test.write_text("namespace baport\n" + "\n".join(tests))
        env = blood_env()
        checked = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
            cwd=port, capture_output=True, text=True, env=env,
        )
        reportc = json.loads(checked.stdout)
        self.assertEqual(checked.returncode, 0, checked.stdout[-1500:] + checked.stderr[-800:])
        self.assertEqual(reportc["diagnostics"], [])
        count = len(tests)
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port / "native-db", test.name],
            cwd=port, capture_output=True, text=True, env=env,
        )
        output = native.stdout + native.stderr
        self.assertEqual(native.returncode, 0, output[-2500:])
        self.assertIn(
            f"picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0", output
        )


if __name__ == "__main__":
    unittest.main()
