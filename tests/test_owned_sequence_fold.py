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

STANDALONE = r'''
use std::collections::{LinkedList, VecDeque};
pub struct Token { pub tag: u64, pub payload: Vec<u64> }
pub fn drain_queue<T, B, F>(q: VecDeque<T>, init: B, f: F) -> B where F: FnMut(B, T) -> B { q.into_iter().fold(init, f) }
pub fn drain_linked<T, B, F>(q: LinkedList<T>, init: B, f: F) -> B where F: FnMut(B, T) -> B { q.into_iter().fold(init, f) }
pub fn queue_affine() -> u64 {
    let mut q = VecDeque::new();
    q.push_back(Token { tag: 1, payload: vec![10] });
    q.push_front(Token { tag: 2, payload: vec![20] });
    drain_queue(q, 0, |acc, x| acc * 100000 + x.tag * 100 + x.payload[0])
}
pub fn linked_affine() -> u64 {
    let mut q = LinkedList::new();
    q.push_back(Token { tag: 1, payload: vec![10] });
    q.push_front(Token { tag: 2, payload: vec![20] });
    drain_linked(q, 0, |acc, x| acc * 100000 + x.tag * 100 + x.payload[0])
}
pub fn mut_borrow<'a>(q: VecDeque<&'a mut u64>) -> u64 { q.into_iter().fold(0, |a, x| a + *x) }
'''

FUSE_NEGATIVE = r'''
use std::iter::Fuse;
pub fn fold_ref<'a, I, B, F>(x: Fuse<&'a mut I>, init: B, f: F) -> B
where I: Iterator, F: FnMut(B, I::Item) -> B {
    x.fold(init, f)
}
'''

REAL_ORACLE = r'''
use itertools::{multipeek, peek_nth};

struct Wheel { next: u64, end: u64 }
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else { let out = self.next; self.next += 1; Some(out) }
    }
    fn fold<B, F>(self, init: B, mut f: F) -> B where F: FnMut(B, u64) -> B {
        if self.next >= self.end { init } else { f(init, self.next * 100) }
    }
}

struct Base { next: u64, end: u64 }
impl Iterator for Base {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else { let out = self.next; self.next += 1; Some(out) }
    }
}

fn main() {
    let mut it = peek_nth(Wheel { next: 2, end: 5 });
    assert_eq!(it.peek_nth(0), Some(&2));
    println!("override:{}", it.fold(0u64, |acc, x| acc * 1000 + x));

    let mut it = peek_nth(Base { next: 2, end: 5 });
    assert_eq!(it.peek_nth(0), Some(&2));
    println!("default:{}", it.fold(0u64, |acc, x| acc * 1000 + x));

    let mut it = peek_nth(Base { next: 2, end: 3 });
    assert_eq!(it.peek_nth(0), Some(&2));
    assert_eq!(it.peek_nth(1), None);
    println!("exhausted:{}", it.fold(0u64, |acc, x| acc * 1000 + x));

    let it = peek_nth(Base { next: 2, end: 2 });
    println!("empty:{}", it.fold(7u64, |acc, x| acc * 1000 + x));

    let mut it = multipeek(Wheel { next: 2, end: 5 });
    assert_eq!(it.peek(), Some(&2));
    println!("multi_override:{}", it.fold(0u64, |acc, x| acc * 1000 + x));

    let mut it = multipeek(Base { next: 2, end: 5 });
    assert_eq!(it.peek(), Some(&2));
    println!("multi_default:{}", it.fold(0u64, |acc, x| acc * 1000 + x));
}
'''

