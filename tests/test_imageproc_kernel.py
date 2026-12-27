"""Direct Rust/Blood comparison for the real imageproc Kernel unchecked read."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocKernel(unittest.TestCase):
    def test_kernel_get_unchecked_matches_rust(self):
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
            name = "kernel__Kernel__a__K__get_unchecked"
            self.assertIsNone(items[name]["todo"])

            oracle_src = root / "src"
            oracle_src.mkdir()
            (oracle_src / "main.rs").write_text(r"""
use imageproc::kernel::Kernel;

fn main() {
    let data = [3i32, 5, 7, 11, 13, 17];
    let kernel = Kernel::new(&data, 3, 2);
    for &(x, y) in &[(0u32, 0u32), (1, 0), (2, 0), (0, 1), (1, 1), (2, 1)] {
        println!("{}", unsafe { kernel.get_unchecked(x, y) });
    }
}
""")
            (root / "Cargo.toml").write_text(f"""
[package]
name = "imageproc-kernel-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
imageproc = {{ path = {json.dumps(str(checkout))}, default-features = false }}
""")
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            values = [int(line) for line in oracle.stdout.splitlines()]
            self.assertEqual(len(values), 6)

            cases = [(0, 0), (1, 0), (2, 0), (0, 1), (1, 1), (2, 1)]
            lines = [
                "namespace baport",
                'test "real Kernel unchecked read" {',
                "    let kernel = kernel__Kernel__a__K__new<i32>([3i32, 5i32, 7i32, 11i32, 13i32, 17i32], 3u32, 2u32)",
            ]
            for (x, y), expected in zip(cases, values):
                lines.append(
                    f"    assert kernel__Kernel__a__K__get_unchecked<i32>(kernel, {x}u32, {y}u32) == {expected}i32"
                )
            lines.append("}")
            (port / "kernel_test.blood").write_text("\n".join(lines) + "\n")

            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "kernel_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                native.stdout,
            )


if __name__ == "__main__":
    unittest.main()
