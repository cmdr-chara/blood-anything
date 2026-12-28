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
class ImageVecTryReserve(unittest.TestCase):
    def test_real_helper_instance_and_caller_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            patched = root / "patched-image"
            patched.mkdir()
            shutil.copytree(IMAGE / "src", patched / "src")
            for name in ["Cargo.toml", "Cargo.lock", "README.md", "LICENSE-APACHE", "LICENSE-MIT"]:
                source = IMAGE / name
                if source.exists():
                    shutil.copy(source, patched / name)
            lib = patched / "src/lib.rs"
            lib.write_text(lib.read_text().replace("mod utils;", "pub mod utils;", 1))
            utils = patched / "src/utils/mod.rs"
            utils.write_text(utils.read_text().replace(
                "pub(crate) fn vec_try_with_capacity", "pub fn vec_try_with_capacity", 1
            ))

            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                f'''[package]
name = "image-try-reserve-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
image = {{ path = {json.dumps(str(patched))}, default-features = false }}
'''
            )
            (oracle / "src/main.rs").write_text(r'''use image::utils::vec_try_with_capacity;

fn main() {
    println!("namespace baport");
    println!("test \"image exact vector reserve\" {{");
    for capacity in [0usize, 1, 3] {
        let direct: Vec<u8> = vec_try_with_capacity(capacity).unwrap();
        println!("    assert match (try vec_try_with_capacity__u8({capacity}u64)) {{ .Ok(v) => v.len() == {}u64, .Err(_) => false }}", direct.len());
    }
    assert!(vec_try_with_capacity::<u8>(usize::MAX).is_err());
    println!("    assert match (try vec_try_with_capacity__u8({}u64)) {{ .Ok(_) => false, .Err(_) => true }}", usize::MAX);
    println!("    assert match (try allocate_row_buffer(3u64)) {{ .Ok(v) => v.len() == 3u64 && v[0] == 0u8 && v[1] == 0u8 && v[2] == 0u8, .Err(_) => false }}");
    println!("    assert match (try allocate_row_buffer({}u64)) {{ .Ok(_) => false, .Err(_) => true }}", usize::MAX);
    println!("}}");
}
''')
            run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=oracle, capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)

            port = root / "port"
            translated = subprocess.run([*CLI, IMAGE / "Cargo.toml", port], capture_output=True, text=True, timeout=600)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(functions["utils::vec_try_with_capacity"]["todo"], "vector element layout")
            self.assertIsNone(functions["codecs::bmp::decoder::allocate_row_buffer"]["todo"])
            self.assertIsNone(functions["codecs::bmp::decoder::BmpDecoder::<R>::read_icc_profile"]["todo"])
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIsNone(instances["vec_try_with_capacity__u8"]["todo"])
            (port / "try_reserve_test.blood").write_text(run.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "try_reserve_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
