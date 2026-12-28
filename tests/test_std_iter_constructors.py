import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
CHECKOUT = Path(os.environ["BA_ITERTOOLS_CHECKOUT"]) if os.environ.get("BA_ITERTOOLS_CHECKOUT") else next(
    (candidate for candidate in [ROOT.parent / "clones" / "itertools", Path("/home/ubuntu/repos/clones/itertools")] if (candidate / "Cargo.toml").is_file()),
    ROOT.parent / "clones" / "itertools",
)

REAL_ORACLE = r'''
use itertools::{chain, cloned};

struct In { tag: u64 }
struct It { tag: u64, done: bool }
impl Iterator for It {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.done { None } else { self.done = true; Some(self.tag) }
    }
}
impl IntoIterator for In {
    type Item = u64;
    type IntoIter = It;
    fn into_iter(self) -> It {
        It { tag: self.tag + 100, done: false }
    }
}

fn main() {
    let chained: Vec<u64> = chain(In { tag: 1 }, In { tag: 2 }).collect();
    println!("chain:{}:{}", chained[0], chained[1]);
    let cloned_values: Vec<u64> = cloned(&[3u64, 4]).collect();
    println!("cloned:{}:{}", cloned_values[0], cloned_values[1]);
}
'''

REAL_WITNESS = r'''

pub struct LeftIn { tag: u64 }
pub struct RightIn { tag: u64 }
pub struct LeftIt { tag: u64, done: bool }
pub struct RightIt { tag: u64, done: bool }

impl BaTrait_std_iter_Iterator<u64> for LeftIt {
    fn count(move arg0: Self) -> u64 { if arg0.done { 0 } else { 1 } }
    fn item_clone(arg0: u64) -> u64 { arg0 }
    fn item_cmp(arg0: u64, arg1: u64) -> Ext_std__cmp__Ordering {
        if arg0 < arg1 { Ext_std__cmp__Ordering.Less } else if arg0 > arg1 { Ext_std__cmp__Ordering.Greater } else { Ext_std__cmp__Ordering.Equal }
    }
    fn item_eq(arg0: u64, arg1: u64) -> bool { arg0 == arg1 }
    fn item_ne(arg0: u64, arg1: u64) -> bool { arg0 != arg1 }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<u64> { [arg0.tag] }
    fn item_lt(arg0: u64, arg1: u64) -> bool { arg0 < arg1 }
    fn last(move arg0: Self) -> Option<u64> { if arg0.done { Option<u64>.None } else { Option<u64>.Some(arg0.tag) } }
    fn next(mut arg0: Self) -> Option<u64> {
        if arg0.done {
            Option<u64>.None
        } else {
            arg0.done = true
            Option<u64>.Some(arg0.tag)
        }
    }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<u64> {
        if arg1 > 0 { arg0.done = true }
        BaTrait_std_iter_Iterator.next(mut arg0)
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let n: u64 = if arg0.done { 0 } else { 1 }
        (n, Option<u64>.Some(n))
    }
}

impl BaTrait_std_iter_Iterator<u64> for RightIt {
    fn count(move arg0: Self) -> u64 { if arg0.done { 0 } else { 1 } }
    fn item_clone(arg0: u64) -> u64 { arg0 }
    fn item_cmp(arg0: u64, arg1: u64) -> Ext_std__cmp__Ordering {
        if arg0 < arg1 { Ext_std__cmp__Ordering.Less } else if arg0 > arg1 { Ext_std__cmp__Ordering.Greater } else { Ext_std__cmp__Ordering.Equal }
    }
    fn item_eq(arg0: u64, arg1: u64) -> bool { arg0 == arg1 }
    fn item_ne(arg0: u64, arg1: u64) -> bool { arg0 != arg1 }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<u64> { [arg0.tag] }
    fn item_lt(arg0: u64, arg1: u64) -> bool { arg0 < arg1 }
    fn last(move arg0: Self) -> Option<u64> { if arg0.done { Option<u64>.None } else { Option<u64>.Some(arg0.tag) } }
    fn next(mut arg0: Self) -> Option<u64> {
        if arg0.done {
            Option<u64>.None
        } else {
            arg0.done = true
            Option<u64>.Some(arg0.tag)
        }
    }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<u64> {
        if arg1 > 0 { arg0.done = true }
        BaTrait_std_iter_Iterator.next(mut arg0)
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let n: u64 = if arg0.done { 0 } else { 1 }
        (n, Option<u64>.Some(n))
    }
}

impl BaTrait_std_iter_IntoIterator<u64, LeftIt> for LeftIn {
    fn into_iter(move arg0: Self) -> LeftIt { LeftIt { tag: arg0.tag + 100, done: false } }
    fn into_iter_intersperse(move arg0: LeftIt, move arg1: u64) -> IntersperseWith<LeftIt, IntersperseElementSimple<u64>, u64> {
        IntersperseWith<LeftIt, IntersperseElementSimple<u64>, u64> {
            element: IntersperseElementSimple<u64> { field0: arg1 },
            iter: Ext_std__iter__Fuse<LeftIt> { iter: Option<LeftIt>.Some(arg0) },
            peek: Option<Option<u64>>.None,
        }
    }
    fn into_iter_join(mut arg0: LeftIt, sep: str) -> str { assert false }
    fn into_iter_max(move arg0: LeftIt) -> Option<u64> { if arg0.done { Option<u64>.None } else { Option<u64>.Some(arg0.tag) } }
    fn into_iter_min(move arg0: LeftIt) -> Option<u64> { if arg0.done { Option<u64>.None } else { Option<u64>.Some(arg0.tag) } }
    fn into_iter_next(mut arg0: LeftIt) -> Option<u64> { BaTrait_std_iter_Iterator.next(mut arg0) }
    fn into_iter_rev(move arg0: LeftIt) -> Ext_std__iter__Rev<LeftIt> { Ext_std__iter__Rev<LeftIt> { iter: arg0 } }
    fn into_iter_sorted(move arg0: LeftIt) -> Vec<u64> { if arg0.done { [] } else { [arg0.tag] } }
    fn into_iter_sorted_unstable(move arg0: LeftIt) -> Vec<u64> { if arg0.done { [] } else { [arg0.tag] } }
}

impl BaTrait_std_iter_IntoIterator<u64, RightIt> for RightIn {
    fn into_iter(move arg0: Self) -> RightIt { RightIt { tag: arg0.tag + 100, done: false } }
    fn into_iter_intersperse(move arg0: RightIt, move arg1: u64) -> IntersperseWith<RightIt, IntersperseElementSimple<u64>, u64> {
        IntersperseWith<RightIt, IntersperseElementSimple<u64>, u64> {
            element: IntersperseElementSimple<u64> { field0: arg1 },
            iter: Ext_std__iter__Fuse<RightIt> { iter: Option<RightIt>.Some(arg0) },
            peek: Option<Option<u64>>.None,
        }
    }
    fn into_iter_join(mut arg0: RightIt, sep: str) -> str { assert false }
    fn into_iter_max(move arg0: RightIt) -> Option<u64> { if arg0.done { Option<u64>.None } else { Option<u64>.Some(arg0.tag) } }
    fn into_iter_min(move arg0: RightIt) -> Option<u64> { if arg0.done { Option<u64>.None } else { Option<u64>.Some(arg0.tag) } }
    fn into_iter_next(mut arg0: RightIt) -> Option<u64> { BaTrait_std_iter_Iterator.next(mut arg0) }
    fn into_iter_rev(move arg0: RightIt) -> Ext_std__iter__Rev<RightIt> { Ext_std__iter__Rev<RightIt> { iter: arg0 } }
    fn into_iter_sorted(move arg0: RightIt) -> Vec<u64> { if arg0.done { [] } else { [arg0.tag] } }
    fn into_iter_sorted_unstable(move arg0: RightIt) -> Vec<u64> { if arg0.done { [] } else { [arg0.tag] } }
}

fn left_tag(move c: Ext_std__iter__Chain<LeftIt, RightIt>) -> u64 {
    match move c.a {
        .Some(x) => x.tag,
        .None => assert false,
    }
}

fn right_tag(move c: Ext_std__iter__Chain<LeftIt, RightIt>) -> u64 {
    match move c.b {
        .Some(x) => x.tag,
        .None => assert false,
    }
}

fn direct_chain_tags() -> u64 {
    let c = chain<u64, LeftIt, LeftIn, RightIt, RightIn>(move LeftIn { tag: 1 }, move RightIn { tag: 2 })
    let left = match move c.a {
        .Some(x) => x.tag,
        .None => assert false,
    }
    let right = match move c.b {
        .Some(x) => x.tag,
        .None => assert false,
    }
    left * 1000 + right
}

fn direct_cloned_tag() -> u64 {
    let c = cloned<RightIt, RightIn, u64>(move RightIn { tag: 7 })
    c.it.tag
}

fn chain_caller_tags() -> u64 {
    let c = chain(move LeftIn { tag: 3 }, move RightIn { tag: 4 })
    let left = match move c.a {
        .Some(x) => x.tag,
        .None => assert false,
    }
    let right = match move c.b {
        .Some(x) => x.tag,
        .None => assert false,
    }
    left * 1000 + right
}

fn cloned_caller_tag() -> u64 {
    let c = cloned(move RightIn { tag: 9 })
    c.it.tag
}

test "std chain and cloned constructors store converted iterators" {
    assert direct_chain_tags() == 101102
    assert direct_cloned_tag() == 107
    assert chain_caller_tags() == 103104
    assert cloned_caller_tag() == 109
}
'''

