"""End-to-end differential test of the REAL itertools port bodies
position_max / position_min / position_max_by / position_min_by with the
fold routing active: handwritten Blood witnesses for a user iterator with
a custom reverse-order fold (Rev) and one with the std default fold (Fwd)
drive the emitted port functions, compared bitwise against a cargo oracle
calling the real itertools crate with the same iterator shapes.

Observability note: blood's affine semantics (no shared mutable cells) make
raw next/fold invocation counts unobservable across a consuming fold. The
tie cases are order-sensitive and bitwise divergent between reverse and
forward iteration, so equality with the cargo oracle on those cases proves
the custom fold path is exercised with the correct visitation order; the
empty case proves no fold is observed for empty input (result None while
the custom fold would still consume correctly if wrongly invoked).
"""
import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest
from tests.fold_witness import replayed, streamed

REPO = pathlib.Path(__file__).resolve().parent.parent
ITERTOOLS = pathlib.Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", REPO.parent / "clones/itertools"))
BLOOD_ENV = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")

ORACLE_MAIN = r'''
use itertools::Itertools;

struct Rev { data: Vec<u64>, pos: usize }
impl Iterator for Rev {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.pos < self.data.len() { let x = self.data[self.pos]; self.pos += 1; Some(x) } else { None }
    }
    fn fold<B, F: FnMut(B, u64) -> B>(self, init: B, mut f: F) -> B {
        let mut acc = init;
        let mut i = self.data.len();
        while i > self.pos { i -= 1; acc = f(acc, self.data[i]); }
        acc
    }
}
struct Fwd { data: Vec<u64>, pos: usize }
impl Iterator for Fwd {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.pos < self.data.len() { let x = self.data[self.pos]; self.pos += 1; Some(x) } else { None }
    }
}

fn enc(r: Option<usize>) -> u64 { r.map(|v| v as u64).unwrap_or(999) }

fn main() {
    let cases: Vec<Vec<u64>> = vec![
        vec![],
        vec![7],
        vec![3, 1, 2],
        vec![1, 3, 3, 2],
        vec![5, 4, 3, 2, 1],
        vec![2, 2, 2],
    ];
    for (ci, c) in cases.iter().enumerate() {
        let rvmax = enc(Rev { data: c.clone(), pos: 0 }.position_max());
        let rvmin = enc(Rev { data: c.clone(), pos: 0 }.position_min());
        let rvmaxby = enc(Rev { data: c.clone(), pos: 0 }.position_max_by(|a, b| a.cmp(b)));
        let rvminby = enc(Rev { data: c.clone(), pos: 0 }.position_min_by(|a, b| a.cmp(b)));
        let fwmax = enc(Fwd { data: c.clone(), pos: 0 }.position_max());
        let fwmin = enc(Fwd { data: c.clone(), pos: 0 }.position_min());
        let fwmaxby = enc(Fwd { data: c.clone(), pos: 0 }.position_max_by(|a, b| a.cmp(b)));
        let fwminby = enc(Fwd { data: c.clone(), pos: 0 }.position_min_by(|a, b| a.cmp(b)));
        println!("case{} rev_max {} rev_min {} rev_maxby {} rev_minby {} fwd_max {} fwd_min {} fwd_maxby {} fwd_minby {}",
            ci, rvmax, rvmin, rvmaxby, rvminby, fwmax, fwmin, fwmaxby, fwminby);
    }
}
'''

