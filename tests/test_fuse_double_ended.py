import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from test_rev_nth_back import ITERTOOLS_WITNESS, CHECKOUT, CLI, TOOLCHAIN, blood_env

STANDALONE = r'''
#![feature(iter_advance_by)]
pub struct Wrap<I> { iter: std::iter::Fuse<I> }
pub fn make<I: Iterator>(it: I) -> Wrap<I> { Wrap { iter: it.fuse() } }
impl<I: Iterator> Iterator for Wrap<I> {
    type Item = I::Item;
    fn next(&mut self) -> Option<Self::Item> { self.iter.next() }
}
impl<I: DoubleEndedIterator + ExactSizeIterator> DoubleEndedIterator for Wrap<I> {
    fn next_back(&mut self) -> Option<Self::Item> {
        if self.iter.len() > 0 { self.iter.next_back() } else { None }
    }
}
impl<I: DoubleEndedIterator + ExactSizeIterator> Wrap<I> {
    fn indirect(&mut self) -> Option<<I as Iterator>::Item> {
        let borrow = &mut self.iter;
        borrow.next_back()
    }
}
pub struct Smart<T>(pub T);
impl<T> std::ops::Deref for Smart<T> {
    type Target = T;
    fn deref(&self) -> &T { &self.0 }
}
impl<T> std::ops::DerefMut for Smart<T> {
    fn deref_mut(&mut self) -> &mut T { &mut self.0 }
}
pub fn through_smart<I>(x: &mut Smart<std::iter::Fuse<I>>) -> Option<I::Item>
where I: DoubleEndedIterator + ExactSizeIterator {
    x.next_back()
}
pub struct LocalWheel { next: u64, end: u64 }
impl Iterator for LocalWheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else { let out = self.next; self.next += 1; Some(out) }
    }
}
impl DoubleEndedIterator for LocalWheel {
    fn next_back(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else { self.end -= 1; Some(self.end) }
    }
}
impl ExactSizeIterator for LocalWheel {
    fn len(&self) -> usize { (self.end - self.next) as usize }
}

pub struct OddWheel { next: u64, end: u64 }
impl Iterator for OddWheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else { let out = self.next; self.next += 1; Some(out) }
    }
}
impl DoubleEndedIterator for OddWheel {
    fn next_back(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else { self.end -= 1; Some(self.end) }
    }
}
impl ExactSizeIterator for OddWheel {
    fn len(&self) -> usize { 0 }
}

pub fn concrete_probe() -> u64 {
    let mut x = (LocalWheel { next: 0, end: 4 }).fuse();
    let first_len = x.len() as u64;
    let back = x.next_back().unwrap_or(99);
    let remaining_len = x.len() as u64;
    let front = x.next().unwrap_or(99);
    first_len * 1000 + back * 100 + remaining_len * 10 + front
}
pub fn external_probe() -> u64 {
    let mut x = [1u64, 2, 3].into_iter().fuse();
    let first_len = x.len() as u64;
    let back = x.next_back().unwrap_or(99);
    first_len * 100 + back
}
pub fn advance_probe() -> u64 {
    let mut x = LocalWheel { next: 0, end: 4 };
    let ok = x.advance_by(2).is_ok() as u64;
    let two = x.next().unwrap_or(99);
    let mut y = LocalWheel { next: 0, end: 2 };
    let remaining = y.advance_by(5).err().map_or(99, |remaining| remaining.get() as u64);
    let end = y.next().unwrap_or(99);
    ok * 10000 + two * 1000 + remaining * 100 + end
}
'''

ORACLE_TAIL = r'''
pub struct Wheel { next: u64, end: u64 }
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else { let out = self.next; self.next += 1; Some(out) }
    }
}
impl DoubleEndedIterator for Wheel {
    fn next_back(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else { self.end -= 1; Some(self.end) }
    }
}
impl ExactSizeIterator for Wheel {
    fn len(&self) -> usize { (self.end - self.next) as usize }
}
fn main() {
    let mut it = make(Wheel { next: 0, end: 4 });
    let one = it.next_back().unwrap_or(99);
    let two = it.next().unwrap_or(99);
    let three = it.next_back().unwrap_or(99);
    let four = it.next_back().unwrap_or(99);
    let five = it.next_back().unwrap_or(99);
    let mut other = make(Wheel { next: 5, end: 8 });
    let indirect = other.indirect().unwrap_or(99);
    let mut odd = make(OddWheel { next: 0, end: 2 });
    let odd_back = odd.next_back().unwrap_or(88);
    println!("{one}:{two}:{three}:{four}:{five}:{indirect}:{}:{odd_back}:{}", concrete_probe(), advance_probe());
}
'''

