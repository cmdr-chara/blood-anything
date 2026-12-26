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
IMAGE_ENV = os.environ.get("BA_IMAGE_CHECKOUT")
IMAGE = Path(IMAGE_ENV) if IMAGE_ENV else None


def installed():
    return (
        IMAGE is not None
        and IMAGE.exists()
        and shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and the pinned image checkout")
class ImageResizeDimensions(unittest.TestCase):
    def test_resize_dimensions_matches_rust_extremes(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            patched = root / "patched-image"
            patched.mkdir()
            shutil.copytree(IMAGE / "src", patched / "src")
            for name in ["Cargo.toml", "Cargo.lock", "README.md", "LICENSE-APACHE", "LICENSE-MIT"]:
                source = IMAGE / name
                if source.exists():
                    shutil.copy(source, patched / name)
            utils = patched / "src/math/utils.rs"
            utils.write_text(
                utils.read_text().replace(
                    "pub(crate) fn resize_dimensions(",
                    "pub fn resize_dimensions(",
                    1,
                )
            )
            math_mod = patched / "src/math/mod.rs"
            math_mod.write_text(
                math_mod.read_text().replace(
                    "pub(super) use utils::resize_dimensions;",
                    "pub use utils::resize_dimensions;",
                    1,
                )
            )

            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                """[package]
name = "image-resize-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
image = { path = "%s", default-features = false }
"""
                % patched.as_posix()
            )
            cases = [
                (100, 200, 200, 500, True),
                (4264, 2476, 3840, 2160, True),
                (2476, 4264, 2160, 3840, False),
                (1, 150, 128, 128, False),
                (0xFFFFFFFF, 100, 0xFFFFFFFF, 200, True),
                (100, 0xFFFFFFFF, 200, 0xFFFFFFFF, True),
                (0, 10, 5, 5, False),
                (0, 10, 0, 5, False),
                (10, 0, 5, 0, True),
            ]
            lines = "\n".join(
                '    println!("c{}={{:?}}", resize_dimensions({}, {}, {}, {}, {}));'.format(
                    index, case[0], case[1], case[2], case[3], str(case[4]).lower()
                )
                for index, case in enumerate(cases)
            )
            (oracle / "src/main.rs").write_text(
                """use image::math::resize_dimensions;

fn main() {
%s
}
"""
                % lines
            )
            run = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=oracle, capture_output=True, text=True
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            values = {}
            for line in run.stdout.splitlines():
                name, data = line.split("=", 1)
                values[name] = data.strip()
            self.assertEqual(len(values), len(cases))

            port = root / "port"
            result = subprocess.run(
                [*CLI, IMAGE / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["resize_dimensions"]["todo"])

            def blood_tuple(data):
                left, right = data.strip("()").split(", ")
                return f"({left}u32, {right}u32)"

            assertions = []
            for index, case in enumerate(cases):
                fill = "true" if case[4] else "false"
                args = ", ".join([f"{part}u32" for part in case[:4]] + [fill])
                assertions.append(
                    f"    assert resize_dimensions({args}) == {blood_tuple(values[f'c{index}'])}"
                )
            (port / "resize_dimensions_oracle.blood").write_text(
                """namespace baport

test "resize dimensions direct extremes" {
%s
}
"""
                % "\n".join(assertions)
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "resize-check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "resize-test-db"), "test", "--engine", "native", "resize_dimensions_oracle.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)

    def test_unproven_static_float_operation_stays_todo(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "probe.rs"
            source.write_text(
                r"""
pub fn static_rem_euclid() -> f64 {
    f64::rem_euclid(5.0, 2.0)
}
"""
            )
            port = root / "port"
            result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(
                items["static_rem_euclid"]["todo"],
                "call to std::f64::<impl f64>::rem_euclid",
            )


if __name__ == "__main__":
    unittest.main()