WITNESSES = r'''
namespace baport

// Handwritten witnesses driving the REAL itertools port bodies.
// Rev: custom fold consuming in reverse (observably divergent on ties).
// Fwd: no fold override in Rust terms — BaIteratorFold is the std default next-loop.

pub struct Rev { data: Vec<u64>, pos: u64 }
pub struct Fwd { data: Vec<u64>, pos: u64 }

impl BaTrait_std_iter_Iterator<u64> for Rev {
    fn all_G(mut arg0: Self, arg1: (move u64) -> bool) -> bool { loop { match BaTrait_std_iter_Iterator.next(mut arg0) { .Some(v) => { if !arg1(move v) { return false } }, .None => return true } } }

    fn count(move arg0: Self) -> u64 {
        let n: u64 = 0u64
        while true {
            match BaTrait_std_iter_Iterator.next(mut arg0) {
                .Some(v) => n += 1u64,
                .None => break,
            }
        }
        n
    }
    fn item_clone(arg0: u64) -> u64 { arg0 }
    fn item_cmp(arg0: u64, arg1: u64) -> Ext_std__cmp__Ordering {
        if arg0 < arg1 { Ext_std__cmp__Ordering.Less } else if arg0 > arg1 { Ext_std__cmp__Ordering.Greater } else { Ext_std__cmp__Ordering.Equal }
    }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<u64> {
        let out: Vec<u64> = []
        while true {
            match BaTrait_std_iter_Iterator.next(mut arg0) {
                .Some(v) => out.push(v),
                .None => break,
            }
        }
        out
    }
    fn item_eq(arg0: u64, arg1: u64) -> bool { arg0 == arg1 }
    fn item_lt(arg0: u64, arg1: u64) -> bool { arg0 < arg1 }
    fn item_ne(arg0: u64, arg1: u64) -> bool { arg0 != arg1 }
    fn last(move arg0: Self) -> Option<u64> {
        let out: Option<u64> = .None
        while true {
            match BaTrait_std_iter_Iterator.next(mut arg0) {
                .Some(v) => out = .Some(v),
                .None => break,
            }
        }
        out
    }
    fn next(mut arg0: Self) -> Option<u64> {
        if arg0.pos < arg0.data.len() {
            let v: u64 = arg0.data[arg0.pos]
            arg0.pos += 1u64
            .Some(v)
        } else {
            .None
        }
    }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<u64> {
        let i: u64 = 0u64
        let out: Option<u64> = .None
        let failed: bool = false
        while i <= arg1 {
            if !failed {
                match BaTrait_std_iter_Iterator.next(mut arg0) {
                    .Some(v) => { out = .Some(v) },
                    .None => {
                        out = .None
                        failed = true
                    },
                }
            }
            i += 1u64
        }
        out
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let rem: u64 = arg0.data.len() - arg0.pos
        (rem, .Some(rem))
    }
}

''' + replayed("Rev", "u64", "let i: u64 = iter.data.len()\n while i > iter.pos { i -= 1\n items.push(iter.data[i]) }") + r'''

impl BaTrait_Itertools<u64> for Rev {
}

impl BaTrait_std_iter_Iterator<u64> for Fwd {
    fn all_G(mut arg0: Self, arg1: (move u64) -> bool) -> bool { loop { match BaTrait_std_iter_Iterator.next(mut arg0) { .Some(v) => { if !arg1(move v) { return false } }, .None => return true } } }

    fn count(move arg0: Self) -> u64 {
        let n: u64 = 0u64
        while true {
            match BaTrait_std_iter_Iterator.next(mut arg0) {
                .Some(v) => n += 1u64,
                .None => break,
            }
        }
        n
    }
    fn item_clone(arg0: u64) -> u64 { arg0 }
    fn item_cmp(arg0: u64, arg1: u64) -> Ext_std__cmp__Ordering {
        if arg0 < arg1 { Ext_std__cmp__Ordering.Less } else if arg0 > arg1 { Ext_std__cmp__Ordering.Greater } else { Ext_std__cmp__Ordering.Equal }
    }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<u64> {
        let out: Vec<u64> = []
        while true {
            match BaTrait_std_iter_Iterator.next(mut arg0) {
                .Some(v) => out.push(v),
                .None => break,
            }
        }
        out
    }
    fn item_eq(arg0: u64, arg1: u64) -> bool { arg0 == arg1 }
    fn item_lt(arg0: u64, arg1: u64) -> bool { arg0 < arg1 }
    fn item_ne(arg0: u64, arg1: u64) -> bool { arg0 != arg1 }
    fn last(move arg0: Self) -> Option<u64> {
        let out: Option<u64> = .None
        while true {
            match BaTrait_std_iter_Iterator.next(mut arg0) {
                .Some(v) => out = .Some(v),
                .None => break,
            }
        }
        out
    }
    fn next(mut arg0: Self) -> Option<u64> {
        if arg0.pos < arg0.data.len() {
            let v: u64 = arg0.data[arg0.pos]
            arg0.pos += 1u64
            .Some(v)
        } else {
            .None
        }
    }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<u64> {
        let i: u64 = 0u64
        let out: Option<u64> = .None
        let failed: bool = false
        while i <= arg1 {
            if !failed {
                match BaTrait_std_iter_Iterator.next(mut arg0) {
                    .Some(v) => { out = .Some(v) },
                    .None => {
                        out = .None
                        failed = true
                    },
                }
            }
            i += 1u64
        }
        out
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let rem: u64 = arg0.data.len() - arg0.pos
        (rem, .Some(rem))
    }
}

// std default fold: plain next loop (Fwd does not override fold)
''' + streamed("Fwd", "u64") + r'''

impl BaTrait_Itertools<u64> for Fwd {
}

pub fn cmp_u64(a: u64, b: u64) -> Ext_std__cmp__Ordering {
    if a < b { Ext_std__cmp__Ordering.Less } else if a > b { Ext_std__cmp__Ordering.Greater } else { Ext_std__cmp__Ordering.Equal }
}

pub fn enc(move r: Option<u64>) -> u64 {
    match move r { .Some(v) => v, .None => 999u64 }
}

CASEINPUTS

pub fn rev_max(move d: Vec<u64>) -> u64 { enc(position_max<u64, Rev>(move Rev { data: move d, pos: 0u64 })) }
pub fn rev_min(move d: Vec<u64>) -> u64 { enc(position_min<u64, Rev>(move Rev { data: move d, pos: 0u64 })) }
pub fn rev_maxby(move d: Vec<u64>) -> u64 { enc(position_max_by<u64, Rev>(move Rev { data: move d, pos: 0u64 }, { (a: u64, b: u64) -> Ext_std__cmp__Ordering => cmp_u64(a, b) })) }
pub fn rev_minby(move d: Vec<u64>) -> u64 { enc(position_min_by<u64, Rev>(move Rev { data: move d, pos: 0u64 }, { (a: u64, b: u64) -> Ext_std__cmp__Ordering => cmp_u64(a, b) })) }
pub fn fwd_max(move d: Vec<u64>) -> u64 { enc(position_max<u64, Fwd>(move Fwd { data: move d, pos: 0u64 })) }
pub fn fwd_min(move d: Vec<u64>) -> u64 { enc(position_min<u64, Fwd>(move Fwd { data: move d, pos: 0u64 })) }
pub fn fwd_maxby(move d: Vec<u64>) -> u64 { enc(position_max_by<u64, Fwd>(move Fwd { data: move d, pos: 0u64 }, { (a: u64, b: u64) -> Ext_std__cmp__Ordering => cmp_u64(a, b) })) }
pub fn fwd_minby(move d: Vec<u64>) -> u64 { enc(position_min_by<u64, Fwd>(move Fwd { data: move d, pos: 0u64 }, { (a: u64, b: u64) -> Ext_std__cmp__Ordering => cmp_u64(a, b) })) }
'''