STANDALONE_WITNESS = r'''
pub struct Wheel { next: u64, end: u64 }
impl BaTrait_std_iter_Iterator<u64> for Wheel {
    fn next(mut arg0: Self) -> Option<u64> {
        if arg0.next >= arg0.end {
            Option<u64>.None
        } else {
            let out = arg0.next
            arg0.next += 1
            Option<u64>.Some(out)
        }
    }
}
impl BaTrait_std_iter_DoubleEndedIterator<u64> for Wheel {
    fn next_back(mut arg0: Self) -> Option<u64> {
        if arg0.next >= arg0.end {
            Option<u64>.None
        } else {
            arg0.end -= 1
            Option<u64>.Some(arg0.end)
        }
    }
}
impl BaTrait_std_iter_ExactSizeIterator for Wheel {
    fn len(arg0: Self) -> u64 {
        arg0.end - arg0.next
    }
}
'''

REAL_ORACLE = r'''
use itertools::Itertools;

pub struct Wheel { next: u64, end: u64 }
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else { let out = self.next; self.next += 1; Some(out) }
    }
}
impl DoubleEndedIterator for Wheel {
    fn next_back(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else { self.end -= 1; Some(self.end) }
    }
}
impl ExactSizeIterator for Wheel {
    fn len(&self) -> usize { (self.end - self.next) as usize }
}
fn encode(x: Option<itertools::EitherOrBoth<u64, u64>>) -> u64 {
    match x {
        None => 0,
        Some(itertools::EitherOrBoth::Left(a)) => 1000 + a,
        Some(itertools::EitherOrBoth::Right(b)) => 2000 + b,
        Some(itertools::EitherOrBoth::Both(a, b)) => 3000 + a * 100 + b,
    }
}
fn main() {
    let mut z = Wheel { next: 0, end: 2 }.zip_longest(Wheel { next: 10, end: 14 });
    let zs: Vec<u64> = (0..5).map(|_| encode(z.next_back())).collect();
    println!("zip:{}", zs.iter().map(u64::to_string).collect::<Vec<_>>().join(","));

    let mut p = Wheel { next: 0, end: 2 }.pad_using(5, |i| 100 + i as u64);
    let ps: Vec<u64> = (0..6).map(|_| p.next_back().unwrap_or(999)).collect();
    println!("pad:{}", ps.iter().map(u64::to_string).collect::<Vec<_>>().join(","));
    for (end, required) in [(0, 0), (0, 5), (2, 5), (5, 2), (4, 4)] {
        for (front, back) in [(0, 0), (1, 0), (0, 1), (1, 1), (3, 0), (0, 3), (3, 3)] {
            let mut fills = 0;
            let mut input = Wheel { next: 0, end }.pad_using(required, |i| {
                fills += 1;
                fills * 10 + i as u64
            });
            for _ in 0..front { input.next(); }
            for _ in 0..back { input.next_back(); }
            let mut calls = 0;
            let result = input.fold(7u64, |acc, item| {
                calls += 1;
                acc * 100 + item + calls
            });
            println!("fold {end} {required} {front} {back}:{result} {calls}");
        }
    }
    for end in 0..=4 {
        for taken in 0..=2 * end + 1 {
            let mut separators = 0;
            let mut input = Itertools::intersperse_with(Wheel { next: 0, end }, || {
                separators += 1;
                20 + separators
            });
            for _ in 0..taken { input.next(); }
            let mut calls = 0;
            let result = input.fold(7u64, |acc, item| {
                calls += 1;
                acc * 100 + item + calls
            });
            println!("intersperse {end} {taken}:{result} {calls}");
        }
    }
}
'''

