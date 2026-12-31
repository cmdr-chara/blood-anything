import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", Path(__file__).resolve().parents[2] / "clones" / "Rust"))
SORT_LAST_SOURCE = r'''
pub fn rotate_probe(n: u64) -> u64 {
    let input = "aé猫";
    let i = match n % 4 { 0 => 0, 1 => 1, 2 => 3, _ => 6 };
    let mut table = Vec::new();
    table.push(input[i..].to_owned() + &input[..i]);
    let mut out = 0u64;
    for byte in table[0].bytes() { out = out * 256 + byte as u64; }
    out
}
pub fn string_sort_probe(n: i32) -> u64 {
    let mut values = vec![
        String::from("z"),
        format!("a{}", (n % 3).abs()),
        String::from("aa"),
        String::from("á"),
        String::from("a0"),
        String::from("a0"),
    ];
    values.sort();
    let mut out = 0u64;
    for value in values {
        for byte in value.bytes() {
            out = out.wrapping_mul(257).wrapping_add(byte as u64);
        }
        out = out.wrapping_mul(257).wrapping_add(255);
    }
    out
}
pub fn string_sort_unstable_probe(n: i32) -> u64 {
    let mut values = vec!["b".to_owned(), format!("a{}", (n % 2).abs()), "á".to_owned(), "aa".to_owned()];
    values.sort_unstable();
    let mut out = 0u64;
    for value in values {
        for byte in value.bytes() { out = out.wrapping_mul(251).wrapping_add(byte as u64) }
        out = out.wrapping_mul(251).wrapping_add(254);
    }
    out
}
pub fn chars_last_probe(n: i32) -> u64 {
    let text = if n % 3 == 0 { "" } else if n % 3 == 1 { "azá" } else { "xy" };
    text.chars().last().map(|c| c as u64).unwrap_or(99)
}
pub fn take_last_probe(n: i32) -> u64 {
    std::iter::repeat((n.rem_euclid(7) + 1) as u64)
        .take(n.rem_euclid(4) as usize)
        .last()
        .unwrap_or(99)
}
pub struct NoCopy(pub u64);
impl Drop for NoCopy { fn drop(&mut self) {} }
pub fn last_drop_probe(values: Vec<NoCopy>) -> bool {
    values.into_iter().last().is_some()
}
#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub struct Key(pub u64);
pub fn custom_string_sort_probe(mut values: Vec<Key>) -> u64 {
    values.sort();
    values.len() as u64
}
pub fn range_last_probe(n: u64) -> Option<u64> { (0..n).last() }
pub struct Override(u64);
impl Iterator for Override {
    type Item = u64;
    fn next(&mut self) -> Option<u64> { None }
    fn last(self) -> Option<u64> { Some(self.0) }
}
pub fn override_last(n: u64) -> u64 { Override(n).last().unwrap_or(42) }
'''

REAL_BWT_SOURCE = r'''
#[path=''' + json.dumps(str(CHECKOUT / "src/compression/burrows_wheeler_transform.rs")) + r''']
mod bwt;
pub use bwt::{bwt_transform, reverse_bwt};
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class StringSortLast(unittest.TestCase):
    def translate(self, source, target, *extra):
        result = subprocess.run(
            [*CLI, source, target, *extra],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def native(self, port, name, text):
        test = port / name
        test.write_text(text)
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port / (name + ".db"), test],
            cwd=port,
            capture_output=True,
            text=True,
            env={
                **os.environ,
                "BLOOD_NO_VERDICT_CACHE": "1",
            },
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("executed=1 passed=1", result.stdout)

    def test_string_sort_and_last_differential_with_negatives(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "input.rs"
            fixture.write_text(SORT_LAST_SOURCE)
            port = root / "sort-last-port"
            self.translate(fixture, port, "--verify", "--edges")
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(
                report["verified_symbols"],
                [
                    "rotate_probe",
                    "string_sort_probe",
                    "string_sort_unstable_probe",
                    "chars_last_probe",
                    "take_last_probe",
                    "override_last",
                ],
            )
            self.assertEqual(report["verified_samples"], 192)
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(functions["custom_string_sort_probe"]["todo"], "sort of a non-scalar element")
            self.assertIsNotNone(functions["last_drop_probe"]["todo"])
            self.assertEqual(functions["range_last_probe"]["todo"], "iterator terminal last")

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the Rust checkout")
    def test_real_bwt_oracle_check_and_native(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "input.rs"
            fixture.write_text(REAL_BWT_SOURCE)
            port = root / "bwt-port"
            self.translate(fixture, port)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(functions["bwt::all_rotations"]["todo"])
            self.assertIsNone(functions["bwt::bwt_transform"]["todo"])
            self.assertIsNone(functions["bwt::reverse_bwt"]["todo"])
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "bwt-check.db"],
                cwd=port,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

            oracle = root / "oracle.rs"
            oracle.write_text(REAL_BWT_SOURCE + r'''
fn main() {
    for s in ["^BANANA", "panamabanana", "a"] {
        let r = bwt_transform(s);
        println!("{}|{}|{}", r.bwt_string, r.idx_original_string, reverse_bwt(&r.bwt_string, r.idx_original_string));
    }
    println!("{}", reverse_bwt("aaaadss_c__aa", 3));
}
''')
            binary = root / "oracle-bin"
            build = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2021", oracle, "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(build.returncode, 0, build.stderr)
            rust = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(rust.returncode, 0, rust.stderr)
            self.assertEqual(
                rust.stdout.splitlines(),
                [
                    "BNN^AAA|6|^BANANA",
                    "mnpbnnaaaaaa|11|panamabanana",
                    "a|0|a",
                    "a_asa_da_casa",
                ],
            )
            self.native(
                port,
                "bwt_test.blood",
                '''test "real Burrows-Wheeler cases" {
    let a = baport.bwt_transform("^BANANA")
    assert a.bwt_string == "BNN^AAA"
    assert a.idx_original_string == 6u64
    assert baport.reverse_bwt(a.bwt_string, a.idx_original_string) == "^BANANA"
    let b = baport.bwt_transform("panamabanana")
    assert b.bwt_string == "mnpbnnaaaaaa"
    assert b.idx_original_string == 11u64
    assert baport.reverse_bwt(b.bwt_string, b.idx_original_string) == "panamabanana"
    let c = baport.bwt_transform("a")
    assert c.bwt_string == "a"
    assert c.idx_original_string == 0u64
    assert baport.reverse_bwt("aaaadss_c__aa", 3u64) == "a_asa_da_casa"
}
''',
            )


if __name__ == "__main__":
    unittest.main()