CASES = [
    [],
    [7],
    [3, 1, 2],
    [1, 3, 3, 2],
    [5, 4, 3, 2, 1],
    [2, 2, 2],
]

DRIVES = ["rev_max", "rev_min", "rev_maxby", "rev_minby", "fwd_max", "fwd_min", "fwd_maxby", "fwd_minby"]


def case_inputs():
    out = []
    for i, vals in enumerate(CASES):
        pushes = "\n".join(f"    d.push({v}u64)" for v in vals)
        body = f"pub fn mkinput{i}() -> Vec<u64> {{\n    let d: Vec<u64> = []\n"
        if pushes:
            body += pushes + "\n"
        body += "    d\n}"
        out.append(body)
    return "\n\n".join(out)


@unittest.skipUnless(ITERTOOLS.is_dir() and shutil.which("blood"), "requires Blood and pinned itertools")
class PositionFoldRoutingRealPort(unittest.TestCase):
    def test_real_port_end_to_end(self):
        holder = tempfile.TemporaryDirectory(prefix="ba-posreal-")
        self.addCleanup(holder.cleanup)
        root = pathlib.Path(holder.name)

        # cargo oracle on the real itertools crate
        oracle_crate = root / "poracle"
        (oracle_crate / "src" / "bin").mkdir(parents=True)
        (oracle_crate / "Cargo.toml").write_text(
            '[package]\nname = "poracle"\nversion = "0.1.0"\nedition = "2021"\n'
            f'[dependencies]\nitertools = {{ path = "{ITERTOOLS.as_posix()}" }}\n[workspace]\n')
        (oracle_crate / "src" / "main.rs").write_text(ORACLE_MAIN)
        run = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "cargo", "run", "--quiet"],
            cwd=oracle_crate, capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr[-400:])
        oracle = {}
        for line in run.stdout.strip().splitlines():
            tok = line.split()
            case = tok[0]
            for j in range(1, len(tok), 2):
                oracle[(case, tok[j])] = int(tok[j + 1])
        self.assertEqual(len(oracle), len(CASES) * len(DRIVES))
        # The reverse-fold iterator MUST diverge from the default-fold one on
        # ties in the oracle, or the test cannot observe the fold path.
        divergence = sum(
            1 for case in oracle_cases(oracle)
            for drive in ("max", "min", "maxby", "minby")
            if oracle[(case, f"rev_{drive}")] != oracle[(case, f"fwd_{drive}")])
        self.assertGreater(divergence, 0, "oracle must show rev/fwd divergence on ties")

        # translate the pinned itertools crate
        target = root / "out"
        result = subprocess.run(
            ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"),
             "translate", "--rustc", str(ITERTOOLS / "Cargo.toml"), str(target)],
            cwd=REPO, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr[-400:])
        port = (target / "port.blood").read_text()
        self.assertIn("BaIteratorFold<Self_Item>", port)

        # assemble the end-to-end package: real port + handwritten witnesses
        pkg = root / "pkg"
        shutil.copytree(target, pkg, ignore=shutil.ignore_patterns("cdb", "*db*"))
        (pkg / "witnesses.blood").write_text(WITNESSES.replace("CASEINPUTS", case_inputs()))

        # generate the blood test with oracle-injected expectations
        lines = ['test "real itertools position_max/min/by end-to-end reverse-fold vs default-fold" {']
        for ci in range(len(CASES)):
            for drive in DRIVES:
                expect = oracle[(f"case{ci}", drive)]
                lines.append(f"    assert baport.{drive}(baport.mkinput{ci}()) == {expect}u64")
        lines.append("}")
        (pkg / "wtest.blood").write_text("\n".join(lines) + "\n")

        # native execution + zero-diagnostics check, fresh databases
        native = subprocess.run(
            ["blood", "--db", "tdb", "test", "--engine", "native"],
            cwd=pkg, capture_output=True, text=True, env=BLOOD_ENV)
        self.assertIn("passed=1", native.stdout, (native.stdout + native.stderr)[-600:])
        self.assertIn("failed=0", native.stdout)
        check = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", "cdb2", "port.blood"],
            capture_output=True, text=True, cwd=pkg, env=BLOOD_ENV)
        self.assertEqual(check.returncode, 0, check.stderr[-400:])
        data = json.loads(check.stdout)
        self.assertEqual(data.get("diagnostics"), [], str(data.get("diagnostics"))[:300])


def oracle_cases(oracle):
    return sorted({case for case, _ in oracle})


if __name__ == "__main__":
    unittest.main()
