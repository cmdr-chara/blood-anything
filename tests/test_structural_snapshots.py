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


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class StructuralSnapshots(unittest.TestCase):
    def test_nested_immutable_reader_snapshots(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""
pub struct Reader<'a> { text: &'a str }
pub struct Store<R> { reader: R }

pub fn make<'a>(text: &'a str) -> Store<Reader<'a>> {
    Store { reader: Reader { text } }
}

pub fn read(store: Store<Reader<'_>>) -> u32 {
    store.reader.text.len() as u32
}

pub fn root(n: u32) -> u32 {
    let input = if n == 0 { "a" } else { "abcd" };
    read(make(input)) + n
}

pub struct BadCell<'a> { value: &'a std::cell::Cell<u32> }
pub struct Mut<'a> { value: &'a mut u32 }
pub struct Manual(u32);
impl Clone for Manual {
    fn clone(&self) -> Self { Manual(self.0 + 1) }
}
pub struct ManualRef<'a> { value: &'a Manual }
pub struct Cycle<'a> { next: Option<&'a Cycle<'a>>, value: u32 }
pub struct CycleRef<'a> { value: &'a Cycle<'a> }
pub struct Dropish(String);
impl Drop for Dropish {
    fn drop(&mut self) {}
}
pub struct PhantomReader<'a, T> { value: &'a u32, marker: std::marker::PhantomData<T> }
pub struct ProjectedReader<'a, I: Iterator> { value: &'a u32, iter: std::vec::IntoIter<I::Item> }

pub fn cell_root(input: &std::cell::Cell<u32>) -> Store<BadCell<'_>> {
    Store { reader: BadCell { value: input } }
}

pub fn manual_root(input: &Manual) -> Store<ManualRef<'_>> {
    Store { reader: ManualRef { value: input } }
}

pub fn cyclic_root<'a>(input: &'a Cycle<'a>) -> Store<CycleRef<'a>> {
    Store { reader: CycleRef { value: input } }
}

pub fn phantom_root(input: &u32) -> Store<PhantomReader<'_, Dropish>> {
    Store { reader: PhantomReader { value: input, marker: std::marker::PhantomData } }
}

pub fn projected_root<'a, I: Iterator>(input: &'a u32, iter: std::vec::IntoIter<I::Item>) -> Store<ProjectedReader<'a, I>> {
    Store { reader: ProjectedReader { value: input, iter } }
}

pub fn mut_root(input: &mut u32) -> Store<Mut<'_>> {
    Store { reader: Mut { value: input } }
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port, "--verify"], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_symbols"], ["root"])
            self.assertEqual(report["verified_samples"], 32)
            items = {item["name"]: item for item in report["functions"]}
            for name in ["make", "read", "root"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["cell_root"]["todo"], "borrowed generic argument BadCell<'_>")
            self.assertEqual(items["mut_root"]["todo"], "loan wrapper return")
            self.assertEqual(items["manual_root"]["todo"], "borrowed generic argument ManualRef<'_>")
            self.assertEqual(items["cyclic_root"]["todo"], "whole use of partial struct Cycle")
            self.assertEqual(items["phantom_root"]["todo"], "unsupported item Dropish")
            self.assertEqual(items["projected_root"]["todo"], "borrowed generic argument ProjectedReader<'_, I>")

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            (port / "structural_snapshot_test.blood").write_text("""namespace baport
test "structural snapshot literals" {
    assert root(0) == 1
    assert root(4) == 8
}
""")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "structural_snapshot_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)


if __name__ == "__main__":
    unittest.main()
