"""Cargo counterproofs for nested-frame input aliasing: the aliased slot must
observe the exact value at the move point. A local written inside a loop and
consumed inline, a projection-written local, and the positive parameter
control are compared bitwise against the cargo oracle; whatever translation
emits must pass blood check and produce identical results, anything else must
be an honest TODO rather than an invalid or wrong-value emission.
"""
import os
import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent

LIB = '''
use itertools::Itertools;

pub fn inv_inline_loop(len: u32) -> i64 {
    let mut acc = 0i64;
    for i in 0..len {
        let v = vec![(i as u64) * 3 + 1, 7, 103];
        let r = match v.into_iter().position_minmax_by_key(|x| x % 100) {
            itertools::MinMaxResult::NoElements => -1,
            itertools::MinMaxResult::OneElement(x) => 1000 + x as i64,
            itertools::MinMaxResult::MinMax(a, b) => (a * 1000 + b) as i64,
        };
        acc += r;
    }
    acc
}

pub fn inv_param(v: Vec<u64>) -> i64 {
    match v.into_iter().position_minmax_by_key(|x| x % 100) {
        itertools::MinMaxResult::NoElements => -1,
        itertools::MinMaxResult::OneElement(x) => 1000 + x as i64,
        itertools::MinMaxResult::MinMax(a, b) => (a * 1000 + b) as i64,
    }
}

pub fn inv_param_len(len: u32) -> i64 {
    let mut v = Vec::new();
    let mut x = 7u64;
    for _ in 0..len {
        x = (x * 31 + 17) % 997;
        v.push(x);
    }
    inv_param(v)
}

pub fn inv_projected_inline(len: u32) -> i64 {
    let mut pair = (vec![0u64], 0u64);
    pair.1 = len as u64;
    pair.0 = vec![len as u64, 3, 99];
    match pair.0.into_iter().position_minmax_by_key(|x| x % 100) {
        itertools::MinMaxResult::NoElements => -1,
        itertools::MinMaxResult::OneElement(x) => 1000 + x as i64,
        itertools::MinMaxResult::MinMax(a, b) => (a * 1000 + b) as i64,
    }
}
'''

ORACLE_BIN = '''
fn main() {
    for len in [0u32, 1, 2, 3, 5] {
        println!("ilp {} {}", len, fusetest::inv_inline_loop(len));
        println!("ipl {} {}", len, fusetest::inv_param_len(len));
        println!("ipj {} {}", len, fusetest::inv_projected_inline(len));
    }
}
'''


def blood_binary():
    blood = shutil.which("blood") or "/home/ubuntu/.local/ba-tools-023/blood"
    if not pathlib.Path(blood).exists():
        raise unittest.SkipTest("blood toolchain unavailable")
    return blood


class InvariantAliasSoundnessTest(unittest.TestCase):
    def test_loop_and_projection_counterproofs(self):
        blood = blood_binary()
        holder = tempfile.TemporaryDirectory(prefix="ba-inv-")
        self.addCleanup(holder.cleanup)
        work = pathlib.Path(holder.name) / "crate"
        (work / "src" / "bin").mkdir(parents=True)
        checkout = None
        for candidate in (
            pathlib.Path(os.environ["BA_ITERTOOLS_CHECKOUT"]) if os.environ.get("BA_ITERTOOLS_CHECKOUT") else None,
            REPO.parent / "clones" / "itertools",
            pathlib.Path.home() / "repos" / "clones" / "itertools",
        ):
            if candidate is not None and (candidate / "Cargo.toml").is_file():
                checkout = candidate
                break
        if checkout is None:
            self.fail("pinned itertools checkout missing")
        itcopy = pathlib.Path(holder.name) / "itertools"
        shutil.copytree(checkout, itcopy, ignore=shutil.ignore_patterns("target"))
        (work / "Cargo.toml").write_text(
            '[package]\nname = "fusetest"\nversion = "0.1.0"\nedition = "2021"\n\n'
            '[dependencies]\nitertools = { path = "../itertools" }\n\n[workspace]\n'
        )
        (work / "src" / "lib.rs").write_text(LIB)
        (work / "src" / "bin" / "oracle.rs").write_text(ORACLE_BIN)
        oracle_run = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "cargo", "run", "--quiet", "--bin", "oracle"],
            cwd=work, capture_output=True, text=True,
        )
        if oracle_run.returncode != 0:
            raise AssertionError(f"oracle build failed: {oracle_run.stderr[-400:]}")
        oracle = {}
        for line in oracle_run.stdout.strip().splitlines():
            prefix, length, value = line.split()
            oracle[(prefix, int(length))] = int(value)
        self.assertEqual(len(oracle), 15)
        # Non-vacuity: the loop accumulator must actually accumulate distinct
        # per-iteration results, so length two differs from length one.
        self.assertNotEqual(oracle[("ilp", 1)], oracle[("ilp", 2)])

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

        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            [blood, "--db", str(target / "checkdb"), "check", "port.blood"],
            cwd=target, env=env, capture_output=True, text=True,
        )
        self.assertEqual(check.returncode, 0, check.stderr[-400:] + check.stdout[-400:])

        # Whatever rows emitted must be bitwise-identical to the oracle; rows
        # that cannot be emitted soundly are honest TODOs and are simply not
        # exercised. The loop-written and projection-written locals currently
        # translate through the invariant-aware paths, so they are exercised.
        tests = []
        exercised = 0
        names = {"ilp": "inv_inline_loop", "ipl": "inv_param_len", "ipj": "inv_projected_inline"}
        for (prefix, length), value in sorted(oracle.items()):
            fn = names[prefix]
            if f"TODO {fn}" in port:
                continue
            expr = "(0 - 1)" if value == -1 else str(value)
            tests.append(f'test "{prefix} {length}" {{\n    assert {fn}({length}) == {expr}\n}}')
            exercised += 1
        self.assertEqual(exercised, 15, "expected all three counterproof paths to translate")
        with open(target / "port.blood", "a") as handle:
            handle.write("\n" + "\n".join(tests) + "\n")
        native = subprocess.run(
            [blood, "--db", str(target / "testdb"), "test", "--engine", "native", "port.blood"],
            cwd=target, env=env, capture_output=True, text=True,
        )
        self.assertEqual(native.returncode, 0, native.stderr[-500:] + native.stdout[-500:])
        summary = native.stdout.strip().splitlines()[-1]
        picked = int(re.search(r"picked=(\d+)", summary).group(1))
        passed = int(re.search(r"passed=(\d+)", summary).group(1))
        failed = int(re.search(r"failed=(\d+)", summary).group(1))
        self.assertEqual((picked, passed, failed), (15, 15, 0), summary)


if __name__ == "__main__":
    unittest.main()
