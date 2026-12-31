"""Tail reductions must share the reducer and dispatch the remaining iterator's fold."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_peekable_clone import CHECKOUT, CLI, REAL_WITNESS, TOOLCHAIN, installed, run_native_and_check

# Includes exhausted inputs, unpaired tails on both sides, equal items, and
# calls following a partial read. A long tail folds in reverse order.
CASES = [
    (0, 0, 0, 0, 0), (0, 0, 2, 6, 0), (2, 6, 0, 0, 0),
    (2, 5, 2, 5, 0), (1, 5, 3, 7, 0), (3, 7, 1, 5, 0),
    (1, 10, 4, 6, 1), (4, 6, 1, 10, 1), (0, 1, 0, 1, 2),
]

ORACLE = r'''
use itertools::{EitherOrBoth, Itertools};
struct Wheel { next: u64, end: u64 }
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.next >= self.end { return None }
        self.next += 1;
        Some(self.next - 1)
    }
    fn fold<B, F: FnMut(B, u64) -> B>(self, seed: B, f: F) -> B {
        let rest = self.next..self.end;
        if self.end >= 8 { rest.rev().fold(seed, f) } else { rest.fold(seed, f) }
    }
}
fn run(a: u64, b: u64, c: u64, d: u64, skip: u64) -> u64 {
    let mut it = Wheel { next: a, end: b }
        .merge_join_by(Wheel { next: c, end: d }, |x, y| x.cmp(y));
    for _ in 0..skip { it.next(); }
    let mut n = 0;
    it.fold(7, |acc, item| {
        n += 1;
        let x = match item {
            EitherOrBoth::Left(a) => 100 + a,
            EitherOrBoth::Right(b) => 200 + b,
            EitherOrBoth::Both(a, b) => 300 + 11 * a + b,
        };
        (31 * acc + n * x) % 1000003
    })
}
'''

WITNESS = r'''
impl BaIteratorFold<u64> for Wheel {
    fn begin(move iter: Self) -> BaFoldCursor<Self, u64> {
        if iter.end < 8 { return BaFoldCursor<Self, u64> { source: [move iter], items: [] } }
        let items: Vec<u64> = []
        for i in iter.next..iter.end { items.push(i) }
        BaFoldCursor<Self, u64> { source: [], items: items }
    }
    fn step(mut cursor: BaFoldCursor<Self, u64>) -> Option<u64> {
        if cursor.source.len() == 0 { cursor.items.try_pop() } else { wheel_step(mut cursor.source[0]) }
    }
}

pub struct Compare {}
impl BaFnMutRR<u64, u64, Ext_std__cmp__Ordering> for Compare {
    fn invoke(mut this: Self, arg0: u64, arg1: u64) -> Ext_std__cmp__Ordering {
        if arg0 < arg1 { .Less } else if arg0 > arg1 { .Greater } else { .Equal }
    }
}
impl BaTrait_merge_join_OrderingOrBool<u64, u64, EitherOrBoth<u64, u64>> for MergeFuncLR<Compare, Ext_std__cmp__Ordering> {
    fn left_L_R(move arg0: u64) -> EitherOrBoth<u64, u64> {
        merge_join__MergeFuncLR_F__std__cmp__Ordering__left<u64, u64, Compare>(move arg0)
    }
    fn right_L_R(move arg0: u64) -> EitherOrBoth<u64, u64> {
        merge_join__MergeFuncLR_F__std__cmp__Ordering__right<u64, u64, Compare>(move arg0)
    }
    fn merge_L_R(mut arg0: Self, move arg1: u64, move arg2: u64) -> (Option<Ext_either__Either<u64, u64>>, EitherOrBoth<u64, u64>) {
        merge_join__MergeFuncLR_F__std__cmp__Ordering__merge(mut arg0, move arg1, move arg2)
    }
    fn size_hint_L_R(move arg0: (u64, Option<u64>), move arg1: (u64, Option<u64>)) -> (u64, Option<u64>) {
        merge_join__MergeFuncLR_F__std__cmp__Ordering__size_hint<u64, u64, Compare>(arg0, arg1)
    }
}

pub struct Reducer { n: u64 }
impl BaFnMutVV<u64, EitherOrBoth<u64, u64>, u64> for Reducer {
    fn invoke(mut this: Self, move arg0: u64, move arg1: EitherOrBoth<u64, u64>) -> u64 {
        this.n += 1
        let x: u64 = match move arg1 {
            .Left { field0: a } => 100 + a,
            .Right { field0: b } => 200 + b,
            .Both { field0: a, field1: b } => 300 + 11 * a + b,
        }
        (31 * arg0 + this.n * x) % 1000003
    }
}

fn wheel(a: u64, b: u64) -> PutBack<Ext_std__iter__Fuse<Wheel>, u64> {
    let fused = Ext_std__iter__Fuse<Wheel> { iter: .Some(Wheel { next: a, end: b }) }
    PutBack<Ext_std__iter__Fuse<Wheel>, u64> { top: .None, iter: fused }
}

fn joined(a: u64, b: u64, c: u64, d: u64, skip: u64) -> u64 {
    let it = MergeBy<Wheel, Wheel, MergeFuncLR<Compare, Ext_std__cmp__Ordering>, u64, u64> {
        left: wheel(a, b), right: wheel(c, d),
        cmp_fn: MergeFuncLR<Compare, Ext_std__cmp__Ordering> { field0: Compare {}, field1: () },
    }
    for i in 0u64..skip {
        let ignored: Option<EitherOrBoth<u64, u64>> = merge_join__MergeBy_I__J__F__next<u64, Wheel, u64, Wheel, EitherOrBoth<u64, u64>, MergeFuncLR<Compare, Ext_std__cmp__Ordering>>(mut it)
    }
    merge_join__MergeBy_I__J__F__fold<u64, Wheel, u64, Wheel, EitherOrBoth<u64, u64>, MergeFuncLR<Compare, Ext_std__cmp__Ordering>, u64, Reducer>(move it, move 7u64, move Reducer { n: 0 })
}
'''


ADAPTOR = r'''
pub trait Cast<T> {
    type Out;
    fn cast(x: T) -> Self::Out;
}
pub struct Rest<I> { pub inner: I }
impl<I: Iterator> Iterator for Rest<I> {
    type Item = I::Item;
    fn next(&mut self) -> Option<I::Item> { self.inner.next() }
    fn fold<B, G: FnMut(B, I::Item) -> B>(self, seed: B, f: G) -> B {
        self.inner.fold(seed, f)
    }
}
pub fn borrowed<I: Iterator, P: Cast<I::Item>, B, G: FnMut(B, P::Out) -> B>(
    tail: Rest<std::iter::Fuse<I>>, seed: B, mut f: G,
) -> B {
    tail.fold(seed, |acc, x| f(acc, P::cast(x)))
}
pub fn moved<I: Iterator, P: Cast<I::Item>, B, G: FnMut(B, P::Out) -> B>(
    tail: Rest<std::iter::Fuse<I>>, seed: B, mut f: G,
) -> B {
    tail.fold(seed, move |acc, x| f(acc, P::cast(x)))
}
pub fn projected<I: Iterator, P: Cast<I::Item>, B, G: FnMut(B, P::Out) -> B>(
    tail: Rest<std::iter::Fuse<I>>, seed: B, mut pair: (G, u64),
) -> B {
    tail.fold(seed, |acc, x| (pair.0)(acc, P::cast(x)))
}
'''


@unittest.skipUnless(installed(), "requires Blood and rustup")
class MergeFold(unittest.TestCase):
    def test_only_direct_borrow_of_reducer(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, port = root / "tail.rs", root / "port"
            source.write_text(ADAPTOR)
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stderr)
            items = {f["name"]: f["todo"] for f in json.loads((port / "translation.json").read_text())["functions"]}
            self.assertIsNone(items["borrowed"], items)
            self.assertEqual(items["moved"], "unsupported closure capture")
            self.assertEqual(items["projected"], "unsupported closure capture")
            check = subprocess.run(["blood", "check", "--all-errors"], cwd=port, capture_output=True, text=True)
            self.assertEqual(check.returncode, 0, (check.stdout + check.stderr)[:4000])

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_merge_join_fold(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="merge-fold-oracle"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nitertools={{path={json.dumps(str(CHECKOUT.resolve()))}}}\n'
            )
            calls = [", ".join(map(str, case)) for case in CASES]
            (root / "src/main.rs").write_text(ORACLE + "\nfn main() {\n"
                + "".join(f'    println!("{{}}", run({args}));\n' for args in calls) + "}\n")
            oracle = subprocess.run(["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                                    cwd=root, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            port = root / "port"
            translated = subprocess.run([*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stderr)
            items = {f["name"]: f for f in json.loads((port / "translation.json").read_text())["functions"]}
            self.assertIsNone(items["merge_join__MergeBy_I__J__F__fold"]["todo"])
            test = port / "merge_fold_test.blood"
            checks = [f"    assert joined({args}) == {value}u64" for args, value in
                      zip(calls, oracle.stdout.split(), strict=True)]
            checks += [
                "    let done = Ext_std__iter__Fuse<Wheel> { iter: .None }",
                "    let seed = baIteratorFold<u64, Ext_std__iter__Fuse<Wheel>, u64>(move done, move 9u64, "
                "{ (move a: u64, move v: u64) -> u64 => a + v + 1 })",
                "    assert seed == 9u64",
            ]
            test.write_text("namespace baport\n" + REAL_WITNESS + WITNESS
                            + '\ntest "merge fold" {\n' + "\n".join(checks) + "\n}\n")
            native, check = run_native_and_check(port, test)
            self.assertEqual(check.returncode, 0, (check.stdout + check.stderr)[:4000])
            self.assertEqual(native.returncode, 0, (native.stdout + native.stderr)[:4000])
            self.assertIn("passed=1 failed=0 skipped=0 refused=0", native.stdout)


if __name__ == "__main__":
    unittest.main()
