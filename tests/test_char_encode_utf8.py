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
class CharEncodeUtf8(unittest.TestCase):
    def test_scalar_boundaries_writeback_and_short_buffers(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""fn score_text(text: &str) -> u32 {
    let first = text.as_bytes()[0] as u32;
    let last = text.as_bytes()[text.len() - 1] as u32;
    let len = text.len() as u32;
    len * 1000 + first + last
}

fn encoded(c: char) -> u32 {
    score_text(c.encode_utf8(&mut [0u8; 4]))
}

fn writeback(c: char) -> u32 {
    let mut buf = [77u8; 4];
    let len = c.encode_utf8(&mut buf).len() as u32;
    let checksum = buf[0] as u32 + buf[1] as u32 * 2 + buf[2] as u32 * 3 + buf[3] as u32 * 4;
    len * 10000 + checksum
}

fn small1(c: char) -> usize {
    let mut buf = [0u8; 1];
    c.encode_utf8(&mut buf).len()
}

fn small2(c: char) -> usize {
    let mut buf = [0u8; 2];
    c.encode_utf8(&mut buf).len()
}

fn small3(c: char) -> usize {
    let mut buf = [0u8; 3];
    c.encode_utf8(&mut buf).len()
}

fn effects() -> u32 {
    let mut state = 0u32;
    let len = {
        state = state * 2 + 1;
        'α'
    }
    .encode_utf8(&mut {
        state = state * 10 + 3;
        [0u8; 4]
    })
    .len() as u32;
    state * 10 + len
}

pub fn root(n: u32) -> u32 {
    let c = match n % 7 {
        0 => 'a',
        1 => '\u{7f}',
        2 => '\u{80}',
        3 => '\u{7ff}',
        4 => '\u{800}',
        5 => '\u{ffff}',
        _ => '\u{10ffff}',
    };
    let tight = match n % 4 {
        1 if c.len_utf8() <= 2 => small2(c) as u32,
        2 if c.len_utf8() <= 3 => small3(c) as u32,
        3 if c.len_utf8() == 1 => small1(c) as u32,
        _ => 0,
    };
    encoded(c) + writeback(c) + tight + if n == 0 { effects() } else { 0 }
}

pub struct Holder {
    buf: [u8; 4],
}

pub fn field_buffer(holder: &mut Holder, c: char) -> usize {
    c.encode_utf8(&mut holder.buf).len()
}

pub fn reference_buffer(buffer: &mut [u8; 4], c: char) -> usize {
    c.encode_utf8(&mut *buffer).len()
}

pub fn block_reference(c: char) -> usize {
    let mut buf = [0u8; 4];
    c.encode_utf8({ &mut buf }).len()
}

pub fn choose_reference(which: bool, c: char) -> usize {
    let mut a = [0u8; 4];
    let mut b = [0u8; 4];
    c.encode_utf8(if which { &mut a } else { &mut b }).len()
}

pub fn mutable_alias(c: char) -> usize {
    let mut buf = [0u8; 4];
    let text = c.encode_utf8(&mut buf);
    text.len()
}

pub fn shared_alias(c: char) -> usize {
    let mut buf = [0u8; 4];
    let text: &str = c.encode_utf8(&mut buf);
    text.len()
}
""")
            port = root / "port"
            result = subprocess.run([*CLI, source, port, "--verify"], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_symbols"], ["root"])
            self.assertEqual(report["verified_samples"], 32)
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["root"]["todo"])
            self.assertEqual(items["field_buffer"]["todo"], "encode_utf8 buffer writeback")
            self.assertEqual(items["reference_buffer"]["todo"], "encode_utf8 buffer writeback")
            self.assertEqual(items["block_reference"]["todo"], "encode_utf8 buffer temporary")
            self.assertEqual(items["choose_reference"]["todo"], "encode_utf8 buffer temporary")
            self.assertEqual(items["mutable_alias"]["todo"], "local mutable reference alias")
            self.assertIsNone(items["shared_alias"]["todo"])

            (port / "encode_test.blood").write_text("""namespace baport
test "char encode utf8" {
    assert root(0) == 12116
    assert root(4) == 34588
    assert root(7) == 11985
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "encode_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1", runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)

            (port / "panic_test.blood").write_text("""namespace baport
test "encode utf8 short buffer panics" {
    let _ = small2(2048u32)
}
""")
            panic = subprocess.run(
                ["blood", "--db", str(root / "panic-db"), "test", "--engine", "native", "panic_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertNotEqual(panic.returncode, 0, panic.stdout + panic.stderr)
            self.assertIn("failed=1", panic.stdout + panic.stderr)
            self.assertIn("assertion_failed", panic.stdout + panic.stderr)


if __name__ == "__main__":
    unittest.main()
