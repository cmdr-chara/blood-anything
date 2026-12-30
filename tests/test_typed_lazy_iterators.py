import json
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


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedLazyIteratorTranslation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, output, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=output, check=True)
        report = json.loads((output / "translation.json").read_text())
        return report, {item["name"]: item for item in report["functions"]}

    def test_lazy_single_use_reverse_find_differentially(self):
        source = self.root / "lazy.rs"
        source.write_text("""
pub fn lazy_rev_find(n: i32) -> i32 {
    let mut effects = 0i32;
    let xs = (1..5).map(|x| {
        effects = effects.wrapping_mul(10).wrapping_add(x);
        x.wrapping_add(n % 3)
    });
    let found = xs.rev().find(|x| x % 2 == 0).unwrap_or(0);
    found.wrapping_mul(10000).wrapping_add(effects)
}
pub fn filter_once(n: i32) -> i32 {
    let xs = (1..8).filter(|x| x % 2 == 1);
    xs.rev().find(|x| *x > n % 4).unwrap_or(0)
}
""")
        report, items = self.translate(source, self.root / "port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["lazy_rev_find", "filter_once"])
        self.assertEqual(report["verified_samples"], 64)
        self.assertIsNone(items["lazy_rev_find"]["todo"])

    def test_named_local_closures_differentially(self):
        source = self.root / "named.rs"
        source.write_text("""
pub fn named_any(n: i32) -> i32 {
    let f = |x: &i32| *x > n % 5;
    if [1, 2, 3].iter().any(f) { 1 } else { 0 }
}
pub fn named_all_find(n: i32) -> i32 {
    let positive = |x: &i32| *x > 0;
    let even = |x: &&i32| **x % 2 == 0;
    let all = if [1 + n % 2, 2, 3].iter().all(positive) { 10 } else { 0 };
    let found = match [1 + n % 2, 2, 4].iter().find(even) { Some(x) => *x, None => 0 };
    all + found
}
""")
        report, _ = self.translate(source, self.root / "named_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["named_any", "named_all_find"])
        self.assertEqual(report["verified_samples"], 64)

    def test_zip_adapted_right_differentially(self):
        source = self.root / "zip_right.rs"
        source.write_text("""
pub fn zip_map_right(n: i32) -> i32 {
    let ys: [i32; 5] = [1, 2, 3, 4, 5];
    let mut calls = 0i32;
    let total: i32 = [n % 3, 2].iter().zip(ys.iter().map(|x| {
        calls = calls.wrapping_add(1);
        (*x).wrapping_mul(2)
    })).map(|(a, b)| *a + b).sum();
    total.wrapping_mul(100).wrapping_add(calls)
}
pub fn zip_chars_right(n: i32) -> u32 {
    let text = if n % 2 == 0 { "aß" } else { "xyz" };
    [1u32, 2].iter().zip(text.chars()).map(|(a, b)| *a + b as u32).sum()
}
""")
        report, _ = self.translate(source, self.root / "zip_port", "--verify", "--edges")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["zip_map_right", "zip_chars_right"])
        self.assertEqual(report["verified_samples"], 64)

    def test_lazy_reuse_gap_and_unused_are_todos(self):
        source = self.root / "lazy_limits.rs"
        source.write_text("""
pub fn delayed(n: i32) -> i32 {
    let xs = (1..4).map(|x| x + n);
    let unrelated = 1;
    xs.sum::<i32>() + unrelated
}
pub fn unused(n: i32) -> i32 {
    let _xs = (1..4).map(|x| x + n);
    0
}
""")
        output = self.root / "limit_port"
        subprocess.run([*CLI, source, output], check=True)
        report = json.loads((output / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        for name in items:
            todo = items[name]["todo"]
            self.assertTrue(todo)
            # External iterator adaptors can now be rejected during structural
            # type validation (or its closure field) before the lazy-use check. Either way these
            # cases must remain TODO.
            self.assertTrue(
                "std::iter::Map" in todo or "non-Copy generic argument" in todo or "borrowed generic argument" in todo or "unsupported type {closure" in todo,
                todo,
            )

    def test_effects_before_a_lazy_read_are_todos(self):
        source = self.root / "lazy_effects.rs"
        source.write_text("""
pub fn nested(n: i32) -> i32 {
    let mut k = n % 5 + 5;
    let xs = (0..k).map(|x| x * 2);
    let y = { k += 3; xs.sum::<i32>() };
    y + k
}
pub fn operand(n: i32) -> i32 {
    let mut k = n % 5 + 5;
    let xs = (0..k).map(|x| x + 1);
    ({ k += 2; k }) * 1000 + xs.sum::<i32>()
}
pub fn after_local(n: i32) -> i32 {
    let k = n % 5 + 5;
    let xs = (0..k).map(|x| x * 3);
    k + xs.sum::<i32>()
}
""")
        report, items = self.translate(source, self.root / "effects_port", "--verify", "--edges")
        self.assertEqual(report["verified_symbols"], ["after_local"])
        self.assertTrue(items["nested"]["todo"] and items["operand"]["todo"])


if __name__ == "__main__":
    unittest.main()
