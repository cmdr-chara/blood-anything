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
pub struct Wheel { next: u64, end: u64 }
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else { let out = self.next; self.next += 1; Some(out) }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = (self.end - self.next) as usize;
        (n, Some(n))
    }
}
pub struct VecWheel { next: u64, end: u64 }
impl Iterator for VecWheel {
    type Item = Vec<u8>;
    fn next(&mut self) -> Option<Vec<u8>> {
        if self.next >= self.end { None } else { let out = self.next; self.next += 1; Some(vec![out as u8, (out + 10) as u8]) }
    }
}
pub fn make<I: Iterator>(it: I) -> std::iter::Peekable<std::iter::Fuse<I>> { it.fuse().peekable() }
pub fn make_bare<I: Iterator>(it: I) -> std::iter::Peekable<I> { it.peekable() }
pub fn next_direct<I: Iterator>(x: &mut std::iter::Peekable<std::iter::Fuse<I>>) -> Option<I::Item> { x.next() }
pub fn hint_direct<I: Iterator>(x: &std::iter::Peekable<std::iter::Fuse<I>>) -> (usize, Option<usize>) { x.size_hint() }
pub fn none_direct<I: Iterator>(x: &mut std::iter::Peekable<std::iter::Fuse<I>>) -> bool { x.peek().is_none() }
pub fn some_direct<I: Iterator>(x: &mut std::iter::Peekable<std::iter::Fuse<I>>) -> bool { x.peek().is_some() }
pub fn next_bare<I: Iterator>(x: &mut std::iter::Peekable<I>) -> Option<I::Item> { x.next() }
pub fn some_bare<I: Iterator>(x: &mut std::iter::Peekable<I>) -> bool { x.peek().is_some() }
pub fn concrete_inner(x: &mut std::iter::Peekable<std::iter::Fuse<Wheel>>) -> Option<u64> { x.next() }
pub fn marked_next<I: std::iter::FusedIterator>(x: &mut std::iter::Peekable<std::iter::Fuse<I>>) -> Option<I::Item> { x.next() }
pub fn marked_peek<I: std::iter::FusedIterator>(x: &mut std::iter::Peekable<std::iter::Fuse<I>>) -> bool { x.peek().is_some() }
pub struct Marked(pub bool);
impl Iterator for Marked {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        assert!(!self.0);
        self.0 = true;
        None
    }
}
impl std::iter::FusedIterator for Marked {}
pub fn poll_twice<I: Iterator>(mut it: std::iter::Peekable<std::iter::Fuse<I>>) -> bool {
    next_direct(&mut it).is_some() || some_direct(&mut it)
}
pub struct Custom;
impl Iterator for Custom {
    type Item = u64;
    fn next(&mut self) -> Option<u64> { None }
    fn fold<B, F>(self, init: B, mut f: F) -> B where F: FnMut(B, u64) -> B { f(init, 9) }
}
pub fn digits<I: Iterator<Item = u64>>(p: std::iter::Peekable<std::iter::Fuse<I>>, seed: u64) -> u64 {
    p.fold(seed, |acc, x| acc * 10 + x)
}
pub fn unsupported() -> u64 { digits(Custom.fuse().peekable(), 7) }
pub enum Action { Enter(u64), Exit }
pub fn actions<I: Iterator<Item = u64>>(src: std::iter::Fuse<I>) -> u64 {
    let seed = 7u64;
    src.map(Action::Enter).fold(seed, |acc, action| match action {
        Action::Enter(x) => acc * 10 + x,
        Action::Exit => acc,
    })
}
pub fn ordinary(end: u64) -> u64 { actions(Wheel { next: 0, end }.fuse()) }
pub fn override_map() -> u64 { actions(Custom.fuse()) }
pub fn computed_map<I: Iterator<Item = u64>>(src: std::iter::Fuse<I>, calls: &mut u64) -> u64 {
    let seed = 7u64;
    src.map({ *calls += 1; Action::Enter }).fold(seed, |acc, action| match action {
        Action::Enter(x) => acc * 10 + x,
        Action::Exit => acc,
    })
}
impl DoubleEndedIterator for Wheel {
    fn next_back(&mut self) -> Option<u64> {
        if self.next >= self.end { None } else { self.end -= 1; Some(self.end) }
    }
}
impl DoubleEndedIterator for Custom {
    fn next_back(&mut self) -> Option<u64> { None }
    fn rfold<B, F>(self, init: B, mut f: F) -> B where F: FnMut(B, u64) -> B { f(init, 8) }
}
pub fn reverse<I: DoubleEndedIterator<Item = u64>>(mut src: std::iter::Fuse<I>, n: usize) -> u64 {
    let seed = 7u64;
    let prefix = src.by_ref().rev().take(n).map(Action::Enter).fold(seed, |acc, action| match action {
        Action::Enter(x) => acc * 10 + x,
        Action::Exit => acc,
    });
    let tagged = prefix * 10 + 9;
    src.rfold(tagged, |acc, x| acc * 10 + x)
}
pub fn backwards(end: u64, n: usize) -> u64 { reverse(Wheel { next: 0, end }.fuse(), n) }
pub fn override_reverse() -> u64 { reverse(Custom.fuse(), 0) }
pub fn swap_item<I: Iterator>(mut it: I, mut head: I::Item) -> I::Item {
    if let Some(mut next) = it.next() {
        std::mem::swap(&mut head, &mut next);
    }
    head
}
pub fn swap_wheel(end: u64) -> u64 { swap_item(Wheel { next: 0, end }, 55) }
pub fn marked_caller() -> bool { poll_twice(make(Marked(false))) }
'''

ORACLE_TAIL = r'''
fn main() {
    assert!(std::panic::catch_unwind(marked_caller).is_err());
    assert_eq!(unsupported(), 79);
    assert_eq!(override_map(), 79);
    assert_eq!(override_reverse(), 798);
    let mut calls = 0;
    assert_eq!(computed_map(Wheel { next: 0, end: 0 }.fuse(), &mut calls), 7);
    assert_eq!(calls, 1);
    let mut p = make(Wheel { next: 0, end: 3 });
    let h0 = p.size_hint().0;
    let s0 = p.peek().is_some() as u64;
    let h1 = p.size_hint().0;
    let a = next_direct(&mut p).unwrap_or(90);
    let h2 = hint_direct(&p).0;
    let b = next_direct(&mut p).unwrap_or(91);
    let s1 = some_direct(&mut p) as u64;
    let c = next_direct(&mut p).unwrap_or(92);
    let n0 = none_direct(&mut p) as u64;
    let h3 = hint_direct(&p);
    let d = next_direct(&mut p).unwrap_or(93);
    println!("{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}", h0, s0, h1, a, h2, b, s1, c, n0, h3.0, h3.1.unwrap_or(99), d);

    let mut v = make_bare(VecWheel { next: 0, end: 2 });
    let vs = some_bare(&mut v);
    let v0 = next_bare(&mut v).unwrap_or_default();
    let v1 = next_bare(&mut v).unwrap_or_default();
    println!("vec:{}:{}:{}:{}:{}", vs as u64, v0[0], v0[1], v1[0], v1[1]);
    for end in 0..=4 {
        let mut p = make(Wheel { next: 0, end });
        let present = some_direct(&mut p);
        println!("{end}:{present}:{}:{}:{}", digits(p, 7), swap_wheel(end), ordinary(end));
        for count in 0..=5 {
            println!("reverse:{end}:{count}:{}", backwards(end, count));
        }
    }
}
'''

STANDALONE_WITNESS = r'''
impl BaTrait_std_iter_Iterator<Vec<u8>> for VecWheel {
    fn next(mut arg0: Self) -> Option<Vec<u8>> { VecWheel_next(mut arg0) }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let n = arg0.end - arg0.next
        (n, Option<u64>.Some(n))
    }
}
'''

REAL_ORACLE = r'''
use itertools::Itertools;
#[derive(Debug)]
struct Wheel { next: u64, end: u64 }
impl Iterator for Wheel {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.next == self.end { return None; }
        self.next += 1;
        Some(self.next - 1)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = (self.end - self.next) as usize;
        (n, Some(n))
    }
}
impl DoubleEndedIterator for Wheel {
    fn next_back(&mut self) -> Option<u64> {
        if self.next == self.end { return None; }
        self.end -= 1;
        Some(self.end)
    }
}
impl ExactSizeIterator for Wheel {
    fn len(&self) -> usize { (self.end - self.next) as usize }
}
fn encode(x: Option<(itertools::Position, u64)>) -> u64 {
    match x {
        None => 0,
        Some((p, item)) => (if p.is_first() { 100 } else { 0 }) + (if p.is_last() { 10 } else { 0 }) + item,
    }
}
fn main() {
    for (left, right) in [(0, 0), (0, 4), (3, 0), (2, 5), (5, 1), (4, 4)] {
        for prefix in 0..=6 {
            let build = || {
                let mut stream = Wheel { next: 0, end: left }
                    .zip_longest(Wheel { next: 5, end: right + 5 });
                for _ in 0..prefix { stream.next(); }
                stream
            };
            let trace = || {
                let mut calls = 0u64;
                move |acc, item| {
                    calls += 1;
                    use itertools::EitherOrBoth::*;
                    let code = match item {
                        Both(a, b) => 100 + 10 * a + b,
                        Left(a) => 200 + a,
                        Right(b) => 300 + b,
                    };
                    acc * 1000 + code + calls
                }
            };
            let folded = build().fold(1u64, trace());
            let reversed = build().rfold(1u64, trace());
            println!("zip-{left}-{right}-{prefix}:{folded}");
            println!("rev-{left}-{right}-{prefix}:{reversed}");
        }
    }
    for end in 0..=6 {
        for prefix in 0..=end+1 {
            let mut stream = Wheel { next: 0, end }.with_position();
            for _ in 0..prefix { stream.next(); }
            let mut calls = 0u64;
            let result = stream.fold(1u64, |acc, item| {
                calls += 1;
                acc * 1000 + encode(Some(item)) + calls
            });
            println!("fold-{end}-{prefix}:{result}");
        }
    }
    let mut empty = (0..0).with_position();
    println!("empty:{}:{},", empty.size_hint().0, encode(empty.next()));
    let mut one = (0..1).with_position();
    println!("one:{}:{}", encode(one.next()), encode(one.next()));
    let mut three = (0..3).with_position();
    println!("three:{}:{}:{}:{}:{}:{}", three.size_hint().0, encode(three.next()), three.size_hint().0, encode(three.next()), encode(three.next()), encode(three.next()));
    let mut cursor = Wheel { next: 0, end: 2 }.with_position();
    for i in 0..5 {
        println!("debug{i}:{cursor:?}");
        println!("item{i}:{}", encode(cursor.next()));
    }
}
'''

REAL_WITNESS = r'''
pub struct Wheel { next: u64, end: u64 }
impl BaTrait_Itertools<u64> for Wheel { }
impl BaTrait_std_fmt_Debug for Wheel {
    fn debug_text(value: Self) -> str {
        let buf = "Wheel { next: ".clone()
        std.text.push_u64(mut buf, value.next)
        buf.push(", end: ")
        std.text.push_u64(mut buf, value.end)
        buf.push(" }")
        buf
    }
}

