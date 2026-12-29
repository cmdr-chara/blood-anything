"""Gate counterproofs for affine moves inside machine dispatch loops: a
conditional rewrite of the consumed slot, an observable-Drop payload, and the
positive controls compare bitwise against the cargo oracle. Whatever emits
must pass blood check and be bitwise-identical; the rest must be honest TODOs.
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

pub fn gp_pos(len: u32) -> i64 {
    let mut v = Vec::new();
    let mut x = 7u64;
    for _ in 0..len {
        x = (x * 31 + 17) % 997;
        v.push(x);
    }
    match v.into_iter().position_minmax_by_key(|x| x % 100) {
        itertools::MinMaxResult::NoElements => -1,
        itertools::MinMaxResult::OneElement(i) => 1000 + i as i64,
        itertools::MinMaxResult::MinMax(a, b) => (a * 1000 + b) as i64,
    }
}

pub fn gp_conditional(len: u32) -> i64 {
    let mut acc = 0i64;
    let mut it = vec![1u64, 2, 3].into_iter();
    for i in 0..len {
        if i % 2 == 0 {
            it = vec![i as u64, 7, 103].into_iter();
        }
        let r = match it.by_ref().position_minmax_by_key(|x| x % 100) {
            itertools::MinMaxResult::NoElements => -1,
            itertools::MinMaxResult::OneElement(x) => 1000 + x as i64,
            itertools::MinMaxResult::MinMax(a, b) => (a * 1000 + b) as i64,
        };
        acc += r;
    }
    acc
}

pub fn gp_continue(len: u32) -> i64 {
    let mut acc = 0i64;
    for i in 0..len {
        if i % 3 == 0 {
            continue;
        }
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

pub fn gp_drop_payload(len: u32) -> i64 {
    let v: Vec<String> = (0..len).map(|i| format!("s{}", i % 7)).collect();
    match v.into_iter().position_minmax_by_key(|x| x.len() as u64) {
        itertools::MinMaxResult::NoElements => -1,
        itertools::MinMaxResult::OneElement(i) => 1000 + i as i64,
        itertools::MinMaxResult::MinMax(a, b) => (a * 1000 + b) as i64,
    }
}
'''

ORACLE_BIN = '''
fn main() {
    for len in [0u32, 1, 2, 3, 5] {
        println!("pos {} {}", len, fusetest::gp_pos(len));
        println!("cond {} {}", len, fusetest::gp_conditional(len));
        println!("cont {} {}", len, fusetest::gp_continue(len));
        println!("drop {} {}", len, fusetest::gp_drop_payload(len));
    }
}
'''


def blood_binary():
    blood = shutil.which("blood") or "/home/ubuntu/.local/ba-tools-023/blood"
    if not pathlib.Path(blood).exists():
        raise unittest.SkipTest("blood toolchain unavailable")
    return blood


class GateCounterproofsTest(unittest.TestCase):
    def test_conditional_drop_and_controls(self):
        blood = blood_binary()
        holder = tempfile.TemporaryDirectory(prefix="ba-gate-")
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
        self.assertEqual(len(oracle), 20)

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

        # The positive control must translate; conditional rewrite and
        # observable-Drop payloads must be honest TODOs, never invalid or
        # wrong-value emissions.
        self.assertNotIn("TODO gp_pos", port)
        self.assertIn("TODO gp_conditional", port)
        self.assertIn("TODO gp_drop_payload", port)

        # Whatever rows emitted must execute bitwise-identically to the oracle.
        harness = []
        names = {"pos": "gp_pos", "cont": "gp_continue"}
        for (prefix, length), value in sorted(oracle.items()):
            if prefix not in names:
                continue
            fn = names[prefix]
            harness.append(
                f'test "{fn}_{length}" {{ assert {fn}({length}u32) == {value} }}'
            )
        if harness:
            test_file = target / "port.blood"
            test_file.write_text(port + "\n" + "\n".join(harness) + "\n")
            run = subprocess.run(
                [blood, "--db", str(target / "testdb"), "test", "--engine", "native", "port.blood"],
                cwd=target, env=env, capture_output=True, text=True,
            )
            self.assertIn("failed=0", run.stdout + run.stderr)


if __name__ == "__main__":
    unittest.main()
