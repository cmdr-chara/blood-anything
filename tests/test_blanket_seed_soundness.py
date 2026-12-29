"""Blanket seeding soundness counterproofs: the monomorphic instance seed
must respect the impl rustc actually resolves. A custom Iterator newtype
covered by the itertools blanket resolves through the blanket and the
fused consumption agrees bitwise with the cargo oracle; associated types
through adapter chains agree as well. Payloads with Drop and closures
writing through mutable captures before a panic refuse soundly and stay
honest TODOs rather than dropping effects or misordering destruction.
"""
import os
import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent

LIB = open(os.path.join(os.path.dirname(__file__), "blanket_seed_lib.rs")).read() if False else '''
use itertools::Itertools;

pub fn drop_payload_len(len: u32) -> i64 {
    let mut v = Vec::new();
    for i in 0..len {
        v.push(format!("item{:05}", (i * 37) % 100));
    }
    match v.into_iter().position_minmax_by_key(|s| s.len()) {
        itertools::MinMaxResult::NoElements => -1,
        itertools::MinMaxResult::OneElement(i) => 1000 + i as i64,
        itertools::MinMaxResult::MinMax(a, b) => (a * 1000 + b) as i64,
    }
}

pub fn mutwrite_panic_direct<I: Iterator<Item = u64>>(iter: I, sink: &mut Vec<u64>) -> i64 {
    match iter.position_minmax_by_key(|x| {
        sink.push(x);
        if x == 13 { panic!("write then panic") }
        x % 100
    }) {
        itertools::MinMaxResult::NoElements => -1,
        itertools::MinMaxResult::OneElement(i) => 1000 + i as i64,
        itertools::MinMaxResult::MinMax(a, b) => (a * 1000 + b) as i64,
    }
}

pub fn mutwrite_panic_len(len: u32) -> i64 {
    let mut v = Vec::new();
    let mut x = 7u64;
    for _ in 0..len {
        x = (x * 31 + 17) % 997;
        v.push(x);
    }
    let mut sink = Vec::new();
    mutwrite_panic_direct(v.into_iter(), &mut sink)
}

pub struct W(std::vec::IntoIter<u64>);
impl Iterator for W {
    type Item = u64;
    fn next(&mut self) -> Option<u64> { self.0.next() }
}

pub fn custom_iter_len(len: u32) -> i64 {
    let mut v = Vec::new();
    let mut x = 7u64;
    for _ in 0..len {
        x = (x * 31 + 17) % 997;
        v.push(x);
    }
    match W(v.into_iter()).position_minmax_by_key(|x| x % 100) {
        itertools::MinMaxResult::NoElements => -1,
        itertools::MinMaxResult::OneElement(i) => 1000 + i as i64,
        itertools::MinMaxResult::MinMax(a, b) => (a * 1000 + b) as i64,
    }
}

pub fn assoc_len(len: u32) -> i64 {
    let mut v = Vec::new();
    let mut x = 7u64;
    for _ in 0..len {
        x = (x * 31 + 17) % 997;
        v.push(x);
    }
    match v.into_iter().map(|x| x + 1).position_minmax_by_key(|x| x % 100) {
        itertools::MinMaxResult::NoElements => -1,
        itertools::MinMaxResult::OneElement(i) => 1000 + i as i64,
        itertools::MinMaxResult::MinMax(a, b) => (a * 1000 + b) as i64,
    }
}
'''

ORACLE_BIN = '''
fn main() {
    for len in [0u32, 1, 2, 3, 5, 8] {
        println!("custom {} {}", len, probe::custom_iter_len(len));
        println!("assoc {} {}", len, probe::assoc_len(len));
    }
}
'''


def blood_binary():
    blood = shutil.which("blood") or "/home/ubuntu/.local/ba-tools-023/blood"
    if not pathlib.Path(blood).exists():
        raise unittest.SkipTest("blood toolchain unavailable")
    return blood


def toolchain():
    return "nightly-2026-10-01"


class BlanketSeedSoundnessTest(unittest.TestCase):
    def test_seed_respects_dispatch_differential(self):
        blood = blood_binary()
        holder = tempfile.TemporaryDirectory(prefix="ba-bsseed-")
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
        expected_keys = {
            (prefix, length)
            for prefix in ("custom", "assoc")
            for length in (0, 1, 2, 3, 5, 8)
        }
        self.assertEqual(set(oracle), expected_keys)
        self.assertEqual(len(oracle), 12)
        self.assertEqual(oracle[("custom", 0)], -1)
        self.assertTrue(1000 <= oracle[("custom", 1)] < 2000)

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

        # Custom iterator through the blanket and assoc-type adapter chains
        # resolve concretely and emit.
        self.assertNotIn("TODO custom_iter_len", port)
        self.assertNotIn("TODO assoc_len", port)
        # Drop payloads and mutable-capture writes before a panic refuse
        # soundly rather than dropping effects or misordering destruction.
        self.assertIn("TODO drop_payload_len", port)
        self.assertIn("TODO mutwrite_panic_direct", port)
        self.assertIn("TODO mutwrite_panic_len", port)

        tests = []
        for (prefix, length), value in sorted(oracle.items()):
            expr = "(0 - 1)" if value == -1 else str(value)
            if prefix == "custom":
                tests.append(
                    f'test "custom {length}" {{\n    assert custom_iter_len({length}) == {expr}\n}}'
                )
            elif prefix == "assoc":
                tests.append(
                    f'test "assoc {length}" {{\n    assert assoc_len({length}) == {expr}\n}}'
                )
        self.assertEqual(len(tests), 12)
        with open(target / "port.blood", "a") as handle:
            handle.write("\n" + "\n".join(tests) + "\n")

        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            [blood, "--db", str(target / "checkdb"), "check", "port.blood"],
            cwd=target, env=env, capture_output=True, text=True,
        )
        self.assertEqual(check.returncode, 0, check.stderr[-500:] + check.stdout[-500:])
        native = subprocess.run(
            [blood, "--db", str(target / "testdb"), "test", "--engine", "native", "port.blood"],
            cwd=target, env=env, capture_output=True, text=True,
        )
        self.assertEqual(native.returncode, 0, native.stderr[-500:] + native.stdout[-500:])
        summary = native.stdout.strip().splitlines()[-1]
        counters = {
            key: int(re.search(rf"{key}=(\d+)", summary).group(1))
            for key in ("listed", "picked", "executed", "passed", "failed", "skipped", "refused")
        }
        self.assertEqual(
            (counters["listed"], counters["picked"], counters["executed"], counters["passed"],
             counters["failed"], counters["skipped"], counters["refused"]),
            (0, 12, 12, 12, 0, 0, 0), summary)


if __name__ == "__main__":
    unittest.main()