fn wheel_step(mut arg0: Wheel) -> Option<u64> {
    if arg0.next >= arg0.end {
        Option<u64>.None
    } else {
        let out = arg0.next
        arg0.next += 1u64
        Option<u64>.Some(out)
    }
}

impl BaTrait_std_iter_Iterator<u64> for Wheel {
    fn count(move arg0: Self) -> u64 { arg0.end - arg0.next }
    fn item_clone(arg0: u64) -> u64 { arg0 }
    fn item_cmp(arg0: u64, arg1: u64) -> Ext_std__cmp__Ordering {
        if arg0 < arg1 { Ext_std__cmp__Ordering.Less } else if arg0 > arg1 { Ext_std__cmp__Ordering.Greater } else { Ext_std__cmp__Ordering.Equal }
    }
    fn item_eq(arg0: u64, arg1: u64) -> bool { arg0 == arg1 }
    fn item_ne(arg0: u64, arg1: u64) -> bool { arg0 != arg1 }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<u64> {
        let out: Vec<u64> = []
        while arg0.next < arg0.end {
            out.push(arg0.next)
            arg0.next += 1u64
        }
        out
    }
    fn item_lt(arg0: u64, arg1: u64) -> bool { arg0 < arg1 }
    fn last(move arg0: Self) -> Option<u64> {
        if arg0.next >= arg0.end { Option<u64>.None } else { Option<u64>.Some(arg0.end - 1u64) }
    }
    fn next(mut arg0: Self) -> Option<u64> { wheel_step(mut arg0) }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<u64> {
        let advanced = arg0.next.saturating_add(arg1)
        if advanced < arg0.end { arg0.next = advanced } else { arg0.next = arg0.end }
        wheel_step(mut arg0)
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        let n = arg0.end - arg0.next
        (n, Option<u64>.Some(n))
    }
}

