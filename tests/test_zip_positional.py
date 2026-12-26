import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]

PROBE = r'''
pub fn skipped(input: &[u8], dst: &mut [u8]) {
    for (part, d) in input
        .chunks_exact(2)
        .filter(|c| c[0] != 0)
        .zip(dst.iter_mut())
    {
        *d = part[1];
    }
}

pub fn skipped_inverted(input: &[u8], dst: &mut [u8]) {
    for (d, part) in dst
        .iter_mut()
        .zip(input.chunks_exact(2).filter(|c| c[0] != 0))
    {
        *d = part[1];
    }
}

pub fn plain(input: &[u8], dst: &mut [u8]) {
    for (part, d) in input.chunks_exact(2).zip(dst.iter_mut()) {
        *d = part[1];
    }
}

pub fn plain_inverted(input: &[u8], dst: &mut [u8]) {
    for (d, part) in dst.iter_mut().zip(input.chunks_exact(2)) {
        *d = part[1];
    }
}

pub fn skip_positions(input: &[u8], dst: &mut [u8]) {
    for (part, d) in input.chunks_exact(2).skip(1).zip(dst.iter_mut()) {
        *d = part[1];
    }
}

pub fn take_positions(input: &[u8], dst: &mut [u8]) {
    for (part, d) in input.chunks_exact(2).take(2).zip(dst.iter_mut()) {
        *d = part[1];
    }
}

pub fn rev_positions(input: &[u8], dst: &mut [u8]) {
    for (part, d) in input.chunks_exact(2).rev().zip(dst.iter_mut()) {
        *d = part[1];
    }
}

pub fn zip_take_positions(input: &[u8], dst: &mut [u8]) {
    for (part, d) in input.chunks_exact(2).zip(dst.iter_mut()).take(2) {
        *d = part[1];
    }
}

pub fn copy_generic<T: Copy>(input: &[T], dst: &mut [T]) {
    for (value, d) in input.iter().zip(dst.iter_mut()) {
        *d = *value;
    }
}
'''

NEGATIVE_PROBE = r'''
pub fn map_may_panic(input: &[u8], dst: &mut [u8]) {
    for (value, d) in input
        .iter()
        .map(|x| if *x == 8 { panic!("bad") } else { *x })
        .zip(dst.iter_mut())
    {
        *d = value;
    }
}

pub fn map_effect(input: &[u8], dst: &mut [u8], sink: &mut u8) {
    for (value, d) in input
        .iter()
        .map(|x| {
            *sink = sink.wrapping_add(1);
            *x
        })
        .zip(dst.iter_mut())
    {
        *d = value;
    }
}
'''


def installed():
    return shutil.which("cargo") and shutil.which("blood")


@unittest.skipUnless(installed(), "requires cargo and Blood")
class ZipPositional(unittest.TestCase):
    def test_positional_zip_matches_rust_and_filtered_zip_is_conservative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "probe.rs"
            probe.write_text(PROBE)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                """[package]
name = "zip-positional-oracle"
version = "0.1.0"
edition = "2021"
"""
            )
            (oracle / "src/main.rs").write_text(
                '''include!("../../probe.rs");

fn show(name: &str, dst: &[u8]) {
    println!("{}={:?}", name, dst);
}

fn main() {
    let input = [0u8, 3, 1, 7, 2, 8];
    let mut dst = [9u8, 9];
    plain(&input, &mut dst);
    show("plain", &dst);
    let mut dst = [9u8, 9];
    plain_inverted(&input, &mut dst);
    show("plain_inverted", &dst);
    let mut dst = [9u8, 9];
    skip_positions(&input, &mut dst);
    show("skip", &dst);
    let mut dst = [9u8, 9];
    take_positions(&input, &mut dst);
    show("take", &dst);
    let mut dst = [9u8, 9];
    rev_positions(&input, &mut dst);
    show("rev", &dst);
    let mut dst = [9u8, 9];
    zip_take_positions(&input, &mut dst);
    show("zip_take", &dst);
    let mut short = [9u8];
    plain(&input, &mut short);
    show("short", &short);
    let mut copied = [9u8, 9];
    copy_generic::<u8>(&[1, 2, 3], &mut copied);
    show("copy", &copied);
}
'''
            )
            run = subprocess.run(
                ["cargo", "run", "--quiet"], cwd=oracle, capture_output=True, text=True
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            values = {}
            for line in run.stdout.splitlines():
                name, data = line.split("=", 1)
                values[name] = data.strip()
            self.assertEqual(values["plain"], "[3, 7]")
            self.assertEqual(values["plain_inverted"], "[3, 7]")
            self.assertEqual(values["skip"], "[7, 8]")
            self.assertEqual(values["take"], "[3, 7]")
            self.assertEqual(values["rev"], "[8, 7]")
            self.assertEqual(values["zip_take"], "[3, 7]")
            self.assertEqual(values["short"], "[3]")
            self.assertEqual(values["copy"], "[1, 2]")

            port = root / "port"
            result = subprocess.run([*CLI, probe, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["skipped"]["todo"], "zip iterable")
            self.assertEqual(items["skipped_inverted"]["todo"], "zip iterable")
            for name in [
                "plain",
                "plain_inverted",
                "skip_positions",
                "take_positions",
                "rev_positions",
                "zip_take_positions",
                "copy_generic",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))

            def blood_array(name):
                data = values[name]
                if data == "[]":
                    return "[]"
                return "[" + ", ".join(part.strip() + "u8" for part in data.strip("[]").split(",")) + "]"

            def call_test(fn, output, width=2):
                return (
                    f"    let dst = [9u8{', 9u8' * (width - 1)}]\n"
                    f"    {fn}([0u8, 3u8, 1u8, 7u8, 2u8, 8u8], mut dst)\n"
                    f"    assert dst == {blood_array(output)}"
                )

            cases = [
                call_test("plain", "plain"),
                call_test("plain_inverted", "plain_inverted"),
                call_test("skip_positions", "skip"),
                call_test("take_positions", "take"),
                call_test("rev_positions", "rev"),
                call_test("zip_take_positions", "zip_take"),
                call_test("plain", "short", 1),
                (
                    "    let copied = [9u8, 9u8]\n"
                    "    copy_generic<u8>([1u8, 2u8, 3u8], mut copied)\n"
                    f"    assert copied == {blood_array('copy')}"
                ),
            ]
            (port / "zip_positional_oracle.blood").write_text(
                """namespace baport

test "positional mutable zip matches rust" {
%s
}
"""
                % "\n".join(cases)
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "zip-check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "zip-test-db"), "test", "--engine", "native", "zip_positional_oracle.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)

    def test_effectful_or_panicking_map_zip_stays_conservative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "probe.rs"
            probe.write_text(NEGATIVE_PROBE)
            port = root / "port"
            result = subprocess.run([*CLI, probe, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["map_may_panic"]["todo"], "zip iterable")
            self.assertEqual(items["map_effect"]["todo"], "zip iterable")


if __name__ == "__main__":
    unittest.main()
