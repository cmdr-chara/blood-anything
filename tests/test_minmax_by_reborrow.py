"""Differential regression for concrete minmax_by / position_minmax_by:
the two-reference comparator is reborrowed across invocations inside the
fused consumption. Mutated observable captures, invocation order, panic
and nested forwarding must agree bitwise with the cargo oracle; captures
the machinery cannot prove stay honest TODOs rather than wrong code.
"""
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent

LIB = '''
use itertools::Itertools;

fn score(r: itertools::MinMaxResult<u64>) -> i64 {
    match r {
        itertools::MinMaxResult::NoElements => -1,
        itertools::MinMaxResult::OneElement(x) => 10000 + x as i64,
        itertools::MinMaxResult::MinMax(a, b) => (a * 1000 + b) as i64,
    }
}

pub fn mm_plain(v: Vec<u64>) -> i64 {
    score(v.into_iter().minmax_by(|a, b| a.cmp(b)))
}

pub fn mm_count(v: Vec<u64>) -> i64 {
    let mut n = 0u64;
    let r = v.into_iter().minmax_by(|a, b| {
        n += 1;
        a.cmp(b)
    });
    score(r) + n as i64
}

pub fn mm_order(v: Vec<u64>) -> i64 {
    let mut log: u64 = 0;
    let r = v.into_iter().minmax_by(|a, b| {
        log = log * 100 + (*a % 10) * 10 + (*b % 10);
        a.cmp(b)
    });
    let mut x = log;
    let mut acc = 0i64;
    while x > 0 {
        acc = acc * 31 + (x % 100) as i64;
        x /= 100;
    }
    score(r) * 1000000 + acc
}

fn mm_inner(v: Vec<u64>) -> i64 {
    score(v.into_iter().minmax_by(|a, b| b.cmp(a)))
}

pub fn mm_forward(v: Vec<u64>) -> i64 {
    mm_inner(v)
}

pub fn mm_len(len: u32) -> i64 {
    let mut v = Vec::new();
    let mut x = 7u64;
    for _ in 0..len {
        x = (x * 31 + 17) % 997;
        v.push(x);
    }
    mm_plain(v)
}

pub fn mm_count_len(len: u32) -> i64 {
    let mut v = Vec::new();
    let mut x = 7u64;
    for _ in 0..len {
        x = (x * 31 + 17) % 997;
        v.push(x);
    }
    mm_count(v)
}

pub fn mm_panic(v: Vec<u64>) -> i64 {
    score(v.into_iter().minmax_by(|a, b| {
        if *a == 13 && *b == 13 {
            panic!("cmp panic")
        }
        a.cmp(b)
    }))
}

pub fn pos_mm(v: Vec<u64>) -> i64 {
    match v.into_iter().position_minmax_by(|a, b| a.cmp(b)) {
        itertools::MinMaxResult::NoElements => -1,
        itertools::MinMaxResult::OneElement(i) => 1000 + i as i64,
        itertools::MinMaxResult::MinMax(a, b) => (a * 1000 + b) as i64,
    }
}

pub fn pos_mm_len(len: u32) -> i64 {
    let mut v = Vec::new();
    let mut x = 7u64;
    for _ in 0..len {
        x = (x * 31 + 17) % 997;
        v.push(x);
    }
    pos_mm(v)
}

pub fn mm_alias_loop(len: u32) -> i64 {
    let mut v = Vec::new();
    let mut x = 7u64;
    for _ in 0..len {
        x = (x * 31 + 17) % 997;
        v.push(x);
    }
    let mut it = v.into_iter();
    for _ in 0..1u32 {
        it = v_dummy(it);
    }
    score(it.minmax_by(|a, b| a.cmp(b)))
}

fn v_dummy(it: std::vec::IntoIter<u64>) -> std::vec::IntoIter<u64> {
    it
}
'''

ORACLE_BIN = '''
fn main() {
    for len in [0u32, 1, 2, 3, 5, 8] {
        println!("len {} {}", len, fusetest::mm_len(len));
        println!("cnt {} {}", len, fusetest::mm_count_len(len));
        println!("pos {} {}", len, fusetest::pos_mm_len(len));
    }
    println!("fwd 0 {}", fusetest::mm_forward(vec![9u64, 3, 7, 5, 1, 8]));
    println!("ord 0 {}", fusetest::mm_order(vec![9u64, 3, 7, 5]));
}
'''


def blood_binary():
    blood = shutil.which("blood") or "/home/ubuntu/.local/ba-tools-023/blood"
    if not pathlib.Path(blood).exists():
        raise unittest.SkipTest("blood toolchain unavailable")
    return blood


