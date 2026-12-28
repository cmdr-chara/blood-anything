import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from test_peekable_clone import CHECKOUT, CLI, REAL_WITNESS, TOOLCHAIN, blood_env

REAL_ORACLE = r'''
use itertools::{merge, Itertools};
use itertools::EitherOrBoth;

struct Wheel { next: u64, end: u64 }
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.next >= self.end {
            None
        } else {
            let out = self.next;
            self.next += 1;
            Some(out)
        }
    }
}
struct Start { next: u64, end: u64, add: u64 }
impl IntoIterator for Start {
    type Item = u64;
    type IntoIter = Wheel;
    fn into_iter(self) -> Wheel {
        Wheel { next: self.next + self.add, end: self.end + self.add }
    }
}
fn enc_join(x: EitherOrBoth<u64, u64>) -> u64 {
    match x {
        EitherOrBoth::Left(a) => 10000 + a,
        EitherOrBoth::Right(b) => 20000 + b,
        EitherOrBoth::Both(a, b) => 30000 + a + b,
    }
}
fn main() {
    let merged: Vec<u64> = merge(Start { next: 1, end: 4, add: 100 }, Start { next: 2, end: 5, add: 100 }).collect();
    let by: Vec<u64> = Start { next: 1, end: 3, add: 100 }.into_iter().merge_by(Start { next: 2, end: 4, add: 100 }, |x: &u64, y: &u64| x <= y).collect();
    let method: Vec<u64> = Wheel { next: 1, end: 3 }.merge(Start { next: 2, end: 4, add: 100 }).collect();
    let joined: Vec<u64> = Start { next: 1, end: 4, add: 100 }.into_iter().merge_join_by(
        Start { next: 2, end: 4, add: 100 },
        |x: &u64, y: &u64| x.cmp(y),
    ).map(enc_join).collect();
    println!("{:?}|{:?}|{:?}|{:?}", merged, by, method, joined);
}
'''


STANDALONE = r'''
use std::iter::{Fuse, Peekable};
pub struct Wheel {
    pub next: u64,
    pub end: u64,
}
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.next >= self.end {
            None
        } else {
            let out = self.next;
            self.next += 1;
            Some(out)
        }
    }
}
pub struct PutBack<I: Iterator> {
    top: Option<I::Item>,
    iter: I,
}
pub fn put_back<I: IntoIterator>(iterable: I) -> PutBack<I::IntoIter> {
    PutBack { top: None, iter: iterable.into_iter() }
}
pub fn use_fuse<I: Iterator>(iterable: Fuse<I>) -> PutBack<Fuse<I>> {
    put_back(iterable)
}
pub fn use_peekable<I: Iterator>(iterable: Peekable<I>) -> PutBack<Peekable<I>> {
    put_back(iterable)
}
'''

STANDALONE_ORACLE_TAIL = r'''
fn main() {
    let mut out = use_fuse(Wheel { next: 7, end: 8 }.fuse());
    println!("{}:{}", out.iter.next().unwrap(), out.top.is_none());
}
'''

STANDALONE_WITNESS = r'''
test "fuse input uses the exact blanket identity constructor" {
    let input = Ext_std__iter__Fuse<Wheel> { iter: Option<Wheel>.Some(Wheel { next: 7, end: 8 }) }
    let out = use_fuse<u64, Wheel>(move input)
    assert out.top == Option<u64>.None
    let first = match out.iter.iter {
        .Some(w) => w.next,
        .None => 0u64,
    }
    assert first == 7u64
}
'''