REAL_WITNESS_EXTRA = r'''
impl BaTrait_std_iter_ExactSizeIterator for Wheel {
    fn len(arg0: Self) -> u64 {
        arg0.end - arg0.next
    }
}

pub struct Fill {  }
impl BaFnMutV<u64, u64> for Fill {
    fn invoke(mut this: Self, move arg0: u64) -> u64 {
        100 + arg0
    }
}

pub struct Counter { fills: u64 }
impl BaTrait_intersperse_IntersperseElement<u64> for Counter {
    fn generate_Item(mut this: Self) -> u64 {
        this.fills += 1
        20 + this.fills
    }
}
impl BaFnMutV<u64, u64> for Counter {
    fn invoke(mut this: Self, move arg0: u64) -> u64 {
        this.fills += 1
        this.fills * 10 + arg0
    }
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
class FuseDoubleEnded(unittest.TestCase):
    def test_len_and_next_back_forward_through_fuse(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "fuse.rs"
            source.write_text(STANDALONE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(STANDALONE + ORACLE_TAIL)
            oracle_bin = root / "oracle-bin"
            compiled = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle_source, "-o", oracle_bin],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            oracle = subprocess.run([oracle_bin], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            expected = oracle.stdout.strip()
            self.assertEqual(expected, "3:0:2:1:99:7:4330:88:12399")

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["<Wrap<I> as std::iter::DoubleEndedIterator>::next_back"]["todo"])
            self.assertIsNone(items["Wrap::<I>::indirect"]["todo"])
            self.assertIsNotNone(items["through_smart"]["todo"])
            self.assertIsNone(items["concrete_probe"]["todo"])
            self.assertIsNone(items["advance_probe"]["todo"])
            self.assertIsNotNone(items["external_probe"]["todo"])
            self.assertIn(
                "impl BaTrait_std_iter_ExactSizeIterator for OddWheel {",
                (port / "port.blood").read_text(),
            )

            test = port / "fuse_test.blood"
            test.write_text(
                "namespace baport\n"
                + STANDALONE_WITNESS
                + r'''
impl BaTrait_std_iter_Iterator_advance_by_SpecAdvanceBy for LocalWheel {
    fn spec_advance_by(mut arg0: Self, arg1: u64) -> std.Result<(), u64> {
        let remaining = arg1
        while remaining > 0u64 {
            match LocalWheel_next(mut arg0) {
                .Some(_) => remaining -= 1u64,
                .None => break,
            }
        }
        if remaining == 0u64 { .Ok(()) } else { .Err(remaining) }
    }
}