ZIP_NEGATIVE = r'''
use std::iter::Zip;
pub fn zip_generic<I, J>(i: I, j: J) -> Zip<I::IntoIter, J::IntoIter>
where
    I: IntoIterator,
    J: IntoIterator,
{
    i.into_iter().zip(j)
}
'''

LOCAL_CHAIN = r'''
pub trait LocalChain {
    fn chain(self, other: u64) -> u64;
}
impl LocalChain for u64 {
    fn chain(self, other: u64) -> u64 { self * 10 + other }
}
pub fn local_chain() -> u64 { 1u64.chain(2) }
'''


def installed():
    return shutil.which("blood") and shutil.which("rustup")


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


def native_and_check(port):
    env = blood_env()
    for db in [port / "native-db", port / "check-db"]:
        shutil.rmtree(db, ignore_errors=True)
    native = subprocess.run(
        ["blood", "test", "--engine", "native", "--db", port / "native-db"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    check = subprocess.run(
        ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    return native, check


@unittest.skipUnless(installed(), "requires Blood and rustup")
class StdIterConstructors(unittest.TestCase):
    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_chain_and_cloned_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="std-ctor-oracle"\nversion="0.1.0"\nedition="2021"\n'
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
            rows = dict(line.split(":", 1) for line in oracle_run.stdout.splitlines())
            self.assertEqual(rows, {"chain": "101:102", "cloned": "3:4"})

            port = root / "port"
            translated = subprocess.run(
                [*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["free::chain"]["todo"])
            self.assertIsNone(items["free::cloned"]["todo"])
            self.assertEqual(items["free::zip"]["todo"], "generic trait operation")

            test = port / "ctor_test.blood"
            test.write_text("namespace baport\n" + REAL_WITNESS)
            native, check = native_and_check(port)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    def test_zip_stays_conservative_and_same_named_local_chain_is_user_code(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            zip_source = root / "zip.rs"
            zip_source.write_text(ZIP_NEGATIVE)
            zip_port = root / "zip-port"
            translated = subprocess.run([*CLI, zip_source, zip_port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((zip_port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(items["zip_generic"]["todo"], "generic trait operation")

            local_source = root / "local.rs"
            local_source.write_text(LOCAL_CHAIN)
            local_port = root / "local-port"
            translated = subprocess.run([*CLI, local_source, local_port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((local_port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["local_chain"]["todo"])
            self.assertIsNone(items["<u64 as LocalChain>::chain"]["todo"])
            test = local_port / "local_test.blood"
            test.write_text('namespace baport\n\ntest "same named local chain remains user code" {\n    assert local_chain() == 12\n}\n')
            native, check = native_and_check(local_port)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