impl BaTrait_std_iter_ExactSizeIterator for Wheel {
    fn len(arg0: Self) -> u64 { arg0.end - arg0.next }
}
impl BaTrait_std_iter_DoubleEndedIterator<u64> for Wheel {
    fn next_back(mut arg0: Self) -> Option<u64> {
        if arg0.next == arg0.end {
            Option<u64>.None
        } else {
            arg0.end -= 1
            Option<u64>.Some(arg0.end)
        }
    }
    fn nth_back(mut arg0: Self, move count: u64) -> Option<u64> {
        if count >= arg0.end - arg0.next {
            arg0.end = arg0.next
            Option<u64>.None
        } else {
            arg0.end -= count + 1
            Option<u64>.Some(arg0.end)
        }
    }
}

struct ZipTrace { calls: u64 }
impl BaFnMutVV<u64, EitherOrBoth<u64, u64>, u64> for ZipTrace {
    fn invoke(mut this: Self, move acc: u64, move item: EitherOrBoth<u64, u64>) -> u64 {
        this.calls += 1
        let code = match item {
            .Both { field0: a, field1: b } => 100u64 + 10u64 * a + b,
            .Left { field0: a } => 200u64 + a,
            .Right { field0: b } => 300u64 + b,
        }
        acc * 1000 + code + this.calls
    }
}