INTO_ITERATOR_IMPLS = r'''
pub struct Start { next: u64, end: u64, add: u64 }

impl BaTrait_std_iter_IntoIterator<u64, Wheel> for Wheel {
    fn into_iter(move arg0: Self) -> Wheel { arg0 }
    fn into_iter_intersperse(move arg0: Wheel, move arg1: u64) -> IntersperseWith<Wheel, IntersperseElementSimple<u64>, u64> {
        IntersperseWith<Wheel, IntersperseElementSimple<u64>, u64> {
            element: IntersperseElementSimple<u64> { field0: arg1 },
            iter: Ext_std__iter__Fuse<Wheel> { iter: Option<Wheel>.Some(arg0) },
            peek: Option<Option<u64>>.None,
        }
    }
    fn into_iter_join(mut arg0: Wheel, sep: str) -> str { assert false }
    fn into_iter_max(move arg0: Wheel) -> Option<u64> {
        if arg0.next >= arg0.end { Option<u64>.None } else { Option<u64>.Some(arg0.end - 1u64) }
    }
    fn into_iter_min(move arg0: Wheel) -> Option<u64> {
        if arg0.next >= arg0.end { Option<u64>.None } else { Option<u64>.Some(arg0.next) }
    }
    fn into_iter_next(mut arg0: Wheel) -> Option<u64> { wheel_step(mut arg0) }
    fn into_iter_rev(move arg0: Wheel) -> Ext_std__iter__Rev<Wheel> { Ext_std__iter__Rev<Wheel> { iter: arg0 } }
    fn into_iter_sorted(move arg0: Wheel) -> Vec<u64> { BaTrait_std_iter_Iterator.item_collect_Vec_Self_Item_<Wheel>(move arg0) }
    fn into_iter_sorted_unstable(move arg0: Wheel) -> Vec<u64> { BaTrait_std_iter_Iterator.item_collect_Vec_Self_Item_<Wheel>(move arg0) }
}

impl BaTrait_std_iter_IntoIterator<u64, Wheel> for Start {
    fn into_iter(move arg0: Self) -> Wheel { Wheel { next: arg0.next + arg0.add, end: arg0.end + arg0.add } }
    fn into_iter_intersperse(move arg0: Wheel, move arg1: u64) -> IntersperseWith<Wheel, IntersperseElementSimple<u64>, u64> {
        IntersperseWith<Wheel, IntersperseElementSimple<u64>, u64> {
            element: IntersperseElementSimple<u64> { field0: arg1 },
            iter: Ext_std__iter__Fuse<Wheel> { iter: Option<Wheel>.Some(arg0) },
            peek: Option<Option<u64>>.None,
        }
    }
    fn into_iter_join(mut arg0: Wheel, sep: str) -> str { assert false }
    fn into_iter_max(move arg0: Wheel) -> Option<u64> {
        if arg0.next >= arg0.end { Option<u64>.None } else { Option<u64>.Some(arg0.end - 1u64) }
    }
    fn into_iter_min(move arg0: Wheel) -> Option<u64> {
        if arg0.next >= arg0.end { Option<u64>.None } else { Option<u64>.Some(arg0.next) }
    }
    fn into_iter_next(mut arg0: Wheel) -> Option<u64> { wheel_step(mut arg0) }
    fn into_iter_rev(move arg0: Wheel) -> Ext_std__iter__Rev<Wheel> { Ext_std__iter__Rev<Wheel> { iter: arg0 } }
    fn into_iter_sorted(move arg0: Wheel) -> Vec<u64> { BaTrait_std_iter_Iterator.item_collect_Vec_Self_Item_<Wheel>(move arg0) }
    fn into_iter_sorted_unstable(move arg0: Wheel) -> Vec<u64> { BaTrait_std_iter_Iterator.item_collect_Vec_Self_Item_<Wheel>(move arg0) }
}

impl BaTrait_merge_join_OrderingOrBool<u64, u64, u64> for MergeLte {
    fn left_L_R(move arg0: u64) -> u64 { merge_join__MergeLte_left<u64>(move arg0) }
    fn merge_L_R(mut arg0: Self, move arg1: u64, move arg2: u64) -> (Option<Ext_either__Either<u64, u64>>, u64) {
        merge_join__MergeLte_merge<u64>(mut arg0, move arg1, move arg2)
    }
    fn right_L_R(move arg0: u64) -> u64 { merge_join__MergeLte_right<u64>(move arg0) }
    fn size_hint_L_R(move arg0: (u64, Option<u64>), move arg1: (u64, Option<u64>)) -> (u64, Option<u64>) {
        merge_join__MergeLte_size_hint<u64>(arg0, arg1)
    }
}


impl BaTrait_Itertools<u64> for Wheel {
}

fn compare_join(x: u64, y: u64) -> Ext_std__cmp__Ordering {
    if x < y { Ext_std__cmp__Ordering.Less } else if x > y { Ext_std__cmp__Ordering.Greater } else { Ext_std__cmp__Ordering.Equal }
}

fn join_cmp() -> fn(u64, u64) -> Ext_std__cmp__Ordering {
    compare_join
}

fn merge_next(mut state: MergeBy<Wheel, Wheel, MergeLte, u64, u64>) -> Option<u64> {
    merge_join__MergeBy_I__J__F__next<u64, Wheel, u64, Wheel, u64, MergeLte>(mut state)
}
'''

def installed():
    return shutil.which("blood") and shutil.which("rustup")


