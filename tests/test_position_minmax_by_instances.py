"""Compare both position_minmax generics against the pinned itertools crate.
Call the emitted functions with an array cursor and check that callers
requiring unimplemented trait operations remain blocked.
"""
import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent
ITERTOOLS = pathlib.Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", REPO.parent / "clones/itertools"))
BLOOD_ENV = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")

HELPERS = """
/// Verification helper: concrete specialization of position_minmax.
pub fn pm_spec_helper(v: alloc::vec::Vec<u64>) -> MinMaxResult<usize> {
    v.into_iter().position_minmax()
}

/// Verification helper: concrete specialization of position_minmax_by.
pub fn pmb_spec_helper(v: alloc::vec::Vec<u64>) -> MinMaxResult<usize> {
    v.into_iter().position_minmax_by(|x, y| x.cmp(y))
}

/// Verification helper: generic direct call through the trait.
pub fn pm_generic_helper<I: Iterator<Item = u64> + Itertools>(iter: I) -> MinMaxResult<usize> {
    iter.position_minmax()
}
"""

ORACLE_LIB = """
use itertools::Itertools;

pub fn build(len: u32) -> Vec<u64> {
    let mut v = Vec::new();
    let mut x = 7u64;
    for _ in 0..len {
        x = (x * 31 + 17) % 997;
        v.push(x);
    }
    v
}

pub fn encode(m: itertools::MinMaxResult<usize>) -> i64 {
    match m {
        itertools::MinMaxResult::NoElements => -1,
        itertools::MinMaxResult::OneElement(i) => 2000 + i as i64,
        itertools::MinMaxResult::MinMax(a, b) => (a * 10000 + b) as i64,
    }
}

pub fn pm(v: Vec<u64>) -> i64 { encode(v.into_iter().position_minmax()) }
pub fn pmb(v: Vec<u64>) -> i64 { encode(v.into_iter().position_minmax_by(|x, y| x.cmp(y))) }
pub fn pmb_rev(v: Vec<u64>) -> i64 { encode(v.into_iter().position_minmax_by(|x, y| y.cmp(x))) }
"""

ORACLE_BIN = """
use pmoracle::*;
fn main() {
    for len in [0u32, 1, 2, 3, 5, 7, 8, 13] {
        let v = build(len);
        println!("pm len{} {}", len, pm(v.clone()));
        println!("pmb len{} {}", len, pmb(v.clone()));
        println!("rev len{} {}", len, pmb_rev(v.clone()));
    }
    for (tag, v) in [
        ("d1", vec![5u64, 1, 1, 9, 9, 3]),
        ("d2", vec![1u64, 1, 1, 1]),
        ("d3", vec![9u64, 1, 9, 1, 9, 1]),
        ("d4", vec![2u64, 2]),
        ("d5", vec![3u64, 1, 4, 1, 5, 9, 2, 6, 5, 3]),
    ] {
        println!("pm {} {}", tag, pm(v.clone()));
        println!("pmb {} {}", tag, pmb(v.clone()));
        println!("rev {} {}", tag, pmb_rev(v.clone()));
    }
}
"""

DUPS = {
    "d1": ([5, 1, 1, 9, 9, 3], 6),
    "d2": ([1, 1, 1, 1], 4),
    "d3": ([9, 1, 9, 1, 9, 1], 6),
    "d4": ([2, 2], 2),
    "d5": ([3, 1, 4, 1, 5, 9, 2, 6, 5, 3], 10),
}

