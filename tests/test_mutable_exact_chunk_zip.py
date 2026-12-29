"""Differential tests for zipping dynamic mutable exact chunks."""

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
pub fn copy_rows(dst: &mut [u8], dst_stride: usize, src: &[u8], src_stride: usize, start: usize, amount: usize) {
    for (target, source) in dst[start..].chunks_exact_mut(dst_stride).zip(src.chunks_exact(src_stride)) {
        target[..amount].copy_from_slice(&source[..amount]);
    }
}

pub fn copy_rows_caller(dst: &mut [u8], src: &[u8]) {
    copy_rows(dst, 4, src, 2, 1, 2);
}

pub fn indexed(dst: &mut [u8], src: &[u8], width: usize) {
    for (source, target) in src.chunks_exact(width).zip(dst.chunks_exact_mut(width)) {
        target[0] = source[0];
        if width > 1 {
            target[width - 1] = source[width - 1];
        }
    }
}

pub fn take_copy(dst: &mut [u8], src: &[u8], width: usize, limit: usize) {
    for (target, source) in dst.chunks_exact_mut(width).zip(src.chunks_exact(width)).take(limit) {
        target.copy_from_slice(source);
    }
}

fn mark(log: &mut [u32], at: usize, value: u32) -> usize {
    log[0] = log[0] * 10 + at as u32 + 1;
    log[1] = log[1] * 10 + value;
    log[2] += 1;
    value as usize
}

pub fn swap_rows(buf: &mut [u8], stride: usize, mid: usize, log: &mut [u32]) {
    for row in buf.chunks_exact_mut(stride) {
        let (left, right) = row.split_at_mut(mid);
        for (a, b) in left.chunks_exact_mut(mark(log, 0, 3))
            .zip(right.chunks_exact_mut(mark(log, 1, 2)).rev())
        {
            for (x, y) in a.iter_mut().zip(b.iter_mut()) {
                std::mem::swap(x, y);
            }
        }
    }
}

pub fn swap_forward(buf: &mut [u8], mid: usize) {
    let (left, right) = buf.split_at_mut(mid);
    for (a, b) in left.chunks_exact_mut(2).zip(right.chunks_exact_mut(2)) {
        for (x, y) in a.iter_mut().zip(b.iter_mut()) {
            std::mem::swap(y, x);
        }
    }
}

pub fn order_left(dst: &mut [u8], src: &[u8], log: &mut [u32]) {
    for (target, source) in dst
        .chunks_exact_mut(mark(log, 0, 3))
        .zip(src[..mark(log, 1, 6)].chunks_exact(mark(log, 2, 3)))
    {
        target.copy_from_slice(source);
    }
}