def run_native_and_check(port, test):
    env = blood_env()
    native = subprocess.run(
        ["blood", "test", "--engine", "native", "--db", port / "native-db", test],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    return native, subprocess.run(
        ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )


@unittest.skipUnless(installed(), "requires Blood and rustup")
class MergeConstructors(unittest.TestCase):
    def test_identity_constructor_standalone_and_peekable_conservative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "identity_constructor.rs"
            source.write_text(STANDALONE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(STANDALONE + STANDALONE_ORACLE_TAIL)
            oracle_bin = root / "oracle-bin"
            compiled = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", oracle_source, "-o", oracle_bin],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            oracle = subprocess.run([oracle_bin], capture_output=True, text=True)
            self.assertEqual(oracle.stdout.strip(), "7:true")

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["put_back"]["todo"])
            self.assertIsNone(items["use_fuse"]["todo"])
            self.assertEqual(items["use_peekable"]["todo"], "unresolved trait argument")

            test = port / "identity_constructor_test.blood"
            test.write_text("namespace baport\n" + STANDALONE_WITNESS)
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_fuse_iterator_identity_constructors_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="merge-constructor-oracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            (root / "oracle/src/main.rs").write_text(REAL_ORACLE)
            oracle_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root / "oracle",
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            self.assertEqual(
                oracle_run.stdout.strip(),
                "[101, 102, 102, 103, 103, 104]|[101, 102, 102, 103]|[1, 2, 102, 103]|[10101, 30204, 30206]",
            )

            port = root / "port"
            translated = subprocess.run(
                [*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in [
                "merge_join::merge",
                "merge_join::merge_by_new",
                "merge_join::merge_join_by",
                "Itertools::merge",
                "Itertools::merge_by",
                "Itertools::merge_join_by",
            ]:
                self.assertIsNone(items[name]["todo"], name)

            test = port / "merge_constructor_test.blood"
            test.write_text(
                "namespace baport\n"
                + REAL_WITNESS
                + INTO_ITERATOR_IMPLS
                + r'''
test "merge constructors use the iterator identity instance" {
    let direct = merge_by_new<u64, Wheel, Start, Wheel, Start, MergeLte>(
        move Start { next: 1, end: 3, add: 100 },
        move Start { next: 2, end: 4, add: 100 },
        move MergeLte {},
    )
    assert merge_next(mut direct) == Option<u64>.Some(101u64)
    assert merge_next(mut direct) == Option<u64>.Some(102u64)
    assert merge_next(mut direct) == Option<u64>.Some(102u64)
    assert merge_next(mut direct) == Option<u64>.Some(103u64)
    assert merge_next(mut direct) == Option<u64>.None

    let by = merge_by<u64, Wheel, Wheel, Start, MergeLte>(
        move Wheel { next: 101, end: 103 },
        move Start { next: 2, end: 4, add: 100 },
        move MergeLte {},
    )
    assert merge_next(mut by) == Option<u64>.Some(101u64)
    assert merge_next(mut by) == Option<u64>.Some(102u64)
    assert merge_next(mut by) == Option<u64>.Some(102u64)
    assert merge_next(mut by) == Option<u64>.Some(103u64)
    assert merge_next(mut by) == Option<u64>.None

    let free = merge<u64, Wheel, Start, Wheel, Start>(
        move Start { next: 1, end: 4, add: 100 },
        move Start { next: 2, end: 5, add: 100 },
    )
    assert merge_next(mut free) == Option<u64>.Some(101u64)
    assert merge_next(mut free) == Option<u64>.Some(102u64)
    assert merge_next(mut free) == Option<u64>.Some(102u64)
    assert merge_next(mut free) == Option<u64>.Some(103u64)
    assert merge_next(mut free) == Option<u64>.Some(103u64)
    assert merge_next(mut free) == Option<u64>.Some(104u64)
    assert merge_next(mut free) == Option<u64>.None

    let method = merge_2<u64, Wheel, Wheel, Start>(move Wheel { next: 1, end: 3 }, move Start { next: 2, end: 4, add: 100 })
    assert merge_next(mut method) == Option<u64>.Some(1u64)
    assert merge_next(mut method) == Option<u64>.Some(2u64)
    assert merge_next(mut method) == Option<u64>.Some(102u64)
    assert merge_next(mut method) == Option<u64>.Some(103u64)
    assert merge_next(mut method) == Option<u64>.None
}

test "merge join constructor stores converted fused inputs" {
    let joined: MergeBy<Wheel, Wheel, MergeFuncLR<fn(u64, u64) -> Ext_std__cmp__Ordering, Ext_std__cmp__Ordering>, u64, u64> = merge_join_by(
        move Start { next: 1, end: 4, add: 100 },
        move Start { next: 2, end: 4, add: 100 },
        join_cmp(),
    )
    let left_start = match joined.left.iter.iter {
        .Some(w) => w.next,
        .None => 0u64,
    }
    assert left_start == 101u64
    let joined_right: MergeBy<Wheel, Wheel, MergeFuncLR<fn(u64, u64) -> Ext_std__cmp__Ordering, Ext_std__cmp__Ordering>, u64, u64> = merge_join_by_2(
        move Wheel { next: 101, end: 104 },
        move Start { next: 2, end: 4, add: 100 },
        join_cmp(),
    )
    let right_start = match joined_right.right.iter.iter {
        .Some(w) => w.next,
        .None => 0u64,
    }
    assert right_start == 102u64
}
'''
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=2 executed=2 passed=2 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