test "fuse len and next_back direct generic" {
    let it = make<u64, Wheel>(move Wheel { next: 0, end: 4 })
    assert Wrap_I__next_back<u64, Wheel>(mut it) == Option<u64>.Some(3)
    assert Wrap_I__next<u64, Wheel>(mut it) == Option<u64>.Some(0)
    assert Wrap_I__next_back<u64, Wheel>(mut it) == Option<u64>.Some(2)
    assert Wrap_I__next_back<u64, Wheel>(mut it) == Option<u64>.Some(1)
    assert Wrap_I__next_back<u64, Wheel>(mut it) == Option<u64>.None
    let other = make<u64, Wheel>(move Wheel { next: 5, end: 8 })
    assert Wrap_I__indirect<u64, Wheel>(mut other) == Option<u64>.Some(7)
    assert concrete_probe() == 4330
    assert advance_probe() == 12399
    let odd = make<u64, OddWheel>(move OddWheel { next: 0, end: 2 })
    assert Wrap_I__next_back<u64, OddWheel>(mut odd) == Option<u64>.None
}
'''
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_zip_longest_and_pad_using_next_back(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="fuse-oracle"\nversion="0.1.0"\nedition="2021"\n'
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
            zip_values = rows["zip"].split(",")
            pad_values = rows["pad"].split(",")
            self.assertEqual(zip_values, ["2013", "2012", "3111", "3010", "0"])
            self.assertEqual(pad_values, ["104", "103", "102", "1", "0", "999"])

            port = root / "port"
            translated = subprocess.run([*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["<zip_longest::ZipLongest<T, U> as std::iter::DoubleEndedIterator>::next_back"]["todo"])
            self.assertIsNone(items["<pad_tail::PadUsing<I, F> as std::iter::DoubleEndedIterator>::next_back"]["todo"])

            self.assertIsNone(items["<pad_tail::PadUsing<I, F> as std::iter::Iterator>::fold"]["todo"])
            folds = []
            for label, result in rows.items():
                if not label.startswith("fold "):
                    continue
                _, end, required, front, back = label.split()
                value, calls = result.split()
                folds.append(f"""
test "{label}" {{
    let input = pad_using<u64, Wheel, Counter>(
        move Wheel {{ next: 0, end: {end}, marks: 0 }}, {required}, move Counter {{ fills: 0 }})
    for i in 0u64..{front}u64 {{
        let taken = pad_tail__PadUsing_I__F__next<u64, Wheel, Counter>(mut input)
    }}
    for j in 0u64..{back}u64 {{
        let taken = pad_tail__PadUsing_I__F__next_back<u64, Wheel, Counter>(mut input)
    }}
    let calls = 0u64
    let result = pad_tail__PadUsing_I__F__fold<u64, Wheel, Counter, u64>(move input, move 7u64,
        {{ (move a: u64, move x: u64) -> u64 => {{
            calls += 1u64
            a * 100u64 + x + calls
        }} }})
    assert result == {value}u64
    assert calls == {calls}u64
}}
""")
            self.assertEqual(len(folds), 35)
            self.assertIsNone(items["<intersperse::IntersperseWith<I, ElemF> as std::iter::Iterator>::fold"]["todo"])
            # IntersperseWith::next is still blocked. Reconstruct its three
            # possible peek states after the prefix consumed by the Rust oracle.
            for end in range(5):
                for taken in range(2 * end + 2):
                    label = f"intersperse {end} {taken}"
                    value, calls = rows[label].split()
                    cursor = ".None"
                    peek = ".None" if taken == 0 else ".Some(Option<u64>.None)"
                    if taken == 0 or taken < 2 * end:
                        position = 0 if taken == 0 else taken // 2 + 1
                        cursor = f".Some(Wheel {{ next: {position}, end: {end}, marks: 0 }})"
                        if taken and taken % 2 == 0:
                            peek = f".Some(Option<u64>.Some({position - 1}))"
                    generated = min(taken // 2, max(0, end - 1))
                    folds.append(f"""
test "{label}" {{
    let input = IntersperseWith<Wheel, Counter, u64> {{
        iter: Ext_std__iter__Fuse<Wheel> {{ iter: {cursor} }},
        element: Counter {{ fills: {generated} }},
        peek: {peek}
    }}
    let calls = 0u64
    let result = intersperse__IntersperseWith_I__ElemF__fold<u64, Wheel, Counter, u64>(move input, move 7u64,
        {{ (move a: u64, move x: u64) -> u64 => {{
            calls += 1u64
            a * 100u64 + x + calls
        }} }})
    assert result == {value}u64
    assert calls == {calls}u64
}}
""")

            def both(a, b):
                return f"Option<EitherOrBoth<u64, u64>>.Some(EitherOrBoth<u64, u64>.Both {{ field0: {a}, field1: {b} }})"
            def right(b):
                return f"Option<EitherOrBoth<u64, u64>>.Some(EitherOrBoth<u64, u64>.Right {{ field0: {b} }})"
            zip_expected = [right(13), right(12), both(1, 11), both(0, 10), "Option<EitherOrBoth<u64, u64>>.None"]
            pad_expected = ["104", "103", "102", "1", "0", "999"]
            zip_asserts = "\n".join(
                f"    assert encode_zip(zip_longest__ZipLongest_T__U__next_back<u64, Wheel, u64, Wheel>(mut z)) == {expected}"
                for expected in zip_values
            )
            pad_asserts = "\n".join(
                f"    assert pad_tail__PadUsing_I__F__next_back<u64, Wheel, Fill>(mut p).unwrap_or(999) == {expected}"
                for expected in pad_expected
            )
            test = port / "fuse_real_test.blood"
            test.write_text(
                "namespace baport\n"
                + ITERTOOLS_WITNESS
                + REAL_WITNESS_EXTRA
                + "".join(folds)
                + r"""
fn encode_zip(x: Option<EitherOrBoth<u64, u64>>) -> u64 {
    match x {
        .None => 0,
        .Some(v) => match v {
            .Left { field0: a } => 1000 + a,
            .Right { field0: b } => 2000 + b,
            .Both { field0: a, field1: b } => 3000 + a * 100 + b,
        },
    }
}

"""
                + "test \"itertools fuse next_back direct generic\" {\n"
                + "    let z = zip_longest<u64, Wheel, u64, Wheel>(move Wheel { next: 0, end: 2, marks: 0 }, move Wheel { next: 10, end: 14, marks: 0 })\n"
                + zip_asserts
                + "\n    let p = pad_using<u64, Wheel, Fill>(move Wheel { next: 0, end: 2, marks: 0 }, 5, move Fill {  })\n"
                + pad_asserts
                + "\n}\n"
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=66 executed=66 passed=66 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertTrue(json.loads(check.stdout)["ok"])
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