pub fn order_right(dst: &mut [u8], src: &[u8], log: &mut [u32]) {
    for (source, target) in src[..mark(log, 0, 6)]
        .chunks_exact(mark(log, 1, 3))
        .zip(dst.chunks_exact_mut(mark(log, 2, 3)))
    {
        target.copy_from_slice(source);
    }
}
'''

NEGATIVE = r'''
pub fn partial_chunks(dst: &mut [u8], src: &[u8], width: usize) {
    for (target, source) in dst.chunks_mut(width).zip(src.chunks(width)) {
        target.copy_from_slice(source);
    }
}
pub fn strings(dst: &mut [String], src: &[String], width: usize) {
    for (target, source) in dst.chunks_exact_mut(width).zip(src.chunks_exact(width)) {
        target[0] = source[0].clone();
    }
}
'''

ORACLE = r'''
fn main() {
    let mut dst = [90u8; 12];
    let src = [1u8, 2, 3, 4, 5];
    copy_rows(&mut dst, 4, &src, 2, 1, 2);
    println!("copy={:?}", dst);

    let mut caller = [90u8; 12];
    copy_rows_caller(&mut caller, &src);
    println!("caller={:?}", caller);

    let mut indexed_dst = [0u8; 8];
    let indexed_src = [1u8, 2, 3, 4, 5, 6, 7];
    indexed(&mut indexed_dst, &indexed_src, 3);
    println!("indexed={:?}", indexed_dst);

    let mut take_dst = [0u8; 9];
    let take_src = [1u8, 2, 3, 4, 5, 6];
    take_copy(&mut take_dst, &take_src, 3, 1);
    println!("take={:?}", take_dst);

    let mut left_dst = [0u8; 9];
    let order_src = [1u8, 2, 3, 4, 5, 6, 7, 8, 9];
    let mut left_log = [0u32; 3];
    order_left(&mut left_dst, &order_src, &mut left_log);
    println!("left={:?}", left_dst);
    println!("leftlog={:?}", left_log);

    let mut right_dst = [0u8; 9];
    let mut right_log = [0u32; 3];
    order_right(&mut right_dst, &order_src, &mut right_log);
    println!("right={:?}", right_dst);
    println!("rightlog={:?}", right_log);

    let mut pixels = [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21];
    let mut log = [0u32; 3];
    swap_rows(&mut pixels, 10, 3, &mut log);
    println!("reversed={:?}", pixels);
    println!("widths={:?}", log);
    swap_forward(&mut pixels, 13);
    println!("forward={:?}", pixels);
}
'''


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


def blood_array(value, suffix):
    inner = value.strip("[]")
    if not inner:
        return "[]"
    return "[" + ", ".join(part.strip() + suffix for part in inner.split(",")) + "]"


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class MutableExactChunkZip(unittest.TestCase):
    def translate(self, root, source, name):
        fixture = root / f"{name}.rs"
        fixture.write_text(source)
        port = root / f"port-{name}"
        result = subprocess.run([*CLI, fixture, port], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return port, json.loads((port / "translation.json").read_text())

    def test_zipped_exact_chunks_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, report = self.translate(root, PROBE, "probe")
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "copy_rows",
                "copy_rows_caller",
                "indexed",
                "take_copy",
                "order_left",
                "order_right",
                "swap_rows",
                "swap_forward",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))

            oracle_src = root / "oracle.rs"
            oracle_src.write_text(PROBE + ORACLE)
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", oracle_src, "-o", root / "oracle"],
                capture_output=True, text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            oracle_run = subprocess.run([root / "oracle"], capture_output=True, text=True)
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            rows = dict(
                line.split("=", 1)
                for line in oracle_run.stdout.splitlines()
            )
            u8 = lambda key: blood_array(rows[key], "u8")
            u32 = lambda key: blood_array(rows[key], "u32")

            (port / "chunk_zip_test.blood").write_text(f'''namespace baport

test "mutable exact chunk zip" {{
    let copy_dst = [90u8, 90u8, 90u8, 90u8, 90u8, 90u8, 90u8, 90u8, 90u8, 90u8, 90u8, 90u8]
    copy_rows(mut copy_dst, 4u64, [1u8, 2u8, 3u8, 4u8, 5u8], 2u64, 1u64, 2u64)
    assert copy_dst == {u8("copy")}
    let caller_dst = [90u8, 90u8, 90u8, 90u8, 90u8, 90u8, 90u8, 90u8, 90u8, 90u8, 90u8, 90u8]
    copy_rows_caller(mut caller_dst, [1u8, 2u8, 3u8, 4u8, 5u8])
    assert caller_dst == {u8("caller")}
    let indexed_dst = [0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8]
    indexed(mut indexed_dst, [1u8, 2u8, 3u8, 4u8, 5u8, 6u8, 7u8], 3u64)
    assert indexed_dst == {u8("indexed")}
    let take_dst = [0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8]
    take_copy(mut take_dst, [1u8, 2u8, 3u8, 4u8, 5u8, 6u8], 3u64, 1u64)
    assert take_dst == {u8("take")}
    let left_dst = [0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8]
    let left_log = [0u32, 0u32, 0u32]
    order_left(mut left_dst, [1u8, 2u8, 3u8, 4u8, 5u8, 6u8, 7u8, 8u8, 9u8], mut left_log)
    assert left_dst == {u8("left")}
    assert left_log == {u32("leftlog")}
    let right_dst = [0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8]
    let right_log = [0u32, 0u32, 0u32]
    order_right(mut right_dst, [1u8, 2u8, 3u8, 4u8, 5u8, 6u8, 7u8, 8u8, 9u8], mut right_log)
    assert right_dst == {u8("right")}
    assert right_log == {u32("rightlog")}
    let pixels = [{", ".join(f"{i}u8" for i in range(1, 22))}]
    let widths = [0u32, 0u32, 0u32]
    swap_rows(mut pixels, 10u64, 3u64, mut widths)
    assert pixels == {u8("reversed")}
    assert widths == {u32("widths")}
    swap_forward(mut pixels, 13u64)
    assert pixels == {u8("forward")}
}}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "native-db"), "test", "--engine", "native", "chunk_zip_test.blood"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-3000:])
            self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)

    def test_non_exact_or_non_scalar_chunks_stay_conservative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            _, report = self.translate(root, NEGATIVE, "negative")
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNotNone(items["partial_chunks"]["todo"])
            self.assertIsNotNone(items["strings"]["todo"])


if __name__ == "__main__":
    unittest.main()
