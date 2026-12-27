"""Direct Rust/Blood comparison for image's u8 EncodableLayout byte view."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, ROOT, installed


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageEncodableLayout(unittest.TestCase):
    def test_u8_as_bytes_matches_rust(self):
        checkout = IMAGE.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/image"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run([*CLI, checkout / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["_u8__as_bytes"]["todo"])
            self.assertEqual(items["_u16__as_bytes"]["todo"], "unsupported pod byte cast")
            self.assertEqual(items["_f32__as_bytes"]["todo"], "unsupported pod byte cast")

            oracle_src = root / "src"
            oracle_src.mkdir()
            (oracle_src / "main.rs").write_text(r"""
use image::EncodableLayout;

fn main() {
    let data = [0u8, 1, 127, 128, 255];
    let out = <[u8] as EncodableLayout>::as_bytes(&data);
    println!("namespace baport");
    println!("test \"real u8 EncodableLayout as_bytes\" {{");
    println!("    let result = _u8__as_bytes([0u8, 1u8, 127u8, 128u8, 255u8])");
    println!("    assert result.len() == {}u64", out.len());
    for (index, value) in out.iter().enumerate() {
        println!("    assert result[{index}u64] == {value}u8");
    }
    println!("}}");
}
""")
            (root / "Cargo.toml").write_text(f"""
[package]
name = "image-encodable-layout-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = {{ path = {json.dumps(str(checkout))}, default-features = false }}
""")
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            (port / "encodable_layout_test.blood").write_text(oracle.stdout)
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "encodable_layout_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2000:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