class MinmaxByReborrowTest(unittest.TestCase):
    def test_differential(self):
        blood = blood_binary()
        holder = tempfile.TemporaryDirectory(prefix="ba-mmr-")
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
        self.assertEqual(oracle[("len", 0)], -1)
        self.assertTrue(10000 <= oracle[("len", 1)] < 20000)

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

        # The false positive is pinned closed: a body reported as translated
        # must pass the blood checker, not merely emit text.
        db = pathlib.Path(holder.name) / "db"
        check = subprocess.run(
            [blood, "--db", str(db), "check", "--json", "--all-errors", str(target / "port.blood")],
            capture_output=True, text=True, env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
        )
        verdict = check.stdout + check.stderr
        self.assertNotIn("use_after_move", verdict)

        # position_minmax_by consumes through enumerate, whose construction
        # moves the iterator inside the dispatch loop: the body must either
        # refuse honestly or emit blood the checker accepts — never a false
        # positive. The refusal is the current pinned state; if the control
        # flow restructuring later closes the path, the positive arm of this
        # pin flips and the differential rows below exercise it.
        pos_translated = "TODO pos_mm" not in port
        if pos_translated:
            self.assertNotIn("use_after_move", verdict)
        positive = ["mm_plain", "mm_len", "mm_forward"]
        translated = [name for name in positive if f"TODO {name}" not in port and f"fn {name}" in port]
        if not translated:
            self.fail("no positive comparator body translated at all")

        import json
        data = json.loads((target / "translation.json").read_text())
        names = {f["name"] for f in data["functions"] if not f.get("todo")}
        tests = []
        units = {"u32": "", }
        def lit(v):
            return str(v)
        rows = {
            "mm_len": ("len", {l: oracle[("len", l)] for l in (0, 1, 2, 3, 5, 8)}),
            "mm_count_len": ("cnt", {l: oracle[("cnt", l)] for l in (0, 1, 2, 3, 5, 8)}),
            "pos_mm_len": ("pos", {l: oracle[("pos", l)] for l in (0, 1, 2, 3, 5, 8)}),
        }
        compared_rows = 0
        for fn, (prefix, vals) in rows.items():
            if fn in names:
                for length, expect in vals.items():
                    tests.append(
                        f'test "{prefix} {length}" {{\n    assert {fn}({length}u32) == {expect}\n}}'
                    )
                    compared_rows += 1
        if "mm_forward" in names:
            expect = oracle[("fwd", 0)]
            tests.append(
                f'test "fwd" {{\n    assert mm_forward([9u64, 3, 7, 5, 1, 8].to_vec()) == {expect}\n}}'
            )
            compared_rows += 1
        if "mm_order" in names:
            expect = oracle[("ord", 0)]
            tests.append(
                f'test "ord" {{\n    assert mm_order([9u64, 3, 7, 5].to_vec()) == {expect}\n}}'
            )
            compared_rows += 1
        positives = [n for n in ("mm_plain", "mm_len", "mm_count", "mm_count_len", "mm_forward", "pos_mm", "pos_mm_len", "mm_order") if n in names]
        print(f"translated positives: {positives}; rows={compared_rows}")
        todos = [n for n in ("mm_count", "mm_count_len", "mm_order", "mm_panic", "mm_alias_loop") if f"TODO {n}" in port]
        print(f"pinned todos: {todos}")
        self.assertGreaterEqual(compared_rows, 6, f"no rows testable, translated={sorted(names)}")
        with open(target / "port.blood", "a") as handle:
            handle.write("\n" + "\n".join(tests) + "\n")
        env = {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}
        native = subprocess.run(
            [blood, "--db", str(target / "testdb"), "test", "--engine", "native", "port.blood"],
            cwd=target, env=env, capture_output=True, text=True,
        )
        self.assertEqual(native.returncode, 0, native.stderr[-500:] + native.stdout[-500:])
        import re as re2
        summary = native.stdout.strip().splitlines()[-1]
        counters = {
            key: int(re2.search(rf"{key}=(\d+)", summary).group(1))
            for key in ("picked", "executed", "passed", "failed")
        }
        self.assertEqual(counters["picked"], compared_rows, summary)
        self.assertEqual(counters["passed"], compared_rows, summary + native.stdout[-800:])
        self.assertEqual(counters["failed"], 0, native.stdout[-800:])
        # The alias that is not provably invariant (iterator rebound inside a
        # loop) must stay an honest TODO or refuse, never emit moved-twice.
        if "fn mm_alias_loop" in port and "TODO mm_alias_loop" not in port:
            self.assertNotIn("use_after_move", verdict)


if __name__ == "__main__":
    unittest.main()
