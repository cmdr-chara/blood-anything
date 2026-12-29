"""position_minmax_by_key concrete instances: key-closure capture chain.

position_minmax_by_key internally composes enumerate + minmax_by with a
comparator that applies the key closure to both sides. The instance
path must translate exactly when the key is non-capturing (ZST-
transparent chain, drop-inert instantiated type). Positions — not
values — are returned, so ties and pseudo-random sequences pin the
compare order bitwise: any deviation in evaluation order or count
changes which index is reported first/last. Capturing keys are the only
ones that could carry effects and must stay honest TODOs.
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

fn encode(m: itertools::MinMaxResult<usize>) -> i64 {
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

pub fn pmbk_direct<I: Iterator<Item = u64>>(iter: I) -> i64 {
    encode(iter.position_minmax_by_key(|x| x % 7))
}

pub fn pmbk_len(len: u32) -> i64 {
    pmbk_direct(build(len).into_iter())
}

pub fn pmbk_two(len: u32) -> i64 {
    pmbk_len(len) + pmbk_len(len / 2)
}

// Reversed key ordering: direction sensitive.
pub fn pmbk_rev_len(len: u32) -> i64 {
    encode(build(len).into_iter().position_minmax_by_key(|x| 7 - x % 7))
}

// Counterproof: capturing key must stay an honest TODO.
pub fn pmbk_capture_len(len: u32) -> i64 {
    let bias = 3u64;
    encode(build(len).into_iter().position_minmax_by_key(|x| (x + bias) % 7))
}
'''

ORACLE_BIN = '''
use probe::*;

fn main() {
    for len in [0u32, 1, 2, 3, 5, 8, 13] {
        println!("pmbk {} {}", len, pmbk_len(len));
        println!("two {} {}", len, pmbk_two(len));
        println!("rev {} {}", len, pmbk_rev_len(len));
    }
}
'''


def blood_binary():
    blood = shutil.which("blood")
    if blood:
        return blood
    candidate = pathlib.Path("/home/ubuntu/.local/ba-tools-023/blood")
    return str(candidate) if candidate.exists() else None


class PositionMinMaxByKeyInstancesTest(unittest.TestCase):
    def test_instances_differential_and_counterproofs(self):
        blood = blood_binary()
        if not blood:
            raise unittest.SkipTest("requires blood")
        holder = tempfile.TemporaryDirectory(prefix="ba-pmbki-")
        self.addCleanup(holder.cleanup)
        work = pathlib.Path(holder.name) / "crate"
        (work / "src" / "bin").mkdir(parents=True)
        checkout = pathlib.Path.home() / "repos" / "clones" / "itertools"
        if not checkout.exists():
            self.fail("pinned itertools checkout missing")
        itcopy = pathlib.Path(holder.name) / "itertools"
        shutil.copytree(checkout, itcopy, ignore=shutil.ignore_patterns("target"))
        (work / "Cargo.toml").write_text(
            '[package]\nname = "probe"\nversion = "0.1.0"\nedition = "2021"\n\n'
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

        for name in ("pmbk_direct", "pmbk_len", "pmbk_two", "pmbk_rev_len"):
            self.assertNotIn(f"TODO {name}", port, name)
        self.assertIn("TODO pmbk_capture_len", port)

        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        env["PATH"] = "/home/ubuntu/.local/ba-tools-023:" + env.get("PATH", "")
        check = subprocess.run(
            [blood, "check", "--json", "--all-errors", "port.blood"],
            capture_output=True, text=True, cwd=target, env=env,
        )
        data = json.loads(check.stdout)
        self.assertTrue(data.get("ok"), check.stdout[-300:])
        self.assertEqual(data.get("diagnostics"), [], str(data.get("diagnostics"))[:300])

        asserts = []
        for (prefix, length), value in sorted(oracle.items()):
            fn = {
                "pmbk": "pmbk_len", "two": "pmbk_two", "rev": "pmbk_rev_len",
            }[prefix]
            sign = "" if value >= 0 else "-"
            asserts.append(f"    assert baport.{fn}({length}u32) == {sign}{abs(value)}i64")
        test_file = target / "oracle_test.blood"
        test_file.write_text('test "pmbk instances" {\n' + "\n".join(asserts) + "\n}\n")
        run = subprocess.run(
            [blood, "test", "--engine", "native", "oracle_test.blood"],
            capture_output=True, text=True, cwd=target, env=env,
        )
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)


if __name__ == "__main__":
    unittest.main()
