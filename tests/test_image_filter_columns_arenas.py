"""Direct Rust/Blood comparison for image filter column arenas."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, ROOT, TOOLCHAIN, installed


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGE_CHECKOUT")
class ImageFilterColumnsArenas(unittest.TestCase):
    def test_generic_exact_chunk_copy_matches_rust(self):
        checkout = IMAGE.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/image"])
        source = (checkout / "src/imageops/filter_1d.rs").read_text()
        kernel_start = source.index("#[derive(Debug, Clone, Copy)]\nstruct KernelShape")
        kernel_end = source.index("\n/// Pads an image row", kernel_start)
        kernel_types = source[kernel_start:kernel_end].strip()
        arena_start = source.index("#[derive(Clone)]\nstruct ArenaColumns")
        arena_end = source.index("\ntrait ToStorage", arena_start)
        arena_body = source[arena_start:arena_end].strip()
        self.assertIn("chunks_exact_mut(stride)", arena_body)
        self.assertIn("copy_from_slice", arena_body)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["make_columns_arenas"]["todo"], items["make_columns_arenas"]["todo"])

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text('''
[package]
name = "image-columns-oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
num-traits = "0.2.19"
''')
            (root / "src/main.rs").write_text('''
use num_traits::AsPrimitive;

''' + kernel_types + "\n\n" + arena_body + r'''

fn print_vec(name: &str, values: &[u8]) {
    println!("    assert {name}.len() == {}u64", values.len());
    for (index, value) in values.iter().enumerate() {
        println!("    assert {name}[{index}u64] == {value}u8");
    }
}

fn main() {
    let image0: Vec<u8> = (0..12u8).map(|x| x * 7 + 1).collect();
    let out0 = make_columns_arenas::<u8, 1>(
        &image0,
        FilterImageSize { width: 3, height: 4 },
        KernelShape { width: 1, height: 3 },
    );
    let image1: Vec<u8> = (0..16u8).map(|x| x * 5 + 3).collect();
    let out1 = make_columns_arenas::<u8, 2>(
        &image1,
        FilterImageSize { width: 2, height: 4 },
        KernelShape { width: 1, height: 5 },
    );

    println!("namespace baport");
    println!("struct K1 {{}}");
    println!("impl BaConst_usize for K1 {{ fn value() -> u64 {{ 1u64 }} }}");
    println!("struct K2 {{}}");
    println!("impl BaConst_usize for K2 {{ fn value() -> u64 {{ 2u64 }} }}");
    println!("impl BaTrait_std_default_Default for u8 {{ fn default() -> u8 {{ 0u8 }} }}");
    println!("test \u{22}filter column arenas\u{22} {{");
    println!("    let input0 = [{}]", image0.iter().map(|x| format!("{x}u8")).collect::<Vec<_>>().join(", "));
    println!("    let input1 = [{}]", image1.iter().map(|x| format!("{x}u8")).collect::<Vec<_>>().join(", "));
    println!("    let arena0 = make_columns_arenas<u8, K1>(input0, FilterImageSize {{ width: 3u64, height: 4u64 }}, KernelShape {{ width: 1u64, height: 3u64 }})");
    println!("    let arena1 = make_columns_arenas<u8, K2>(input1, FilterImageSize {{ width: 2u64, height: 4u64 }}, KernelShape {{ width: 1u64, height: 5u64 }})");
    print_vec("arena0.top_pad", &out0.top_pad);
    print_vec("arena0.bottom_pad", &out0.bottom_pad);
    print_vec("arena1.top_pad", &out1.top_pad);
    print_vec("arena1.bottom_pad", &out1.bottom_pad);
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            (port / "columns_arenas_test.blood").write_text(oracle.stdout)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "columns_arenas_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output)
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
