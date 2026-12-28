"""Direct Rust/Blood comparison for imageproc lowest-energy seam selection."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_imageproc_mir_oracle import CLI, IMAGEPROC, ROOT, installed


@unittest.skipUnless(installed(), "requires Blood, pinned rustc and BA_IMAGEPROC_CHECKOUT")
class ImageprocLowestSeams(unittest.TestCase):
    def test_lowest_energy_seams_match_rust(self):
        checkout = IMAGEPROC.resolve()
        pinned = json.loads((ROOT / "benchmarks/sources.json").read_text())
        actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=checkout, text=True).strip()
        self.assertEqual(actual, pinned["image-rs/imageproc"])
        seam = (checkout / "src/seam_carving.rs").read_text()
        struct_start = seam.index("#[derive(Debug, Clone)]\npub struct VerticalSeams")
        struct_end = seam.index("\n}\n\nimpl VerticalSeams", struct_start) + 3
        vertical_seams = seam[struct_start:struct_end]
        impl_start = seam.index("impl VerticalSeams {", struct_end)
        impl_end = seam.index("\n}\n\n/// Reduces the width", impl_start) + 3
        methods = seam[impl_start:impl_end]
        self.assertIn("select_nth_unstable_by", methods)
        self.assertIn("pub fn lowest_energy_seams", methods)

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, checkout / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "seam_carving__VerticalSeams_lowest_energy_seams",
                "seam_carving__VerticalSeams_to_vec_lowest",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))

            (root / "src").mkdir()
            (root / "Cargo.toml").write_text('''
[package]
name = "imageproc-lowest-seams-oracle"
version = "0.1.0"
edition = "2021"
[workspace]
''')
            (root / "src/main.rs").write_text('''
pub struct VerticalSeam(Vec<u32>);

''' + vertical_seams + "\n" + methods + r'''

fn i8s(values: &[i8]) -> String {
    values.iter().map(|value| format!("{value}i8")).collect::<Vec<_>>().join(", ")
}
fn u64s(values: &[u64]) -> String {
    values.iter().map(|value| format!("{value}u64")).collect::<Vec<_>>().join(", ")
}

fn print_seams(name: &str, seams: &VerticalSeams) {
    println!(
        "    let {name}: VerticalSeams = VerticalSeams {{ deltas: [{}], seam_energies: [{}], width: {}u32, height: {}u32 }}",
        i8s(&seams.deltas), u64s(&seams.seam_energies), seams.width, seams.height
    );
}

fn emit_case(case: usize, seams: &VerticalSeams, counts: &[usize]) {
    let name = format!("seams{case}");
    print_seams(&name, seams);
    for (count_index, count) in counts.iter().enumerate() {
        let actual = seams.lowest_energy_seams(*count);
        let out = format!("lowest{case}x{count_index}");
        println!("    let {out} = seam_carving__VerticalSeams_lowest_energy_seams({name}, {count}u64)");
        println!("    assert {out}.len() == {}u64", actual.len());
        for (index, value) in actual.iter().enumerate() {
            println!("    assert {out}[{index}] == {value}u64");
        }
        let actual_vec = seams.to_vec_lowest(*count);
        let vecout = format!("lowestvec{case}x{count_index}");
        println!("    let {vecout} = seam_carving__VerticalSeams_to_vec_lowest({name}, {count}u64)");
        println!("    assert {vecout}.len() == {}u64", actual_vec.len());
        for (seam_index, vertical) in actual_vec.iter().enumerate() {
            println!("    assert {vecout}[{seam_index}].field0.len() == {}u64", vertical.0.len());
            for (at, x) in vertical.0.iter().enumerate() {
                println!("    assert {vecout}[{seam_index}].field0[{at}] == {x}u32");
            }
        }
    }
}

fn main() {
    println!("namespace baport");
    println!("test \u{22}lowest seams\u{22} {{");

    let width = 5usize;
    let height = 4usize;
    let mut deltas = Vec::new();
    for _y in 0..height - 1 {
        for x in 0..width {
            deltas.push(if x == 0 { 1i8 } else if x == width - 1 { -1 } else { (x % 3) as i8 - 1 });
        }
    }
    let first = VerticalSeams {
        deltas,
        seam_energies: vec![50u64, 10, 40, 20, 30],
        width: width as u32,
        height: height as u32,
    };
    emit_case(0, &first, &[0usize, 1, 3, 5, 6]);

    let second = VerticalSeams {
        deltas: vec![],
        seam_energies: vec![7u64, 3, 5],
        width: 3,
        height: 1,
    };
    emit_case(1, &second, &[1usize, 3, 4]);
    println!("}}");
}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=root, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            (port / "lowest_seams_test.blood").write_text(oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "lowest_seams_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()
