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

SOURCE = r'''
pub fn sha_like(state: &[u64; 2], out_bytes: usize) -> [u8; 8] {
    let mut out = [0u8; 8];
    let mut cursor = 0usize;
    'outer: for word in state {
        for byte in word.to_be_bytes() {
            if cursor == out_bytes {
                break 'outer;
            }
            out[cursor] = byte;
            cursor += 1;
        }
    }
    out
}

pub fn chunked(data: &[u8]) -> u64 {
    let mut total = 0u64;
    for chunk in data.as_chunks::<128>().0 {
        total += chunk[0] as u64;
        total += 2 * chunk[127] as u64;
    }
    total
}

pub fn chunk_effect(count: &mut u64, data: &[u8]) -> (u64, u64) {
    let mut total = 0u64;
    for chunk in { *count += 1; data }.as_chunks::<128>().0 {
        total += chunk[0] as u64;
    }
    (total, *count)
}
'''

ORACLE_MAIN = r'''
fn bytes(data: &[u8]) -> String {
    data.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",")
}
fn main() {
    let states = [
        [0u64, 0],
        [0x0102030405060708, 0x090a0b0c0d0e0f10],
        [u64::MAX, 1],
    ];
    for (si, state) in states.iter().enumerate() {
        for out_bytes in 0usize..=8 {
            println!("sha {si} {out_bytes} {}", bytes(&sha_like(state, out_bytes)));
        }
    }
    for len in [0usize, 1, 127, 128, 129, 255, 256, 300] {
        let data: Vec<u8> = (0..len).map(|x| ((x * 37 + 11) % 251) as u8).collect();
        println!("chunks {len} {}", chunked(&data));
        let mut count = 5u64;
        let got = chunk_effect(&mut count, &data);
        println!("effect {len} {} {}", got.0, got.1);
    }
}
'''

NEGATIVE_SOURCE = r'''
pub fn nested_bad(state: &[u64; 2]) -> u64 {
    let mut n = 0u64;
    'outer: for word in state {
        for byte in word.to_be_bytes() {
            for x in 0..1 {
                if byte == 0 && x == 0 { break 'outer; }
            }
            n += 1;
        }
    }
    n
}

pub fn trailing_bad(state: &[u64; 2]) -> u64 {
    let mut n = 0u64;
    'outer: for word in state {
        for byte in word.to_be_bytes() {
            if byte == 0 { break 'outer; }
            n += 1;
        }
        n += 100;
    }
    n
}

pub fn wide_chars(data: &[char]) -> u64 {
    let mut total = 0u64;
    for chunk in data.as_chunks::<128>().0 {
        total += chunk[0] as u64;
    }
    total
}
'''


def blood_bytes(text):
    if not text.strip():
        return "[]"
    return "[" + ",".join(f"{part}u8" for part in text.strip().split(",")) + "]"


def blood_input(len_):
    return "[" + ",".join(f"{((x * 37 + 11) % 251)}u8" for x in range(len_)) + "]"


def installed():
    return shutil.which("rustup") and shutil.which("blood") and shutil.which("cargo") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class LabeledForAsChunks(unittest.TestCase):
    def test_labeled_break_and_wide_chunks_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(SOURCE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertEqual(len(rows), 43)

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            for item in report["functions"]:
                self.assertIsNone(item["todo"], item["rust"])

            states = [
                [0, 0],
                [0x0102030405060708, 0x090A0B0C0D0E0F10],
                [2**64 - 1, 1],
            ]
            state_literals = ["[" + ",".join(f"{v}u64" for v in state) + "]" for state in states]
            lines = ["namespace baport", "", 'test "labeled break and wide chunks" {']
            for row in rows:
                parts = row.split()
                if parts[0] == "sha":
                    si, out_bytes = int(parts[1]), int(parts[2])
                    lines.append(
                        f"    assert sha_like({state_literals[si]}, {out_bytes}u64) == {blood_bytes(parts[3])}"
                    )
                elif parts[0] == "chunks":
                    length = int(parts[1])
                    lines.append(f"    assert chunked({blood_input(length)}) == {parts[2]}u64")
                elif parts[0] == "effect":
                    length = int(parts[1])
                    lines.append(f"    let count{length} = 5u64")
                    lines.append(f"    let effect{length} = chunk_effect(mut count{length}, {blood_input(length)})")
                    lines.append(f"    assert effect{length}.0 == {parts[2]}u64")
                    lines.append(f"    assert effect{length}.1 == {parts[3]}u64")
                    lines.append(f"    assert count{length} == {parts[3]}u64")
            lines.append("}")
            (port / "labeled_chunks_test.blood").write_text("\n".join(lines) + "\n")

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "labeled_chunks_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)

    def test_non_tail_or_deeper_labeled_breaks_stay_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "negative.rs"
            source.write_text(NEGATIVE_SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(items["nested_bad"]["todo"], "labeled for loop")
            self.assertEqual(items["trailing_bad"]["todo"], "labeled for loop")
            self.assertIsNotNone(items["wide_chars"]["todo"])