REAL_WITNESS = r'''

pub struct Wheel { next: u64, end: u64 }
pub struct Base { next: u64, end: u64 }

impl BaTrait_std_iter_Iterator<u64> for Wheel {
    fn item_eq(arg0: u64, arg1: u64) -> bool { arg0 == arg1 }
    fn item_ne(arg0: u64, arg1: u64) -> bool { arg0 != arg1 }
    fn count(move arg0: Self) -> u64 { arg0.end - arg0.next }
    fn item_clone(arg0: u64) -> u64 { arg0 }
    fn item_cmp(arg0: u64, arg1: u64) -> Ext_std__cmp__Ordering {
        if arg0 < arg1 { Ext_std__cmp__Ordering.Less } else if arg0 > arg1 { Ext_std__cmp__Ordering.Greater } else { Ext_std__cmp__Ordering.Equal }
    }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<u64> {
        let out: Vec<u64> = []
        while arg0.next < arg0.end {
            out.push(arg0.next)
            arg0.next += 1
        }
        out
    }
    fn item_lt(arg0: u64, arg1: u64) -> bool { arg0 < arg1 }
    fn last(move arg0: Self) -> Option<u64> {
        if arg0.next >= arg0.end { Option<u64>.None } else { Option<u64>.Some(arg0.end - 1) }
    }
    fn next(mut arg0: Self) -> Option<u64> {
        if arg0.next >= arg0.end {
            Option<u64>.None
        } else {
            let out = arg0.next
            arg0.next += 1
            Option<u64>.Some(out)
        }
    }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<u64> {
        let advanced = arg0.next.saturating_add(arg1)
        if advanced < arg0.end { arg0.next = advanced } else { arg0.next = arg0.end }
        if arg0.next >= arg0.end {
            Option<u64>.None
        } else {
            let out = arg0.next
            arg0.next += 1
            Option<u64>.Some(out)
        }
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let n = arg0.end - arg0.next
        (n, Option<u64>.Some(n))
    }
}

impl BaTrait_std_iter_Iterator<u64> for Base {
    fn item_eq(arg0: u64, arg1: u64) -> bool { arg0 == arg1 }
    fn item_ne(arg0: u64, arg1: u64) -> bool { arg0 != arg1 }
    fn count(move arg0: Self) -> u64 { arg0.end - arg0.next }
    fn item_clone(arg0: u64) -> u64 { arg0 }
    fn item_cmp(arg0: u64, arg1: u64) -> Ext_std__cmp__Ordering {
        if arg0 < arg1 { Ext_std__cmp__Ordering.Less } else if arg0 > arg1 { Ext_std__cmp__Ordering.Greater } else { Ext_std__cmp__Ordering.Equal }
    }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<u64> {
        let out: Vec<u64> = []
        while arg0.next < arg0.end {
            out.push(arg0.next)
            arg0.next += 1
        }
        out
    }
    fn item_lt(arg0: u64, arg1: u64) -> bool { arg0 < arg1 }
    fn last(move arg0: Self) -> Option<u64> {
        if arg0.next >= arg0.end { Option<u64>.None } else { Option<u64>.Some(arg0.end - 1) }
    }
    fn next(mut arg0: Self) -> Option<u64> {
        if arg0.next >= arg0.end {
            Option<u64>.None
        } else {
            let out = arg0.next
            arg0.next += 1
            Option<u64>.Some(out)
        }
    }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<u64> {
        let advanced = arg0.next.saturating_add(arg1)
        if advanced < arg0.end { arg0.next = advanced } else { arg0.next = arg0.end }
        if arg0.next >= arg0.end {
            Option<u64>.None
        } else {
            let out = arg0.next
            arg0.next += 1
            Option<u64>.Some(out)
        }
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let n = arg0.end - arg0.next
        (n, Option<u64>.Some(n))
    }
}

impl BaIteratorFold<u64, u64> for Wheel {
    fn fold(move iter: Self, move init: u64, f: (move u64, move u64) -> u64) -> u64 {
        if iter.next >= iter.end {
            init
        } else {
            f(move init, iter.next * 100)
        }
    }
}

impl BaIteratorFold<u64, u64> for Base {
    fn fold(move iter: Self, move init: u64, f: (move u64, move u64) -> u64) -> u64 {
        let state = iter
        let acc = init
        while state.next < state.end {
            let item = state.next
            state.next += 1
            acc = f(move acc, move item)
        }
        acc
    }
}

fn wheel_case() -> u64 {
    let p = PeekNth<Wheel, u64> { iter: Ext_std__iter__Fuse<Wheel> { iter: Option<Wheel>.Some(Wheel { next: 3, end: 5 }) }, buf: [2u64] }
    peek_nth__PeekNth_I__fold<u64, Wheel, u64>(move p, move 0, { (move acc: u64, move x: u64) -> u64 => acc * 1000 + x })
}

fn base_case() -> u64 {
    let p = PeekNth<Base, u64> { iter: Ext_std__iter__Fuse<Base> { iter: Option<Base>.Some(Base { next: 3, end: 5 }) }, buf: [2u64] }
    peek_nth__PeekNth_I__fold<u64, Base, u64>(move p, move 0, { (move acc: u64, move x: u64) -> u64 => acc * 1000 + x })
}

fn exhausted_case() -> u64 {
    let p = PeekNth<Base, u64> { iter: Ext_std__iter__Fuse<Base> { iter: Option<Base>.None }, buf: [2u64] }
    peek_nth__PeekNth_I__fold<u64, Base, u64>(move p, move 0, { (move acc: u64, move x: u64) -> u64 => acc * 1000 + x })
}

fn empty_case() -> u64 {
    let p = PeekNth<Base, u64> { iter: Ext_std__iter__Fuse<Base> { iter: Option<Base>.Some(Base { next: 2, end: 2 }) }, buf: [] }
    peek_nth__PeekNth_I__fold<u64, Base, u64>(move p, move 7, { (move acc: u64, move x: u64) -> u64 => acc * 1000 + x })
}

test "peek nth fold buffer fuse override and default" {
    assert wheel_case() == 2300
    assert base_case() == 2003004
    assert exhausted_case() == 2
    assert empty_case() == 7
}

fn wheel_multi_case() -> u64 {
    let p = MultiPeek<Wheel, u64> { iter: Ext_std__iter__Fuse<Wheel> { iter: Option<Wheel>.Some(Wheel { next: 3, end: 5 }) }, buf: [2u64], index: 1 }
    multipeek_impl__MultiPeek_I__fold<u64, Wheel, u64>(move p, move 0, { (move acc: u64, move x: u64) -> u64 => acc * 1000 + x })
}

fn base_multi_case() -> u64 {
    let p = MultiPeek<Base, u64> { iter: Ext_std__iter__Fuse<Base> { iter: Option<Base>.Some(Base { next: 3, end: 5 }) }, buf: [2u64], index: 1 }
    multipeek_impl__MultiPeek_I__fold<u64, Base, u64>(move p, move 0, { (move acc: u64, move x: u64) -> u64 => acc * 1000 + x })
}

test "multipeek fold buffer fuse override and default" {
    assert wheel_multi_case() == 2300
    assert base_multi_case() == 2003004
}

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
class OwnedSequenceFold(unittest.TestCase):
    def test_affine_vecdeque_and_linked_list_into_iter(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "sequences.rs"
            source.write_text(STANDALONE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(STANDALONE + '\nfn main() { println!("{}:{}", queue_affine(), linked_affine()); }\n')
            oracle_bin = root / "oracle-bin"
            compiled = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle_source, "-o", oracle_bin],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            oracle = subprocess.run([oracle_bin], capture_output=True, text=True)
            self.assertEqual(oracle.stdout.strip(), "22000110:22000110")

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in ["drain_queue", "drain_linked", "queue_affine", "linked_affine"]:
                self.assertIsNone(items[name]["todo"])
            self.assertEqual(items["mut_borrow"]["todo"], "owned collection iteration with borrowed elements")

            test = port / "sequence_test.blood"
            test.write_text(r'''namespace baport

