"""Self-contained native differential test for unique-blanket forwarding with
a non-Copy non-Clone iterator: direct generic call, specialization and
two-level callers, oracle computed by cargo at test time, native blood
execution on a fresh database per invocation.
"""
import os
import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent

LIB_RS = """
pub trait Tools: Iterator {
    fn total(mut self) -> u32
    where
        Self: Sized + Iterator<Item = u32>,
    {
        let mut s = 0u32;
        while let Some(v) = self.next() { s = s * 10 + v; }
        s
    }
}
impl<T: Iterator> Tools for T {}

pub struct NcIt { pub pos: u32, pub len: u32, pub tag: std::num::NonZeroU32 }
impl Iterator for NcIt {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.pos < self.len { self.pos += 1; Some(self.pos) } else { None }
    }
}

pub fn make(len: u32) -> NcIt {
    NcIt { pos: 0, len, tag: std::num::NonZeroU32::new(7).unwrap() }
}

pub fn total_generic<I: Tools<Item = u32>>(it: I) -> u32 { it.total() }

pub fn specialized(len: u32) -> u32 { total_generic(make(len)) }

pub fn drive(len: u32) -> u32 { specialized(len) }
"""

MAIN_RS = """
use coltest::*;

fn main() {
    for len in [0u32, 1, 3, 5] {
        println!("{} {}", len, drive(len));
    }
}
"""


class BlanketForwardingNativeTest(unittest.TestCase):
    def test_non_copy_iterator_forwarding_native_differential(self):
        cargo = shutil.which("cargo")
        if cargo is None:
            self.fail("cargo toolchain unavailable")
        blood = shutil.which("blood") or "/home/ubuntu/.local/ba-tools-023/blood"
        if blood is None:
            self.fail("blood toolchain unavailable")
        toolchain = "nightly-2026-10-01"
        toolchain_file = REPO / "rust-toolchain.toml"
        if toolchain_file.exists():
            for line in toolchain_file.read_text().splitlines():
                if line.strip().startswith("channel"):
                    toolchain = line.split("=")[1].strip().strip('"')
                    break
        holder = tempfile.TemporaryDirectory(prefix="ba-ncnative-")
        self.addCleanup(holder.cleanup)
        scratch = pathlib.Path(holder.name)
        (scratch / "src").mkdir()
        (scratch / "Cargo.toml").write_text(
            "[package]\nname = \"coltest\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"
        )
        (scratch / "src" / "lib.rs").write_text(LIB_RS)
        (scratch / "src" / "main.rs").write_text(MAIN_RS)
        # cargo is the oracle: build and run the Rust binary at test time.
        run = subprocess.run(
            ["rustup", "run", toolchain, "cargo", "run", "--quiet"],
            cwd=scratch, capture_output=True, text=True,
        )
        if run.returncode != 0:
            raise AssertionError(f"oracle build failed: {run.stderr[-400:]}")
        oracle = dict()
        for line in run.stdout.strip().splitlines():
            length, value = line.split()
            oracle[int(length)] = int(value)
        self.assertEqual(len(oracle), 4)

        target = scratch / "out"
        result = subprocess.run(
            ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"),
             "translate", "--rustc", str(scratch / "Cargo.toml"), str(target)],
            cwd=REPO, capture_output=True, text=True,
        )
        if result.returncode != 0:
            raise AssertionError(f"translation failed: {result.stderr[-400:]}")
        port = (target / "port.blood").read_text()

        # The forwarding witness impl for the non-Copy implementor exists and
        # every level translated: direct generic body, specialization, the
        # two-level caller chain.
        self.assertIn("impl BaTrait_Tools for NcIt {", port)
        self.assertIn("fn total(move arg0: Self) -> u32 { total__NcIt(arg0) }", port)
        self.assertNotIn("TODO", "\n".join(
            line for line in port.splitlines()
            if "total_generic" in line or "specialized" in line or "drive" in line
        ))
        self.assertIn("pub fn total_generic<I: BaTrait_Tools>(move it: I) -> u32 {", port)

        # Differential assertions: call the generic body directly as well as
        # the specialized and two-level driver, with cargo-computed values.
        tests = []
        for length, value in sorted(oracle.items()):
            tests.append(
                f'test "drive {length}" {{\n    assert drive({length}) == {value}\n}}\n'
                f'test "specialized {length}" {{\n    assert specialized({length}) == {value}\n}}\n'
                f'test "generic direct {length}" {{\n    assert total_generic(move make({length})) == {value}\n}}\n'
                f'test "instance direct {length}" {{\n    assert total__NcIt(move make({length})) == {value}\n}}\n'
            )
        with open(target / "port.blood", "a") as handle:
            handle.write("\n" + "\n".join(tests))

        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            [blood, "--db", str(target / "checkdb"), "check", "port.blood"],
            cwd=target, env=env, capture_output=True, text=True,
        )
        self.assertEqual(check.returncode, 0, check.stderr[-600:] + check.stdout[-600:])
        native = subprocess.run(
            [blood, "--db", str(target / "testdb"), "test", "--engine", "native", "port.blood"],
            cwd=target, env=env, capture_output=True, text=True,
        )
        self.assertEqual(native.returncode, 0, native.stderr[-600:] + native.stdout[-600:])
        summary = native.stdout.strip().splitlines()[-1]
        picked = int(re.search(r"picked=(\d+)", summary).group(1))
        executed = int(re.search(r"executed=(\d+)", summary).group(1))
        passed = int(re.search(r"passed=(\d+)", summary).group(1))
        failed = int(re.search(r"failed=(\d+)", summary).group(1))
        listed = int(re.search(r"listed=(\d+)", summary).group(1))
        skipped = int(re.search(r"skipped=(\d+)", summary).group(1)) if "skipped=" in summary else 0
        refused = int(re.search(r"refused=(\d+)", summary).group(1)) if "refused=" in summary else 0
        self.assertEqual((listed, picked, executed, passed, failed, skipped, refused), (0, 16, 16, 16, 0, 0, 0), summary)


if __name__ == "__main__":
    unittest.main()
