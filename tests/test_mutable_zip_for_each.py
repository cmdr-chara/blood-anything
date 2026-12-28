"""Write-through mutable zip for_each scans."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r'''
fn mark(log: &mut Vec<&'static str>, label: &'static str, value: u32) -> u32 {
    log.push(label);
    value
}

pub fn zip_left(target: &mut [u32], log: &mut Vec<&'static str>) {
    target[mark(log, "ls", 0) as usize..mark(log, "le", 2) as usize]
        .iter_mut()
        .zip(mark(log, "rs", 0)..mark(log, "re", 2))
        .for_each(|(a, b)| *a += b);
}

pub fn zip_right(target: &mut [u32], log: &mut Vec<&'static str>) {
    (mark(log, "rs", 0)..mark(log, "re", 2))
        .zip(target[mark(log, "ls", 0) as usize..mark(log, "le", 2) as usize].iter_mut())
        .for_each(|(b, a)| *a += b);
}

pub fn zip_local_closure(target: &mut [u32], values: &[u32]) {
    let update = |(slot, value): (&mut u32, &u32)| *slot = *value + 1;
    target.iter_mut().zip(values.iter()).for_each(update);
}


pub fn zip_inline_capture(target: &mut [u32], values: &[u32], add: u32) {
    target.iter_mut().zip(values.iter()).for_each(|(slot, value)| *slot = *value + add);
}

pub struct Wrap {
    data: Vec<u32>,
}

impl std::ops::Deref for Wrap {
    type Target = [u32];
    fn deref(&self) -> &Self::Target { &self.data }
}

impl std::ops::DerefMut for Wrap {
    fn deref_mut(&mut self) -> &mut Self::Target { &mut self.data }
}

pub fn zip_whole_vec_deref(wrap: &mut Wrap, values: &[u32]) {
    wrap.iter_mut().zip(values.iter()).for_each(|(slot, value)| *slot += *value);
}
'''

NEGATIVE = r'''
pub struct Computed {
    data: Vec<u32>,
    start: usize,
}

impl std::ops::Deref for Computed {
    type Target = [u32];
    fn deref(&self) -> &Self::Target { &self.data[self.start..] }
}

impl std::ops::DerefMut for Computed {
    fn deref_mut(&mut self) -> &mut Self::Target { &mut self.data[self.start..] }
}

pub fn zip_computed_deref(value: &mut Computed, values: &[u32]) {
    value.iter_mut().zip(values.iter()).for_each(|(slot, value)| *slot += *value);
}

pub fn zip_captured_local(target: &mut [u32], values: &[u32]) {
    let add = 1u32;
    let update = |(slot, value): (&mut u32, &u32)| *slot = *value + add;
    target.iter_mut().zip(values.iter()).for_each(update);
}

pub fn zip_both_mutable(left: &mut [u32], right: &mut [u32]) {
    left.iter_mut().zip(right.iter_mut()).for_each(|(left, right)| *left += *right);
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class MutableZipForEach(unittest.TestCase):
    def translate(self, root, source):
        fixture = root / "fixture.rs"
        fixture.write_text(source)
        port = root / "port"
        subprocess.run([*CLI, fixture, port], check=True)
        return port, json.loads((port / "translation.json").read_text())

    def test_writeback_lengths_positional_order_and_deref(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, report = self.translate(root, SOURCE)
            items = {item["rust"]: item for item in report["functions"]}
            for name in ["zip_left", "zip_right", "zip_local_closure", "zip_inline_capture", "zip_whole_vec_deref"]:
                self.assertIsNone(items[name]["todo"], items[name])

            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + r'''
fn main() {
    let mut target = vec![10u32, 20, 30];
    let mut log = Vec::new();
    zip_left(&mut target, &mut log);
    println!("{}|{}|{}|{}", target[0], target[1], target[2], log.join(","));
    let mut target = vec![10u32, 20, 30];
    let mut log = Vec::new();
    zip_right(&mut target, &mut log);
    println!("{}|{}|{}|{}", target[0], target[1], target[2], log.join(","));
    let mut target = vec![0u32, 0, 9];
    zip_local_closure(&mut target, &[4, 5, 6, 7]);
    println!("{}|{}|{}", target[0], target[1], target[2]);
    let mut wrap = Wrap { data: vec![1u32, 2, 3] };
    zip_whole_vec_deref(&mut wrap, &[10, 20]);
    println!("{}|{}|{}", wrap.data[0], wrap.data[1], wrap.data[2]);
}
''')
            binary = root / "oracle-bin"
            build = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", oracle, "-o", binary],
                capture_output=True, text=True,
            )
            self.assertEqual(build.returncode, 0, build.stderr)
            rust = subprocess.check_output([binary], text=True).splitlines()
            left, right, local, deref = [line.split("|") for line in rust]
            (port / "zip_test.blood").write_text(f'''namespace baport
test "mutable zip for each" {{
    let target: Vec<u32> = [10u32, 20u32, 30u32]
    let log: Vec<str> = []
    zip_left(mut target[..], mut log)
    assert target[0] == {left[0]}u32
    assert target[1] == {left[1]}u32
    assert target[2] == {left[2]}u32
    assert log[0] == "ls"
    assert log[1] == "le"
    assert log[2] == "rs"
    assert log[3] == "re"

    let target2: Vec<u32> = [10u32, 20u32, 30u32]
    let log2: Vec<str> = []
    zip_right(mut target2[..], mut log2)
    assert target2[0] == {right[0]}u32
    assert target2[1] == {right[1]}u32
    assert target2[2] == {right[2]}u32
    assert log2[0] == "rs"
    assert log2[1] == "re"
    assert log2[2] == "ls"
    assert log2[3] == "le"

    let local_target: Vec<u32> = [0u32, 0u32, 9u32]
    zip_local_closure(mut local_target[..], [4u32, 5u32, 6u32, 7u32][..])
    assert local_target[0] == {local[0]}u32
    assert local_target[1] == {local[1]}u32
    assert local_target[2] == {local[2]}u32

    let capture_target: Vec<u32> = [0u32, 0u32]
    zip_inline_capture(mut capture_target[..], [4u32, 5u32][..], 3u32)
    assert capture_target[0] == 7u32
    assert capture_target[1] == 8u32

    let wrap = Wrap {{ data: [1u32, 2u32, 3u32] }}
    zip_whole_vec_deref(mut wrap, [10u32, 20u32][..])
    assert wrap.data[0] == {deref[0]}u32
    assert wrap.data[1] == {deref[1]}u32
    assert wrap.data[2] == {deref[2]}u32
}}
''')
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "zip_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2000:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

    def test_computed_deref_and_two_mutable_sides_stay_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            _, report = self.translate(root, NEGATIVE)
            items = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(items["zip_computed_deref"]["todo"], "overloaded slice dereference")
            self.assertEqual(items["zip_both_mutable"]["todo"], "zip source")
            self.assertEqual(items["zip_captured_local"]["todo"], "mutable zip callback capture")


if __name__ == "__main__":
    unittest.main()
