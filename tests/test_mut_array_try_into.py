import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

PROBE = r'''
pub fn fill_generic<T>(x: &mut [T; 2], value: T) {
    x[0] = value;
}

pub fn convert_generic<T>(buf: &mut [T], offset: usize, value: T) {
    fill_generic((&mut buf[offset..]).try_into().unwrap(), value);
}

pub fn convert_u32(buf: &mut [u32], offset: usize, value: u32) {
    convert_generic(buf, offset, value)
}

pub fn fill_u8(x: &mut [u8; 2]) {
    x[0] = 7;
    x[1] = 8;
}

pub fn whole_u8(buf: &mut [u8]) {
    fill_u8((&mut buf[..]).try_into().unwrap());
}

pub fn short_u8(buf: &mut [u8]) {
    fill_u8((&mut buf[1..]).try_into().unwrap());
}

pub fn bounded_u8(buf: &mut [u8], start: usize, end: usize) {
    fill_u8((&mut buf[start..end]).try_into().unwrap());
}

pub fn generic_probe(seed: u32) -> u32 {
    let mut buf = [1u32, 2];
    convert_generic(&mut buf, 0, seed % 23);
    buf[0] * 10 + buf[1]
}

pub fn offset_probe(seed: u32) -> u32 {
    let mut buf = [1u32, 2, 3];
    convert_generic(&mut buf, 1, seed % 23);
    buf[0] * 100 + buf[1] * 10 + buf[2]
}

pub fn copy_parts(x: &mut [u32; 2]) -> u32 {
    let [a, b] = *x;
    x[0] = 9;
    a * 10 + b
}

pub fn copy_probe(seed: u32) -> u32 {
    let mut buf = [seed % 17, 3];
    copy_parts(&mut buf) * 100 + buf[0]
}

pub struct Owner {
    pub data: [u8; 2],
}

pub fn field_conversion(owner: &mut Owner) {
    fill_u8((&mut owner.data[..]).try_into().unwrap());
}

pub fn bounded_probe(seed: u32) -> u32 {
    let mut buf = [0u8, 1, 2, 3];
    bounded_u8(&mut buf, (seed % 2) as usize, 2 + (seed % 2) as usize);
    buf[0] as u32 * 1000 + buf[1] as u32 * 100 + buf[2] as u32 * 10 + buf[3] as u32
}
'''

NEGATIVE = r'''
pub fn fill_u8(x: &mut [u8; 2]) { x[0] = 7; }

pub fn rebound_conversion(buf: &mut [u8]) {
    let converted = (&mut buf[..]).try_into().unwrap();
    fill_u8(converted);
}

pub fn expect_conversion(buf: &mut [u8]) {
    fill_u8((&mut buf[..]).try_into().expect("exact length"));
}

pub struct Owner {
    pub data: [u8; 2],
}

pub fn indexed_base(owners: &mut [Owner], index: usize) {
    fill_u8((&mut owners[index].data[..]).try_into().unwrap());
}

pub struct Custom([u8; 2]);

impl std::ops::Deref for Custom {
    type Target = [u8];
    fn deref(&self) -> &[u8] { &self.0 }
}

impl std::ops::DerefMut for Custom {
    fn deref_mut(&mut self) -> &mut [u8] { &mut self.0 }
}

pub fn custom_deref(custom: &mut Custom) {
    fill_u8((&mut custom[..]).try_into().unwrap());
}
'''


def installed():
    return shutil.which("cargo") and shutil.which("blood")


