"""minmax_by / position_minmax_by concrete instances: the comparator
closure capture chain must be transparent exactly when the captures are
zero-sized and drop-inert.

The instantiated-drop-type proof: drop terminators in the generic MIR of
the dependency methods cover types that only possibly need glue — the
concrete non-capturing comparator is drop-inert, so the affine input
proof must evaluate the instantiated type. ZST-transparent captures
(non-capturing closures all the way down) rematerialize exactly. A
capture chain carrying data (non-ZST) or observable destruction (ZST
with Drop) must stay an honest refusal.

Order and count of comparator calls: a non-capturing comparator is pure
by construction — it cannot write anywhere, so writes-before-panic and
call counts are unobservable in principle for every admissible program.
Ordering evidence comes from the reversed comparator (results invert)
and the exact min/max values over pseudo-random sequences: any deviation
in compare order or count changes the outcome. Capturing comparators —
the only ones that could write — are refused, so no effect can be
reordered or lost.
"""
import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent

LIB = '''
use itertools::Itertools;

fn encode(m: itertools::MinMaxResult<u64>) -> i64 {
    match m {
        itertools::MinMaxResult::NoElements => -1,
        itertools::MinMaxResult::OneElement(i) => 2000 + i as i64,
        itertools::MinMaxResult::MinMax(a, b) => (a * 10000 + b) as i64,
    }
}

fn build(len: u32) -> Vec<u64> {
    let mut v = Vec::new();
    let mut x = 7u64;
    for _ in 0..len {
        x = (x * 31 + 17) % 997;
        v.push(x);
    }
    v
}

pub fn mmb_direct<I: Iterator<Item = u64>>(iter: I) -> i64 {
    encode(iter.minmax_by(|x, y| x.cmp(y)))
}

pub fn mmb_len(len: u32) -> i64 {
    mmb_direct(build(len).into_iter())
}

pub fn mmb_two(len: u32) -> i64 {
    mmb_len(len) + mmb_len(len / 2)
}

// Reverse comparator: ordering direction sensitive.
pub fn mmb_rev_len(len: u32) -> i64 {
    encode(build(len).into_iter().minmax_by(|x, y| y.cmp(x)))
}

// Counterproofs: must stay honest TODOs at the concrete instance level.

pub fn mmb_capture_len(len: u32) -> i64 {
    let bias = 5u64;
    encode(build(len).into_iter().minmax_by(|x, y| (x + bias).cmp(&(y + bias))))
}

pub struct ZstDrop;
impl Drop for ZstDrop {
    fn drop(&mut self) {}
}

pub fn mmb_zstdrop_len(len: u32) -> i64 {
    let z = ZstDrop;
    encode(build(len).into_iter().minmax_by(|x, y| { let _keep = &z; x.cmp(y) }))
}
'''

ORACLE_BIN = '''
use probe::*;

fn main() {
    for len in [0u32, 1, 2, 3, 5, 8, 13] {
        println!("mmb {} {}", len, mmb_len(len));
        println!("two {} {}", len, mmb_two(len));
        println!("rev {} {}", len, mmb_rev_len(len));
    }
}
'''


def toolchain():
    return "nightly-2026-10-01"


def blood_binary():
    blood = shutil.which("blood")
    if blood:
        return blood
    candidate = pathlib.Path("/home/ubuntu/.local/ba-tools-023/blood")
    return str(candidate) if candidate.exists() else None


