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
class WideBytes(unittest.TestCase):
    def test_endian_bytes_and_sha_padding_differentially(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "wide_bytes.rs"
            source.write_text(r"""
fn checksum(bytes: &[u8]) -> u64 {
    let mut out = 0u64;
    for byte in bytes { out = out.wrapping_mul(131).wrapping_add(*byte as u64); }
    out
}
fn wide(seed: u64) -> u128 {
    ((seed as u128) << 64) | (seed as u128).wrapping_mul(3)
}
pub fn be_checksum(seed: u64) -> u64 { checksum(&wide(seed).to_be_bytes()) }
pub fn le_checksum(seed: u64) -> u64 { checksum(&wide(seed).to_le_bytes()) }
pub fn ne_checksum(seed: u64) -> u64 { checksum(&wide(seed).to_ne_bytes()) }
fn sha512_pad(msg: &[u8]) -> Vec<u8> {
    let len_bits: u128 = (msg.len() as u128)
        .checked_mul(8)
        .expect("message too long for SHA-512");
    let mut padded = msg.to_vec();
    padded.push(0x80);
    while padded.len() % 128 != 112 { padded.push(0x00); }
    padded.extend_from_slice(&len_bits.to_be_bytes());
    padded
}
pub fn sha_pad_checksum(seed: u64) -> u64 {
    let len = ((seed % 200) + 1) as usize;
    let mut msg = Vec::new();
    for index in 0..len { msg.push((index as u8).wrapping_add(seed as u8)); }
    checksum(&sha512_pad(&msg))
}
""")
            port = root / "port"
            translated = subprocess.run(
                [*CLI, source, port, "--verify", "--edges"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            self.assertCountEqual(
                report["verified_symbols"],
                ["be_checksum", "le_checksum", "ne_checksum", "sha_pad_checksum"],
            )
            self.assertEqual(report["verified_samples"], 128)
            self.assertTrue(all(item["todo"] is None for item in report["functions"]))


if __name__ == "__main__":
    unittest.main()