WITNESS = """
@derive(Copy)
pub struct ArrCur { data: [u64; 16], len: u64, pos: u64 }

impl baport.BaTrait_std_iter_Iterator<u64> for ArrCur {
    fn all_G(mut arg0: Self, arg1: (move u64) -> bool) -> bool { loop { match baport.BaTrait_std_iter_Iterator.next(mut arg0) { .Some(v) => { if !arg1(move v) { return false } }, .None => return true } } }

    fn count(move arg0: Self) -> u64 {
        arg0.len - arg0.pos
    }
    fn item_clone(arg0: u64) -> u64 {
        arg0
    }
    fn item_cmp(arg0: u64, arg1: u64) -> baport.Ext_std__cmp__Ordering {
        if arg0 < arg1 {
            baport.Ext_std__cmp__Ordering.Less
        } else if arg0 > arg1 {
            baport.Ext_std__cmp__Ordering.Greater
        } else {
            baport.Ext_std__cmp__Ordering.Equal
        }
    }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<u64> {
        let out: Vec<u64> = []
        while true {
            match baport.BaTrait_std_iter_Iterator.next(mut arg0) {
                .Some(v) => out.push(v),
                .None => break,
            }
        }
        out
    }
    fn item_eq(arg0: u64, arg1: u64) -> bool {
        arg0 == arg1
    }
    fn item_lt(arg0: u64, arg1: u64) -> bool {
        arg0 < arg1
    }
    fn item_ne(arg0: u64, arg1: u64) -> bool {
        arg0 != arg1
    }
    fn last(move arg0: Self) -> Option<u64> {
        let acc: Option<u64> = .None
        while true {
            match baport.BaTrait_std_iter_Iterator.next(mut arg0) {
                .Some(v) => acc = .Some(v),
                .None => break,
            }
        }
        acc
    }
    fn next(mut arg0: Self) -> Option<u64> {
        if arg0.pos < arg0.len {
            let v = arg0.data[arg0.pos]
            arg0.pos += 1u64
            .Some(v)
        } else {
            .None
        }
    }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<u64> {
        if arg0.pos + arg1 < arg0.len {
            let at = arg0.pos + arg1
            let v = arg0.data[at]
            arg0.pos = at + 1u64
            .Some(v)
        } else {
            arg0.pos = arg0.len
            .None
        }
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let rem = arg0.len - arg0.pos
        (rem, .Some(rem))
    }
}

impl baport.BaTrait_Itertools<u64> for ArrCur {

}

fn arr_encode(m: baport.MinMaxResult<u64>) -> i64 {
    match m {
        .NoElements => -1i64,
        .OneElement { field0: i } => 2000i64 + i.to_i64(),
        .MinMax { field0: a, field1: b } => (a * 10000u64 + b).to_i64(),
    }
}

fn arr_build(len: u64) -> ArrCur {
    let data: [u64; 16] = [0u64; 16]
    let x = 7u64
    let i = 0u64
    while i < len {
        x = (x * 31u64 + 17u64) % 997u64
        data[i] = x
        i += 1u64
    }
    ArrCur { data: data, len: len, pos: 0u64 }
}

fn arr_dup(vals: [u64; 16], len: u64) -> ArrCur {
    ArrCur { data: vals, len: len, pos: 0u64 }
}

fn pm_of(cur: ArrCur) -> i64 {
    arr_encode(baport.position_minmax<u64, ArrCur>(move cur))
}

fn pmb_of(cur: ArrCur) -> i64 {
    arr_encode(baport.position_minmax_by<u64, ArrCur>(move cur, { (x: u64, y: u64) -> baport.Ext_std__cmp__Ordering => baport.BaTrait_std_iter_Iterator.item_cmp<ArrCur>(x, y) }))
}

fn rev_of(cur: ArrCur) -> i64 {
    arr_encode(baport.position_minmax_by<u64, ArrCur>(move cur, { (x: u64, y: u64) -> baport.Ext_std__cmp__Ordering => baport.BaTrait_std_iter_Iterator.item_cmp<ArrCur>(y, x) }))
}
"""


def duparr(tag):
    vals, ln = DUPS[tag]
    padded = vals + [0] * (16 - len(vals))
    return "[" + ", ".join(f"{v}u64" for v in padded) + "]", ln