test "owned vecdeque and linked list fold affine" {
    assert queue_affine() == 22000110u64
    assert linked_affine() == 22000110u64
    let q: Vec<Token> = [Token { tag: 2, payload: [20u64] }, Token { tag: 1, payload: [10u64] }]
    assert drain_queue<Token, u64>(move q, move 0, { (move acc: u64, move x: Token) -> u64 => acc * 100000 + x.tag * 100 + x.payload[0] }) == 22000110u64
    let l: Vec<Token> = [Token { tag: 2, payload: [20u64] }, Token { tag: 1, payload: [10u64] }]
    assert drain_linked<Token, u64>(move l, move 0, { (move acc: u64, move x: Token) -> u64 => acc * 100000 + x.tag * 100 + x.payload[0] }) == 22000110u64
}
''')
            native, check = native_and_check(port)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

            negative = root / "fuseref.rs"
            negative.write_text(FUSE_NEGATIVE)
            negative_port = root / "fuseref-port"
            translated = subprocess.run([*CLI, negative, negative_port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((negative_port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertEqual(items["fold_ref"]["todo"], "borrowed generic argument &mut I")

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_peek_nth_and_multipeek_fold_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="peekfold-oracle"\nversion="0.1.0"\nedition="2021"\n'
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
            self.assertEqual(rows, {
                "override": "2300",
                "default": "2003004",
                "exhausted": "2",
                "empty": "7",
                "multi_override": "2300",
                "multi_default": "2003004",
            })

            port = root / "port"
            translated = subprocess.run(
                [*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["<peek_nth::PeekNth<I> as std::iter::Iterator>::fold"]["todo"])
            self.assertIsNone(items["<multipeek_impl::MultiPeek<I> as std::iter::Iterator>::fold"]["todo"])

            test = port / "peekfold_test.blood"
            test.write_text("namespace baport\n" + REAL_WITNESS)
            native, check = native_and_check(port)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=2 executed=2 passed=2 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