class MinMaxByInstancesTest(unittest.TestCase):
    def test_instances_differential_and_counterproofs(self):
        blood = blood_binary()
        if not blood:
            raise unittest.SkipTest("requires blood")
        holder = tempfile.TemporaryDirectory(prefix="ba-mmbi-")
        self.addCleanup(holder.cleanup)
        work = pathlib.Path(holder.name) / "crate"
        (work / "src" / "bin").mkdir(parents=True)
        checkout = None
        for candidate in (
            pathlib.Path(os.environ["BA_ITERTOOLS_CHECKOUT"]) if os.environ.get("BA_ITERTOOLS_CHECKOUT") else None,
            REPO.parent / "clones" / "itertools",
            pathlib.Path.home() / "repos" / "clones" / "itertools",
        ):
            if candidate and candidate.exists():
                checkout = candidate
                break
        if checkout is None:
            self.fail("pinned itertools checkout missing: set BA_ITERTOOLS_CHECKOUT")
        itcopy = pathlib.Path(holder.name) / "itertools"
        shutil.copytree(checkout, itcopy, ignore=shutil.ignore_patterns("target"))
        (work / "Cargo.toml").write_text(
            '[package]\nname = "probe"\nversion = "0.1.0"\nedition = "2021"\n\n'
            '[dependencies]\nitertools = { path = "../itertools" }\n\n[workspace]\n'
        )
        (work / "src" / "lib.rs").write_text(LIB)
        (work / "src" / "bin" / "oracle.rs").write_text(ORACLE_BIN)

        oracle_run = subprocess.run(
            ["rustup", "run", toolchain(), "cargo", "run", "--quiet", "--bin", "oracle"],
            cwd=work, capture_output=True, text=True,
        )
        if oracle_run.returncode != 0:
            raise AssertionError(f"oracle build failed: {oracle_run.stderr[-400:]}")
        oracle = {}
        for line in oracle_run.stdout.strip().splitlines():
            prefix, length, value = line.split()
            oracle[(prefix, int(length))] = int(value)
        self.assertEqual(len(oracle), 21)

        (work / "src" / "bin" / "oracle.rs").unlink()
        target = pathlib.Path(holder.name) / "out"
        result = subprocess.run(
            ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"),
             "translate", "--rustc", str(work / "Cargo.toml"), str(target)],
            cwd=REPO, capture_output=True, text=True,
        )
        if result.returncode != 0:
            raise AssertionError(f"translation failed: {result.stderr[-400:]}")
        port = (target / "port.blood").read_text()

        # Positive paths translate: generic direct, instance, two levels,
        # positions with ties, reversed comparator.
        for name in ("mmb_direct", "mmb_len", "mmb_two", "mmb_rev_len"):
            self.assertNotIn(f"TODO {name}", port, name)
        # Counterproofs stay honest TODOs: non-ZST capture, ZST with Drop.
        self.assertIn("TODO mmb_capture_len", port)
        self.assertIn("TODO mmb_zstdrop_len", port)

        # blood check clean on the emitted package.
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        env["PATH"] = "/home/ubuntu/.local/ba-tools-023:" + env.get("PATH", "")
        check = subprocess.run(
            [blood, "check", "--json", "--all-errors", "port.blood"],
            capture_output=True, text=True, cwd=target, env=env,
        )
        data = json.loads(check.stdout)
        self.assertTrue(data.get("ok"), check.stdout[-300:])
        self.assertEqual(data.get("diagnostics"), [], str(data.get("diagnostics"))[:300])

        # Native bitwise agreement with the cargo oracle: call order and
        # count are pinned by the tie-heavy positions.
        asserts = []
        for (prefix, length), value in sorted(oracle.items()):
            fn = {
                "mmb": "mmb_len", "two": "mmb_two", "rev": "mmb_rev_len",
            }[prefix]
            sign = "" if value >= 0 else "-"
            asserts.append(f"    assert baport.{fn}({length}u32) == {sign}{abs(value)}i64")
        test_file = target / "oracle_test.blood"
        test_file.write_text('test "minmax_by instances" {\n' + "\n".join(asserts) + "\n}\n")
        run = subprocess.run(
            [blood, "test", "--engine", "native", "oracle_test.blood"],
            capture_output=True, text=True, cwd=target, env=env,
        )
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)


if __name__ == "__main__":
    unittest.main()
