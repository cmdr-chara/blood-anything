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

PROBE = r'''
pub fn copy_generic<T: Copy>(v: &mut [T], start: usize, end: usize, dest: usize) {
    v.copy_within(start..end, dest);
}
pub fn copy_concrete(v: &mut [u8]) {
    copy_generic(v, 1, 4, 0);
}
pub fn overlapping_forward(v: &mut [u8]) {
    v.copy_within(0..3, 1);
}
pub fn overlapping_backward(v: &mut [u8]) {
    v.copy_within(2..5, 0);
}
pub fn empty_at_end(v: &mut [u8]) {
    v.copy_within(2..2, 5);
}
pub fn inclusive_negative(v: &mut [u8]) {
    v.copy_within(1..=3, 0);
}
pub fn partial_negative(v: &mut [u8]) {
    v[1..].copy_within(0..2, 1);
}
pub struct Buffer<T, C> { pub tag: T, pub storage: C }
pub fn shift<T: Copy, C: std::ops::DerefMut<Target = [T]>>(
    buf: &mut Buffer<T, C>, start: usize, end: usize, dest: usize,
) {
    buf.storage.copy_within(start..end, dest);
}
pub fn inner(buf: &mut Buffer<u8, Vec<u8>>) { shift(buf, 0, 3, 1); }
pub fn outer(buf: &mut Buffer<u8, Vec<u8>>) { inner(buf); }
fn mark(trace: &mut u32, n: usize) -> usize {
    *trace = *trace * 10 + n as u32;
    n
}
pub fn ordered<T: Copy, C: std::ops::DerefMut<Target = [T]>>(
    buf: &mut Buffer<T, C>, trace: &mut u32,
) {
    buf.storage.copy_within(mark(trace, 1)..mark(trace, 4), mark(trace, 2));
}

pub struct Redirect(pub Vec<u8>, pub Vec<u8>);
impl std::ops::Deref for Redirect {
    type Target = [u8];
    fn deref(&self) -> &[u8] { &self.1 }
}
impl std::ops::DerefMut for Redirect {
    fn deref_mut(&mut self) -> &mut [u8] {
        self.0[0] += 1;
        &mut self.1
    }
}
pub fn redirected(buf: &mut Buffer<u8, Redirect>) { shift(buf, 0, 3, 1); }
'''


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


def array_value(line):
    return line.split("=", 1)[1].strip()