@unittest.skipUnless(installed(), "requires cargo and Blood")
class MutableArrayTryInto(unittest.TestCase):
    def translate(self, root, source, *verified, directory="port"):
        probe = root / f"{directory}.rs"
        probe.write_text(source)
        port = root / directory
        flags = ["--verify", "--edges", "--count", "40"] if verified else []
        subprocess.run([*CLI, probe, port, *flags], check=True)
        return port, json.loads((port / "translation.json").read_text())

    def test_reborrowed_array_conversion_writes_through(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            _, verified_report = self.translate(
                root,
                PROBE,
                "generic_probe",
                "offset_probe",
                "bounded_probe",
                "copy_probe",
                directory="verified",
            )
            self.assertEqual(verified_report["verified_samples"], 160)
            self.assertEqual(verified_report["blocked"], 0)
            port, report = self.translate(root, PROBE, directory="port")
            self.assertEqual(report["blocked"], 0)
            statuses = {f["rust"]: f["todo"] for f in report["functions"]}
            for name in [
                "fill_generic",
                "convert_generic",
                "convert_u32",
                "fill_u8",
                "whole_u8",
                "short_u8",
                "bounded_u8",
                "copy_parts",
                "copy_probe",
                "field_conversion",
            ]:
                self.assertIsNone(statuses[name], name)
            text = (port / "port.blood").read_text()
            self.assertIn("pub fn fill_generic<T>(mut x: [T], move value: T)", text)
            self.assertIn("baTryArrayMut", text)
            (port / "direct.blood").write_text(
                '''namespace baport
test "direct generic callee writes through" {
    let buf: Vec<u32> = [1, 2]
    fill_generic<u32>(mut buf, 5)
    assert buf[0u64] == 5 && buf[1u64] == 2
}
test "direct generic conversion writes through" {
    let buf: Vec<u32> = [1, 2, 3]
    convert_generic<u32>(mut buf, 1u64, 9)
    assert buf[0u64] == 1 && buf[1u64] == 9 && buf[2u64] == 3
}
test "specialized conversion writes through" {
    let buf: Vec<u32> = [1, 2, 3]
    convert_u32(mut buf, 1u64, 8)
    assert buf[0u64] == 1 && buf[1u64] == 8 && buf[2u64] == 3
}
test "struct field conversion writes through" {
    let owner = Owner { data: [1u8, 2] }
    field_conversion(mut owner)
    assert owner.data[0u64] == 7u8 && owner.data[1u64] == 8u8
}
test "whole and short exact slices write through" {
    let whole: Vec<u8> = [1u8, 2]
    whole_u8(mut whole)
    assert whole[0u64] == 7u8 && whole[1u64] == 8u8
    let short: Vec<u8> = [1u8, 2, 3]
    short_u8(mut short)
    assert short[0u64] == 1u8 && short[1u64] == 7u8 && short[2u64] == 8u8
}
'''
            )
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(check.stdout)["ok"])
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            shutil.rmtree(port / "panic-db", ignore_errors=True)
            positive = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", "panic-db"],
                cwd=port,
                check=True,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertIn(
                "executed=5 passed=5", positive.stdout + positive.stderr
            )
            (port / "panic_cases.blood").write_text(
                '''namespace baport
test "conversion requires the exact remaining length" {
    let buf: Vec<u8> = [1u8, 2, 3]
    whole_u8(mut buf)
}
'''
            )
            shutil.rmtree(port / "wrong-db", ignore_errors=True)
            wrong = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", "wrong-db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            output = wrong.stdout + wrong.stderr
            self.assertNotEqual(wrong.returncode, 0)
            self.assertIn("executed=6 passed=5 failed=1", output, output)
            self.assertIn("assertion_failed", output, output)
            (port / "panic_cases.blood").unlink()
            shutil.rmtree(port / "range-db", ignore_errors=True)
            final = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", "range-db"],
                cwd=port,
                check=True,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertIn("executed=5 passed=5", final.stdout + final.stderr)

    def test_indirect_and_unproven_conversions_stay_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            _, report = self.translate(root, NEGATIVE)
            statuses = {f["rust"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(statuses["fill_u8"])
            self.assertIsNotNone(statuses["rebound_conversion"])
            self.assertIsNotNone(statuses["expect_conversion"])
            self.assertIsNotNone(statuses["indexed_base"])
            self.assertIsNotNone(statuses["custom_deref"])


if __name__ == "__main__":
    unittest.main()