@unittest.skipUnless(ITERTOOLS.is_dir() and shutil.which("blood"), "requires Blood and pinned itertools")
class PositionMinMaxBitwise(unittest.TestCase):
    def test_bitwise_and_helpers(self):
        holder = tempfile.TemporaryDirectory(prefix="ba-pmb-")
        self.addCleanup(holder.cleanup)
        root = pathlib.Path(holder.name)

        # cargo oracle on the pinned crate
        oracle_crate = root / "pmoracle"
        (oracle_crate / "src" / "bin").mkdir(parents=True)
        (oracle_crate / "Cargo.toml").write_text(
            '[package]\nname = "pmoracle"\nversion = "0.1.0"\nedition = "2021"\n'
            f'[dependencies]\nitertools = {{ path = "{ITERTOOLS.as_posix()}" }}\n[workspace]\n')
        (oracle_crate / "src" / "lib.rs").write_text(ORACLE_LIB)
        (oracle_crate / "src" / "bin" / "oracle.rs").write_text(ORACLE_BIN)
        run = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "cargo", "run", "--quiet", "--bin", "oracle"],
            cwd=oracle_crate, capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr[-400:])
        oracle = {}
        for line in run.stdout.strip().splitlines():
            fn, key, value = line.split()
            oracle[(fn, key)] = int(value)
        self.assertEqual(len(oracle), 39)

        # pinned crate copy with intra-crate helpers
        itcopy = root / "itertools"
        shutil.copytree(ITERTOOLS, itcopy, ignore=shutil.ignore_patterns("target"))
        with open(itcopy / "src" / "lib.rs", "a") as handle:
            handle.write(HELPERS)
        target = root / "out"
        result = subprocess.run(
            ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"),
             "translate", "--rustc", str(itcopy / "Cargo.toml"), str(target)],
            cwd=REPO, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr[-400:])
        port = (target / "port.blood").read_text()

        self.assertIn("pub fn position_minmax<", port)
        self.assertIn("pub fn position_minmax_by<", port)
        # The parametric helper is refused at the demanding body: a
        # unique-blanket trait operation can only dispatch through the
        # blanket default body, which empty witness rows cannot represent.
        self.assertIn("TODO pm_generic_helper", port)
        self.assertIn("unique blanket trait operation", port)
        self.assertIn("TODO pm_spec_helper", port)
        self.assertIn("TODO pmb_spec_helper", port)
        # Even with intra-crate parametric callers the package must check
        # clean: the unrepresentable dependency is excluded during lowering,
        # never filtered by blood check after the fact.
        check = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", "cdb", "port.blood"],
            capture_output=True, text=True, cwd=target, env=BLOOD_ENV)
        self.assertEqual(check.returncode, 0, check.stderr[-400:])
        data = json.loads(check.stdout)
        self.assertEqual(data.get("diagnostics"), [], str(data.get("diagnostics"))[:300])

        # The plain pinned port (no intra-crate parametric callers) checks clean.
        plain = root / "plain"
        result = subprocess.run(
            ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"),
             "translate", "--rustc", str(ITERTOOLS / "Cargo.toml"), str(plain)],
            cwd=REPO, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr[-400:])
        check_plain = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", "cdb", "port.blood"],
            capture_output=True, text=True, cwd=plain, env=BLOOD_ENV)
        self.assertEqual(check_plain.returncode, 0, check_plain.stderr[-400:])
        plain_data = json.loads(check_plain.stdout)
        self.assertEqual(plain_data.get("diagnostics"), [], str(plain_data.get("diagnostics"))[:300])

        asserts = []
        for (fn, key), value in sorted(oracle.items()):
            sign = "-" if value < 0 else ""
            av = abs(value)
            blood_fn = {"pm": "pm_of", "pmb": "pmb_of", "rev": "rev_of"}[fn]
            if key.startswith("len"):
                asserts.append(f"    assert {blood_fn}(arr_build({key[3:]}u64)) == {sign}{av}i64")
            else:
                arr, dlen = duparr(key)
                asserts.append(f"    assert {blood_fn}(arr_dup({arr}, {dlen}u64)) == {sign}{av}i64")
        nth = """
test "enumerate nth failure and success positions" {
    let e: baport.Ext_std__iter__Enumerate<ArrCur> = baport.Ext_std__iter__Enumerate<ArrCur> { iter: arr_dup([10u64, 20u64, 30u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64], 3u64), count: 0u64 }
    let first = baport.BaTrait_std_iter_Iterator.next(mut e)
    let failed = baport.BaTrait_std_iter_Iterator.nth(mut e, 99u64)
    let after = baport.BaTrait_std_iter_Iterator.next(mut e)
    assert first == .Some((0u64, 10u64))
    assert failed == .None
    assert after == .None
    let e2: baport.Ext_std__iter__Enumerate<ArrCur> = baport.Ext_std__iter__Enumerate<ArrCur> { iter: arr_dup([10u64, 20u64, 30u64, 40u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64], 4u64), count: 0u64 }
    let skip = baport.BaTrait_std_iter_Iterator.next(mut e2)
    let hit = baport.BaTrait_std_iter_Iterator.nth(mut e2, 1u64)
    assert hit == .Some((2u64, 30u64))
}
"""
        test_file = plain / "minmax_manual_test.blood"
        test_file.write_text(
            WITNESS + 'test "position_minmax bitwise vs rust oracle" {\n'
            + "\n".join(asserts) + "\n}\n" + nth)
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "minmax_manual_test.blood"],
            capture_output=True, text=True, cwd=plain, env=BLOOD_ENV)
        tail = (run.stdout + run.stderr).strip().splitlines()[-1]
        self.assertEqual(run.returncode, 0, run.stdout[-300:] + run.stderr[-300:])
        self.assertEqual(tail, "ok listed=0 picked=2 executed=2 passed=2 failed=0 skipped=0 refused=0")


if __name__ == "__main__":
    unittest.main()