struct PositionTrace { calls: u64 }
impl BaFnMutVV<u64, (Position, u64), u64> for PositionTrace {
    fn invoke(mut this: Self, move acc: u64, move item: (Position, u64)) -> u64 {
        this.calls += 1
        acc * 1000 + encode_wp(Option<(Position, u64)>.Some(item)) + this.calls
    }
}
fn encode_wp(x: Option<(Position, u64)>) -> u64 {
    match x {
        .None => 0,
        .Some((p, item)) => {
            let first = if p.is_first { 100u64 } else { 0u64 }
            let last = if p.is_last { 10u64 } else { 0u64 }
            first + last + item
        },
    }
}
'''


def installed():
    return shutil.which("blood") and shutil.which("rustup")


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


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
class Peekable(unittest.TestCase):
    def test_direct_generic_bare_fused_affine_and_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "peekable.rs"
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
            rows = oracle.stdout.strip().splitlines()
            self.assertEqual(rows[0], "3:1:3:0:2:1:1:2:1:0:0:93")
            self.assertEqual(rows[1], "vec:1:0:10:1:11")

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in [
                "make", "make_bare", "next_direct", "hint_direct",
                "none_direct", "some_direct", "next_bare", "some_bare",
            ]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIsNotNone(items["concrete_inner"]["todo"])
            self.assertIsNone(items["poll_twice"]["todo"])
            for name in ["marked_next", "marked_peek", "marked_caller", "unsupported", "override_map", "computed_map", "override_reverse"]:
                self.assertIsNotNone(items[name]["todo"], name)

            for name in ["swap_item", "swap_wheel", "digits", "actions", "ordinary", "reverse", "backwards"]:
                self.assertIsNone(items[name]["todo"], name)
            cached = []
            for row in rows[2:]:
                if row.startswith("reverse:"):
                    _, end, count, expected = row.split(":")
                    cached.append(f"""
test "reverse {count} of {end} and then resume" {{
    let source = Ext_std__iter__Fuse<Wheel> {{ iter: .Some(Wheel {{ next: 0, end: {end} }}) }}
    assert reverse<Wheel>(move source, {count}) == {expected}u64
    assert backwards({end}, {count}) == {expected}u64
}}
""")
                    continue
                end, present, expected, swapped, mapped = row.split(":")
                cached.append(f"""
test "cached reduction {end}" {{
    let p = make<u64, Wheel>(move Wheel {{ next: 0, end: {end} }})
    assert some_direct<u64, Wheel>(mut p) == {present}
    assert digits<Wheel>(move p, 7) == {expected}u64
    assert swap_item<u64, Wheel>(move Wheel {{ next: 0, end: {end} }}, move 55u64) == {swapped}u64
    assert swap_wheel({end}) == {swapped}u64
    let source = Ext_std__iter__Fuse<Wheel> {{ iter: .Some(Wheel {{ next: 0, end: {end} }}) }}
    assert actions<Wheel>(move source) == {mapped}u64
    assert ordinary({end}) == {mapped}u64
}}
""")
            test = port / "peekable_test.blood"
            test.write_text(
                "namespace baport\n"
                + STANDALONE_WITNESS
                + "".join(cached)
                + r'''