def blood_array(data, suffix="u8"):
    return "[" + ", ".join(part.strip() + suffix for part in data.strip("[]").split(",")) + "]"


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class CopyWithin(unittest.TestCase):
    def test_overlaps_match_rust_and_unsupported_forms_stay_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "probe.rs"
            probe.write_text(PROBE)
            runner = root / "runner.rs"
            runner.write_text(
                '''include!("probe.rs");
fn main() {
    let mut forward = [1u8, 2, 3, 4, 5];
    copy_generic(&mut forward, 0, 3, 1);
    println!("forward={:?}", forward);
    let mut backward = [1u8, 2, 3, 4, 5];
    copy_generic(&mut backward, 2, 5, 0);
    println!("backward={:?}", backward);
    let mut concrete = [1u8, 2, 3, 4, 5];
    copy_concrete(&mut concrete);
    println!("concrete={:?}", concrete);
    let mut empty = [1u8, 2, 3, 4, 5];
    empty_at_end(&mut empty);
    println!("empty={:?}", empty);
    let mut buf = Buffer { tag: 77u8, storage: vec![1, 2, 3, 4, 5] };
    outer(&mut buf);
    println!("outer={:?}", buf.storage);
    shift(&mut buf, 1, 4, 0);
    println!("shift={:?}", buf.storage);
    let mut trace = 0;
    ordered(&mut buf, &mut trace);
    println!("ordered={:?}", buf.storage);
    assert_eq!(trace, 142);
}
'''
            )
            compile_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", str(runner), "-o", str(root / "runner")],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compile_run.returncode, 0, compile_run.stdout + compile_run.stderr)
            run = subprocess.run([str(root / "runner")], capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            values = {}
            for line in run.stdout.splitlines():
                name, data = line.split("=", 1)
                values[name] = blood_array(data)

            port = root / "port"
            result = subprocess.run([*CLI, probe, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["copy_generic", "copy_concrete", "overlapping_forward", "overlapping_backward", "empty_at_end"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            self.assertIsNotNone(items["inclusive_negative"]["todo"])
            self.assertIsNotNone(items["partial_negative"]["todo"])
            self.assertIsNotNone(items["redirected"]["todo"])
            for name in ("shift", "inner", "outer", "ordered"):
                self.assertIsNone(items[name]["todo"], items[name]["todo"])
            [specialization] = [item["name"] for item in report["instances"]
                                if item["rust"] == "shift" and not item["todo"]]
            self.assertIn("pub fn copy_generic__u8", (port / "port.blood").read_text())

            (port / "copy_within_test.blood").write_text(
                f'''namespace baport

test "copy_within overlap directions match Rust" {{
    let forward = [1u8, 2u8, 3u8, 4u8, 5u8]
    copy_generic<u8>(mut forward, 0u64, 3u64, 1u64)
    assert forward == {values['forward']}
    let backward = [1u8, 2u8, 3u8, 4u8, 5u8]
    copy_generic<u8>(mut backward, 2u64, 5u64, 0u64)
    assert backward == {values['backward']}
    let concrete = [1u8, 2u8, 3u8, 4u8, 5u8]
    copy_concrete(mut concrete)
    assert concrete == {values['concrete']}
    let spec = [1u8, 2u8, 3u8, 4u8, 5u8]
    copy_generic__u8(mut spec, 2u64, 5u64, 0u64)
    assert spec == {values['backward']}
    let empty = [1u8, 2u8, 3u8, 4u8, 5u8]
    empty_at_end(mut empty)
    assert empty == {values['empty']}
    let buf = Buffer<u8, Vec<u8>> {{ tag: 77u8, storage: [1u8, 2u8, 3u8, 4u8, 5u8] }}
    outer(mut buf)
    assert buf.storage == {values['outer']}
    shift<u8>(mut buf, 1, 4, 0)
    assert buf.storage == {values['shift']}
    let trace = 0u32
    ordered<u8>(mut buf, mut trace)
    assert trace == 142u32
    assert buf.storage == {values['ordered']}
    let fresh = Buffer<u8, Vec<u8>> {{ tag: 77u8, storage: [1u8, 2u8, 3u8, 4u8, 5u8] }}
    {specialization}(mut fresh, 0, 3, 1)
    assert fresh.storage == {values['outer']}
    assert buf.tag == 77u8
}}
'''
            )
            (port / "copy_within_invalid_test.blood").write_text(
                '''namespace baport

test "invalid source range traps" {
    let input = [1u8, 2u8, 3u8]
    copy_generic<u8>(mut input, 2u64, 1u64, 0u64)
}
'''
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "copy_within_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)
            invalid = subprocess.run(
                ["blood", "--db", str(root / "invalid-db"), "test", "--engine", "native", "copy_within_invalid_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertIn("executed=1 passed=0 failed=1", invalid.stdout + invalid.stderr)

    @unittest.skipUnless(os.environ.get("BA_IMAGE_CHECKOUT"), "requires pinned image checkout")
    def test_image_nested_generic_matches_slice_copy_within(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            image = Path(os.environ["BA_IMAGE_CHECKOUT"])
            oracle = root / "oracle.rs"
            oracle.write_text(
                '''fn main() {
    let mut forward = [1u8, 2, 3, 4, 5];
    forward.copy_within(0..3, 1);
    println!("forward={:?}", forward);
    let mut backward = [1u8, 2, 3, 4, 5];
    backward.copy_within(2..5, 0);
    println!("backward={:?}", backward);
}
'''
            )
            compile_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", str(oracle), "-o", str(root / "oracle")],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compile_run.returncode, 0, compile_run.stdout + compile_run.stderr)
            run = subprocess.run([str(root / "oracle")], capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            values = {}
            for line in run.stdout.splitlines():
                name, data = line.split("=", 1)
                values[name] = blood_array(data)

            port = root / "port"
            result = subprocess.run([*CLI, image / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["copy_within"]["todo"], items["copy_within"].get("todo"))
            (port / "image_copy_within_test.blood").write_text(
                f'''namespace baport

test "image nested copy_within direct generic matches Rust slice semantics" {{
    let forward = [1u8, 2u8, 3u8, 4u8, 5u8]
    copy_within<u8>(mut forward, 0u64, 3u64, 1u64)
    assert forward == {values['forward']}
    let backward = [1u8, 2u8, 3u8, 4u8, 5u8]
    copy_within<u8>(mut backward, 2u64, 3u64, 0u64)
    assert backward == {values['backward']}
    let same = [1u8, 2u8, 3u8]
    copy_within<u8>(mut same, 1u64, 2u64, 1u64)
    assert same == [1u8, 2u8, 3u8]
    let empty = [1u8, 2u8, 3u8]
    copy_within<u8>(mut empty, 2u64, 0u64, 0u64)
    assert empty == [1u8, 2u8, 3u8]
}}
'''
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "image-check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "image-test-db"), "test", "--engine", "native", "image_copy_within_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()