test "peekable direct generic fused" {
    let p = make<u64, Wheel>(move Wheel { next: 0, end: 3 })
    assert hint_direct<u64, Wheel>(p) == (3u64, Option<u64>.Some(3u64))
    assert some_direct<u64, Wheel>(mut p) == true
    assert hint_direct<u64, Wheel>(p) == (3u64, Option<u64>.Some(3u64))
    assert next_direct<u64, Wheel>(mut p) == Option<u64>.Some(0)
    assert hint_direct<u64, Wheel>(p) == (2u64, Option<u64>.Some(2u64))
    assert next_direct<u64, Wheel>(mut p) == Option<u64>.Some(1)
    assert some_direct<u64, Wheel>(mut p) == true
    assert next_direct<u64, Wheel>(mut p) == Option<u64>.Some(2)
    assert none_direct<u64, Wheel>(mut p) == true
    assert hint_direct<u64, Wheel>(p) == (0u64, Option<u64>.Some(0u64))
    assert next_direct<u64, Wheel>(mut p) == Option<u64>.None
}

test "peekable bare affine item" {
    let p = make_bare<Vec<u8>, VecWheel>(move VecWheel { next: 0, end: 2 })
    assert some_bare<Vec<u8>, VecWheel>(mut p) == true
    assert next_bare<Vec<u8>, VecWheel>(mut p) == Option<Vec<u8>>.Some([0, 10])
    assert some_bare<Vec<u8>, VecWheel>(mut p) == true
    assert next_bare<Vec<u8>, VecWheel>(mut p) == Option<Vec<u8>>.Some([1, 11])
}
'''
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=37 executed=37 passed=37 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_with_position_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="peekable-oracle"\nversion="0.1.0"\nedition="2021"\n'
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
            self.assertEqual(rows["empty"], "0:0,")
            self.assertEqual(rows["one"], "110:0")
            self.assertEqual(rows["three"], "3:100:2:1:12:0")

            port = root / "port"
            translated = subprocess.run(
                [*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["with_position::with_position"]["todo"])
            self.assertIsNone(items["<with_position::WithPosition<I> as std::iter::Iterator>::next"]["todo"])
            self.assertIsNone(items["<with_position::WithPosition<I> as std::iter::Iterator>::size_hint"]["todo"])
            self.assertIsNone(items["Itertools::with_position"]["todo"])
            self.assertIsNone(items["<with_position::WithPosition<I> as std::fmt::Debug>::fmt"]["todo"])

            test = port / "with_position_test.blood"
            self.assertIsNone(items["<with_position::WithPosition<I> as std::iter::Iterator>::fold"]["todo"])
            folds = []
            for end in range(7):
                for prefix in range(end + 2):
                    expected = rows[f"fold-{end}-{prefix}"]
                    folds.append(f"""
test "position fold up to {end} after {prefix} items" {{
    let stream = with_position<u64, Wheel>(move Wheel {{ next: 0, end: {end} }})
""")
                    for _ in range(prefix):
                        folds.append("    with_position__WithPosition_I__next<u64, Wheel>(mut stream)\n")
                    folds.append(f"""
    assert with_position__WithPosition_I__fold<u64, Wheel, u64, PositionTrace>(
        move stream, move 1u64, move PositionTrace {{ calls: 0 }}
    ) == {expected}u64
}}
""")
            self.assertIsNone(items["<zip_longest::ZipLongest<T, U> as std::iter::Iterator>::fold"]["todo"])
            self.assertIsNone(items["<zip_longest::ZipLongest<T, U> as std::iter::DoubleEndedIterator>::rfold"]["todo"])
            for label, expected in rows.items():
                if not label.startswith(("zip-", "rev-")):
                    continue
                direction, left, right, prefix = label.split("-")
                terminal = "fold" if direction == "zip" else "rfold"
                folds.append(f"""
test "zip {terminal} {left} by {right} after {prefix} items" {{
    let stream = zip_longest<u64, Wheel, u64, Wheel>(
        move Wheel {{ next: 0, end: {left} }}, move Wheel {{ next: 5, end: {int(right) + 5} }}
    )
""")
                for _ in range(int(prefix)):
                    folds.append("    zip_longest__ZipLongest_T__U__next<u64, Wheel, u64, Wheel>(mut stream)\n")
                folds.append(f"""
    assert zip_longest__ZipLongest_T__U__{terminal}<u64, Wheel, u64, Wheel, u64, ZipTrace>(
        move stream, move 1u64, move ZipTrace {{ calls: 0 }}
    ) == {expected}u64
}}
""")
            observations = []
            for i in range(5):
                expected = json.dumps(rows[f"debug{i}"])
                observations.append(f"""
    assert with_position__WithPosition_I__fmt_debug<u64, Wheel>(cursor) == {expected}
    assert with_position__WithPosition_I__fmt_debug<u64, Wheel>(cursor) == {expected}
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut cursor)) == {rows[f'item{i}']}u64
""")
            test.write_text(
                "namespace baport\n"
                + REAL_WITNESS
                + "".join(folds)
                + r'''
test "with position direct generic" {
    let empty = with_position<u64, Wheel>(move Wheel { next: 0, end: 0 })
    assert with_position__WithPosition_I__size_hint<u64, Wheel>(empty) == (0u64, Option<u64>.Some(0u64))
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut empty)) == 0

    let one = with_position<u64, Wheel>(move Wheel { next: 0, end: 1 })
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut one)) == 110
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut one)) == 0

    let three = with_position_2<u64, Wheel>(move Wheel { next: 0, end: 3 })
    assert with_position__WithPosition_I__size_hint<u64, Wheel>(three) == (3u64, Option<u64>.Some(3u64))
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut three)) == 100
    assert with_position__WithPosition_I__size_hint<u64, Wheel>(three) == (2u64, Option<u64>.Some(2u64))
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut three)) == 1
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut three)) == 12
    assert encode_wp(with_position__WithPosition_I__next<u64, Wheel>(mut three)) == 0
    let cursor = with_position<u64, Wheel>(move Wheel { next: 0, end: 2 })
'''
                + "".join(observations) + "}\n"
            )
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=120 executed=120 passed=120 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
