import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

SOURCE = r"""
pub trait Stamp<T> {
    type Mark;
    fn stamp(&mut self, val: T) -> Self::Mark;
    fn width(&self) -> usize;
}
#[derive(Clone, Copy)]
pub struct Cursor { pub start: i32, pub end: i32 }
impl Iterator for Cursor {
    type Item = i32;
    fn size_hint(&self) -> (usize, Option<usize>) { ((self.end - self.start) as usize, None) }
    fn next(&mut self) -> Option<i32> {
        if self.start >= self.end { return None; }
        self.start += 1;
        Some(self.start)
    }
}
impl DoubleEndedIterator for Cursor {
    fn next_back(&mut self) -> Option<i32> {
        if self.start >= self.end { return None; }
        self.end -= 1;
        Some(self.end + 1)
    }
}
#[derive(Clone, Copy)]
pub struct Counter { pub n: i32 }
impl Stamp<i32> for Counter {
    type Mark = i64;
    fn stamp(&mut self, val: i32) -> i64 {
        self.n += 1;
        (val * 10 + self.n) as i64
    }
    fn width(&self) -> usize { self.n as usize }
}
pub struct Both<I, S> { pub inner: I, pub op: S }
impl<I: Iterator, S: Stamp<I::Item>> Both<I,S> {
    pub fn take(&mut self) -> Option<S::Mark> {
        self.inner.next().map(|x| self.op.stamp(x))
    }
    pub fn width(&self) -> usize { self.op.width() + self.inner.size_hint().0 }
}
impl<I: DoubleEndedIterator, S: Stamp<I::Item>> Both<I,S> {
    pub fn back(&mut self) -> Option<S::Mark> {
        self.inner.next_back().map(|x| self.op.stamp(x))
    }
}
pub fn front(x: &mut Both<Cursor,Counter>) -> Option<i64> { x.take() }
pub fn rear(x: &mut Both<Cursor,Counter>) -> Option<i64> { x.back() }
pub fn length(x: &Both<Cursor,Counter>) -> usize { x.width() }
pub fn ambiguous<I, S>(i: &mut I, s: &mut S) -> Option<<S as Stamp<I::Item>>::Mark>
where I: Iterator, S: Stamp<I::Item> + Stamp<i16> {
    i.next().map(|v| s.stamp(v))
}
"""

ORACLE = r"""
fn main() {
    let mut x = Both { inner: Cursor { start: -2, end: 1 }, op: Counter { n: 4 } };
    println!("{}", length(&x));
    println!("{}", front(&mut x).unwrap());
    println!("{}", rear(&mut x).unwrap());
    println!("{}", front(&mut x).unwrap());
    assert_eq!(rear(&mut x), None);
    assert_eq!(front(&mut x), None);
    println!("{} {} {}", x.inner.start, x.inner.end, x.op.n);
}
"""

WITNESSES = r"""
impl BaTrait_Stamp<i32, i64> for Counter {
    fn stamp_T(mut arg0: Self, move arg1: i32) -> i64 {
        arg0.n += 1
        (arg1 * 10 + arg0.n).to_i64()
    }
    fn width_T(arg0: Self) -> u64 { arg0.n.to_u64() }
}

pub struct Manual { state: Cursor }
impl BaTrait_std_iter_Iterator<i32> for Manual {
    fn next(mut arg0: Self) -> Option<i32> {
        Cursor_next(mut arg0.state)
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) {
        Cursor_size_hint(arg0.state)
    }
}
impl BaTrait_std_iter_DoubleEndedIterator<i32> for Manual {
    fn next_back(mut arg0: Self) -> Option<i32> {
        Cursor_next_back(mut arg0.state)
    }
}
"""


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("rustup")
    and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires Blood and the pinned rustc-dev nightly",
)
class IteratorTraitArguments(unittest.TestCase):
    def check_native(self, root, port, expected):
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", root / "store"],
            cwd=port,
            env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
            capture_output=True,
            text=True,
        )
        log = result.stdout + result.stderr
        self.assertEqual(result.returncode, 0, log)
        self.assertIn(f"executed={expected} passed={expected} failed=0 skipped=0 refused=0", log)

    def test_unit_fold_dispatches_extend_once_for_each_column(self):
        source_text = r"""
#[derive(Clone, Copy)]
pub struct Rows { pub at: i32 }
impl Iterator for Rows {
    type Item = (i32, i16);
    fn next(&mut self) -> Option<Self::Item> {
        if self.at >= 4 { return None; }
        self.at += 1;
        Some((self.at, (self.at + 4) as i16))
    }
}
pub fn distribute<I, A, B, L, R>(rows: I) -> (L, R)
where I: Iterator<Item = (A, B)>, L: Extend<A> + Default, R: Extend<B> + Default {
    let mut result = (L::default(), R::default());
    let (a, b) = &mut result;
    rows.fold((), |(), (x, y)| {
        b.extend(std::iter::once(y));
        a.extend(std::iter::once(x));
    });
    result
}
pub fn run(rows: Rows) -> (Vec<i32>, Vec<i16>) { distribute(rows) }

#[derive(Clone, Copy)]
pub struct Special { pub count: i32, pub allow_next: bool }
impl Iterator for Special {
    type Item = (i32, i16);
    fn next(&mut self) -> Option<Self::Item> {
        assert!(self.allow_next);
        if self.count <= 0 { return None; }
        self.count -= 1;
        Some((8, 3))
    }
    fn fold<B, F: FnMut(B, Self::Item) -> B>(mut self, mut init: B, mut f: F) -> B {
        while self.count > 0 {
            self.count -= 1;
            init = f(init, (8, 3));
        }
        init
    }
}
pub fn custom(rows: Special) -> (Vec<i32>, Vec<i16>) { distribute(rows) }
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "sample.rs"
            port = root / "port"
            source.write_text(source_text)
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual([f["name"] for f in report["functions"] if f["todo"]], ["custom"])
            self.assertEqual([i["todo"] for i in report["instances"] if i["todo"]], ["custom tuple fold"])
            specialized, = [i["name"] for i in report["instances"] if not i["todo"]]
            oracle = root / "oracle.rs"
            oracle.write_text(source_text + r"""
fn main() {
    assert_eq!(run(Rows { at: 0 }), (vec![1, 2, 3, 4], vec![5, 6, 7, 8]));
    assert_eq!(run(Rows { at: 4 }), (vec![], vec![]));
    let special = Special { count: 2, allow_next: false };
    assert_eq!(custom(special), (vec![8, 8], vec![3, 3]));
}
""")
            subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", root / "oracle"],
                check=True,
            )
            subprocess.run([root / "oracle"], check=True)
            with (port / "port.blood").open("a") as out:
                out.write(r"""
impl BaTrait_std_default_Default for Vec<i32> {
    fn default() -> Vec<i32> { [] }
}
impl BaTrait_std_default_Default for Vec<i16> {
    fn default() -> Vec<i16> { [] }
}
impl BaTrait_std_iter_Extend for Vec<i32> {}
impl BaTrait_std_iter_Extend for Vec<i16> {}
impl BaExtendOnce<i32> for Vec<i32> {
    fn extend_once(mut dest: Self, move item: i32) -> () { dest.push(item) }
}
impl BaExtendOnce<i16> for Vec<i16> {
    fn extend_once(mut dest: Self, move item: i16) -> () { dest.push(item) }
}
impl BaFoldUnit<(i32, i16)> for Rows {
    fn fold_unit(move source: Self, start: (), f: (move (), move (i32, i16)) -> ()) -> () {
        while Rows_next(mut source) is .Some(row) { f((), move row) }
    }
}
impl BaFoldUnit<(i32, i16)> for Special {
    fn fold_unit(move source: Self, start: (), f: (move (), move (i32, i16)) -> ()) -> () {
        Special_fold<()>(source, (), |move s: (), row: (i32, i16)| { f((), (row.0, row.1)) })
    }
}
test "virtual fold override without next" {
    let rows = Special { count: 2, allow_next: false }
    let cols = distribute<Special, i32, i16, Vec<i32>, Vec<i16>>(rows)
    assert cols.0.len() == 2
    assert cols.1.len() == 2
    assert cols.0[0] == 8
    assert cols.1[1] == 3
}
""")
                generic = "distribute<Rows, i32, i16, Vec<i32>, Vec<i16>>"
                for label, function in [("generic", generic), ("specialized", specialized), ("caller", "run")]:
                    out.write(f"""
test "unit fold {label}" {{
    let cols = {function}(Rows {{ at: 0 }})
    assert cols.0.len() == 4
    assert cols.1.len() == 4
    for i in 0u64..4u64 {{
        assert cols.0[i] == i.to_i32() + 1
        assert cols.1[i] == i.to_i16() + 5
    }}
    let empty = {function}(Rows {{ at: 4 }})
    assert empty.0.len() == 0
    assert empty.1.len() == 0
}}
""")
            self.check_native(root, port, 4)

    def test_borrowed_for_resumes_after_missing_or_failed_item(self):
        source_text = r"""
pub trait Extension: Iterator {
    fn reduce_opts(&mut self, mut state: i64, add: fn(i64, i32) -> i64) -> Option<i64>
    where Self: Iterator<Item = Option<i32>> {
        for value in self {
            let item = value?;
            state = add(state, item);
        }
        Some(state)
    }
    fn reduce_oks<E>(&mut self, mut state: i64, add: fn(i64, i32) -> i64) -> Result<i64, E>
    where Self: Iterator<Item = Result<i32, E>> {
        for value in self {
            let item = value?;
            state = add(state, item);
        }
        Ok(state)
    }
    fn indirect<B>(&mut self, mut state: B, add: fn(B, i32) -> B) -> Option<B>
    where Self: Iterator<Item = Option<i32>> {
        for value in self {
            let item = value?;
            state = add(state, item);
        }
        Some(state)
    }
}
impl<T: Iterator + ?Sized> Extension for T {}
#[derive(Clone, Copy)]
pub struct Sparse { pub at: i32 }
#[derive(Clone, Copy)]
pub struct Fallible { pub at: i32 }
impl Iterator for Sparse {
    type Item = Option<i32>;
    fn next(&mut self) -> Option<Self::Item> {
        self.at += 1;
        match self.at { 3 => Some(None), 6 => None, n => Some(Some(n)) }
    }
}
impl Iterator for Fallible {
    type Item = Result<i32, i32>;
    fn next(&mut self) -> Option<Self::Item> {
        self.at += 1;
        match self.at { 3 => Some(Err(53)), 6 => None, n => Some(Ok(n)) }
    }
}
pub fn digit(a: i64, b: i32) -> i64 { a * 10 + b as i64 }
pub fn sparse(c: &mut Sparse) -> Option<i64> { c.reduce_opts(1, digit) }
pub fn fallible(c: &mut Fallible) -> Result<i64, i32> { c.reduce_oks(1, digit) }
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "sample.rs"
            port = root / "port"
            source.write_text(source_text)
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual([f["name"] for f in report["functions"] if f["todo"]], ["indirect"])
            oracle = root / "oracle.rs"
            oracle.write_text(source_text + r"""
fn main() {
    let mut s = Sparse { at: 0 };
    let mut f = Fallible { at: 0 };
    assert_eq!(sparse(&mut s), None);
    assert_eq!(fallible(&mut f), Err(53));
    assert_eq!((s.at, f.at), (3, 3));
    assert_eq!(sparse(&mut s), Some(145));
    assert_eq!(fallible(&mut f), Ok(145));
    assert_eq!((s.at, f.at), (6, 6));
}
""")
            subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", root / "oracle"],
                check=True,
            )
            subprocess.run([root / "oracle"], check=True)
            cases = [
                ("generic", "reduce_opts<Sparse>", "reduce_oks<Fallible, i32>"),
                ("specialized", "reduce_opts__Sparse", "reduce_oks__Fallible_i32"),
                ("caller", "sparse", "try fallible"),
            ]
            with (port / "port.blood").open("a") as out:
                out.write("""
impl BaTrait_Extension for Sparse {}
impl BaTrait_Extension for Fallible {}
""")
                for label, opts, oks in cases:
                    args = "" if label == "caller" else ", 1i64, digit"
                    err = "e.value" if label == "caller" else "e"
                    out.write(f"""
test "borrowed for {label}" {{
    let s = Sparse {{ at: 0 }}
    let f = Fallible {{ at: 0 }}
    assert {opts}(mut s{args}).is_none()
    let failed = {oks}(mut f{args})
    assert (match failed {{ .Err(e) => {err}, .Ok(_) => 0 }}) == 53
    assert s.at == 3
    assert f.at == 3
    assert {opts}(mut s{args}) == Option<i64>.Some(145)
    let resumed = {oks}(mut f{args})
    assert (match resumed {{ .Ok(n) => n, .Err(_) => 0i64 }}) == 145i64
    assert s.at == 6
    assert f.at == 6
}}
""")
            self.check_native(root, port, 3)

    def test_item_as_trait_input_and_distinct_associated_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "sample.rs"
            port = root / "port"
            source.write_text(SOURCE)
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(
                [f["name"] for f in report["functions"] if f["todo"]], ["ambiguous"]
            )
            self.assertEqual(len(report["instances"]), 3)
            self.assertFalse(any(f["todo"] for f in report["instances"]))

            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + ORACLE)
            subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", root / "oracle"],
                check=True,
            )
            width, first, last, middle, start, end, count = subprocess.check_output(
                [root / "oracle"], text=True
            ).split()
            cases = [
                ("generic", "Cursor", "Both_I__S__{}", "<i32, Cursor, i64, Counter>"),
                ("manual", "Manual", "Both_I__S__{}", "<i32, Manual, i64, Counter>"),
                ("specialized", "Cursor", "Both_I__S__{}__Cursor_Counter", ""),
                ("caller", "Cursor", "{}", ""),
            ]
            with (port / "port.blood").open("a") as out:
                out.write(WITNESSES)
                for label, cursor, template, suffix in cases:
                    value = "Cursor { start: -2, end: 1 }"
                    state = "x.inner"
                    if cursor == "Manual":
                        value = "Manual { state: " + value + " }"
                        state += ".state"
                    names = ("width", "take", "back") if label != "caller" else (
                        "length", "front", "rear"
                    )
                    size, front, rear = [template.format(name) + suffix for name in names]
                    out.write(f"""
test "{label} preserves item and receiver state" {{
    let x = Both<{cursor}, Counter> {{ inner: {value}, op: Counter {{ n: 4 }} }}
    assert {size}(x) == {width}u64
    assert {front}(mut x) == Option<i64>.Some({first})
    assert {rear}(mut x) == Option<i64>.Some({last})
    assert {front}(mut x) == Option<i64>.Some({middle})
    assert {rear}(mut x) == Option<i64>.None
    assert {front}(mut x) == Option<i64>.None
    assert {state}.start == {start}
    assert {state}.end == {end}
    assert x.op.n == {count}
}}
""")
            self.check_native(root, port, 4)

    def test_associated_iterator_from_trait_argument_yields_outer_self(self):
        source_text = r"""
pub trait Family<S>: Sized {
    type Stream: From<S> + Iterator<Item = Self>;
}
#[derive(Copy, Clone)]
pub struct Seed { pub start: i32 }
#[derive(Copy, Clone)]
pub struct Tick { pub n: i32 }
pub struct Steps { pub remaining: i32 }
impl Family<Seed> for Tick { type Stream = Steps; }
impl From<Seed> for Steps {
    fn from(s: Seed) -> Self { Steps { remaining: s.start + 1 } }
}
impl Iterator for Steps {
    type Item = Tick;
    fn next(&mut self) -> Option<Tick> {
        if self.remaining <= 0 { return None; }
        self.remaining -= 1;
        Some(Tick { n: self.remaining })
    }
}
pub struct State<A, T: Family<A>> { pub step: T::Stream }
pub fn make<A, T: Family<A>>(seed: A) -> State<A, T> {
    State { step: T::Stream::from(seed) }
}
pub fn poll<A, T: Family<A>>(x: &mut State<A, T>) -> Option<T> { x.step.next() }
pub fn run(start: i32) -> i32 {
    let mut x = make::<Seed, Tick>(Seed { start });
    match poll(&mut x) { Some(t) => t.n, None => -1 }
}
pub fn unrelated<A, T: Family<A>, B>(other: B) -> T::Stream
where T::Stream: From<B> {
    T::Stream::from(other)
}
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "family.rs"
            port = root / "port"
            source.write_text(source_text)
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(
                [f["name"] for f in report["functions"] if f["todo"]], ["unrelated"]
            )
            oracle = root / "oracle.rs"
            oracle.write_text(source_text + r"""
fn main() {
    let mut x = make::<Seed, Tick>(Seed { start: 1 });
    println!("{} {}", poll(&mut x).unwrap().n, poll(&mut x).unwrap().n);
    assert!(poll(&mut x).is_none());
    println!("{} {} {}", x.step.remaining, run(1), run(-1));
}
""")
            subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", root / "oracle"],
                check=True,
            )
            first, second, remain, one, empty = subprocess.check_output(
                [root / "oracle"], text=True
            ).split()
            with (port / "port.blood").open("a") as out:
                out.write(r"""
impl BaTrait_Family<Seed, Steps> for Tick {
    fn stream_from_S(move arg0: Seed) -> Steps { Steps_from(arg0) }
    fn stream_next(mut arg0: Steps) -> Option<Tick> { Steps_next(mut arg0) }
}
""")
                for label, suffix, mode in [
                    ("generic", "<Seed, Steps, Tick>", "move "),
                    ("specialized", "__Seed_Tick", ""),
                ]:
                    out.write(f"""
test "{label} projected iterator" {{
    let x = make{suffix}({mode}Seed {{ start: 1 }})
    match poll{suffix}(mut x) {{ .Some(v) => assert v.n == {first}, .None => assert false }}
    match poll{suffix}(mut x) {{ .Some(v) => assert v.n == {second}, .None => assert false }}
    assert poll{suffix}(mut x).is_none()
    assert x.step.remaining == {remain}
}}
""")
                out.write(f"""
test "caller projected iterator" {{
    assert run(1) == {one}
    assert run(-1) == {empty}
}}
""")
            self.check_native(root, port, 3)

    def test_two_fused_inputs_keep_distinct_item_types_in_a_tuple_result(self):
        source_text = r"""
use std::iter::Fuse;
pub trait Join<L,R> {
    type Out;
    fn combine(&mut self, a: L, b: R) -> (Option<(L, R)>, Self::Out);
    fn hint(left: usize, right: usize) -> usize;
}
pub struct Slot<I: Iterator> { pub iter: I, pub value: Option<I::Item> }
impl<I: Iterator> Slot<I> {
    pub fn read(&mut self) -> Option<I::Item> { self.iter.next() }
    pub fn lower(&self) -> usize { self.iter.size_hint().0 }
}
pub struct Pair<I: Iterator, J: Iterator, F> {
    pub left: Slot<Fuse<I>>, pub right: Slot<Fuse<J>>, pub op: F,
}
impl<I: Iterator, J: Iterator, F: Join<I::Item, J::Item>> Pair<I, J, F> {
    pub fn read_pair(&mut self) -> Option<F::Out> {
        let a = self.left.read()?;
        let b = self.right.read()?;
        let (unused, out) = self.op.combine(a, b);
        if let Some((a, b)) = unused {
            self.left.value = Some(a);
            self.right.value = Some(b);
        }
        Some(out)
    }
    pub fn lower_pair(&self) -> usize { F::hint(self.left.lower(), self.right.lower()) }
}
#[derive(Copy, Clone)]
pub struct Counter { pub n: i32 }
impl Iterator for Counter {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.n == 0 { return None; }
        self.n -= 1;
        Some(self.n)
    }
    fn size_hint(&self) -> (usize, Option<usize>) { (self.n as usize, None) }
}
#[derive(Copy, Clone)]
pub struct Short { pub n: i16 }
impl Iterator for Short {
    type Item = i16;
    fn next(&mut self) -> Option<i16> {
        if self.n == 0 { return None; }
        self.n -= 1;
        Some(self.n)
    }
    fn size_hint(&self) -> (usize, Option<usize>) { (self.n as usize, None) }
}
#[derive(Copy, Clone)]
pub struct Mix { pub value: i32 }
impl Join<i32, i16> for Mix {
    type Out = i64;
    fn combine(&mut self, a: i32, b: i16) -> (Option<(i32, i16)>, i64) {
        self.value += a * 10 + b as i32;
        (Some((a, b)), self.value as i64)
    }
    fn hint(left: usize, right: usize) -> usize { left * 10 + right }
}
pub fn run(p: &mut Pair<Counter, Short, Mix>) -> Option<i64> { p.read_pair() }
pub fn check(p: &Pair<Counter, Short, Mix>) -> usize { p.lower_pair() }
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "dual.rs"
            source.write_text(source_text)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertFalse(any(f["todo"] for f in report["functions"] + report["instances"]))
            self.assertNotIn("BaTrait_std_clone_Clone", (port / "port.blood").read_text())
            oracle = root / "oracle.rs"
            oracle.write_text(source_text + r"""
fn main() {
    let mut p = Pair {
        left: Slot { iter: Counter { n: 2 }.fuse(), value: None },
        right: Slot { iter: Short { n: 4 }.fuse(), value: None },
        op: Mix { value: 9 },
    };
    for _ in 0..4 {
        let hint = check(&p);
        let value = run(&mut p).unwrap_or(-1);
        println!("{} {} {} {} {}", hint, value, p.left.value.unwrap(),
                 p.right.value.unwrap(), p.op.value);
    }
}
""")
            subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", root / "oracle"],
                check=True,
            )
            rows = subprocess.check_output([root / "oracle"], text=True).splitlines()
            with (port / "port.blood").open("a") as out:
                out.write(r"""
impl BaTrait_Join<i32, i16, i64> for Mix {
    fn combine_L_R(mut arg0: Self, move arg1: i32, move arg2: i16) -> (Option<(i32, i16)>, i64) {
        Mix_combine(mut arg0, arg1, arg2)
    }
    fn hint_L_R(move arg0: u64, move arg1: u64) -> u64 { Mix_hint(arg0, arg1) }
}
""")
                for label, suffix in [
                    ("generic", "<i32, Counter, i16, Short, i64, Mix>"),
                    ("specialized", "__Counter_Short_Mix"),
                    ("caller", ""),
                ]:
                    read = "Pair_I__J__F__read_pair" + suffix if suffix else "run"
                    hint = "Pair_I__J__F__lower_pair" + suffix if suffix else "check"
                    out.write(f'test "{label} distinct fused items" {{\n')
                    out.write(r"""
    let p = Pair<Counter, Short, Mix, i32, i16> {
        left: Slot<Ext_std__iter__Fuse<Counter>, i32> {
            iter: Ext_std__iter__Fuse<Counter> { iter: .Some(Counter { n: 2 }) }, value: .None
        },
        right: Slot<Ext_std__iter__Fuse<Short>, i16> {
            iter: Ext_std__iter__Fuse<Short> { iter: .Some(Short { n: 4 }) }, value: .None
        },
        op: Mix { value: 9 }
    }
""")
                    for row in rows:
                        size, value, left, right, trace = row.split()
                        expected = ".None" if value == "-1" else f".Some({value})"
                        out.write(f"""
    assert {hint}(p) == {size}u64
    assert {read}(mut p) == Option<i64>{expected}
    assert p.left.value == Option<i32>.Some({left})
    assert p.right.value == Option<i16>.Some({right})
    assert p.op.value == {trace}
""")
                    out.write("}\n")
            self.check_native(root, port, 3)

    def test_borrowed_iterator_and_associated_buffer(self):
        source_text = r"""
pub trait Group {
    type Elem;
    type Saved;
    fn pull<S: IntoIterator<Item = Self::Elem>>(s: S) -> Option<Self>
    where
        Self: Sized;
    fn pull_save<S: IntoIterator<Item = Self::Elem>>(s: S, buf: &mut Self::Saved) -> Option<Self>
    where
        Self: Sized;
}
#[derive(Clone, Copy)]
pub struct Cursor {
    pub x: i32,
}
impl Iterator for Cursor {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.x == 3 {
            None
        } else {
            self.x += 1;
            Some(self.x)
        }
    }
}
#[derive(Clone, Copy)]
pub struct Duo {
    pub a: i32,
    pub b: i32,
}
impl Group for Duo {
    type Elem = i32;
    type Saved = Option<i32>;
    fn pull<S: IntoIterator<Item = i32>>(s: S) -> Option<Self> {
        let mut it = s.into_iter();
        Some(Duo {
            a: it.next()?,
            b: it.next()?,
        })
    }
    fn pull_save<S: IntoIterator<Item = i32>>(s: S, buf: &mut Option<i32>) -> Option<Self> {
        let mut it = s.into_iter();
        let a = it.next()?;
        if let Some(b) = it.next() {
            Some(Duo { a, b })
        } else {
            *buf = Some(a);
            None
        }
    }
}
pub fn take<I: Iterator<Item = T::Elem>, T: Group>(i: &mut I) -> Option<T> {
    T::pull(i)
}
pub fn save<I: Iterator<Item = T::Elem>, T: Group>(i: &mut I, buf: &mut T::Saved) -> Option<T> {
    T::pull_save(i, buf)
}
pub fn run(i: &mut Cursor) -> Option<Duo> {
    take(i)
}
pub fn run_save(i: &mut Cursor, buf: &mut Option<i32>) -> Option<Duo> {
    save(i, buf)
}
pub trait Extension: Iterator {
    fn gather<T: Group>(&mut self) -> Option<T>
    where Self: Sized + Iterator<Item = T::Elem> {
        T::pull(self)
    }
    fn exact<T: Group>(mut self) -> Option<T>
    where Self: Sized + Iterator<Item = T::Elem> {
        match self.gather() {
            one @ Some(_) => match self.next() {
                Some(_) => None,
                None => one,
            },
            _ => None,
        }
    }
}
impl<I: Iterator + ?Sized> Extension for I {}
pub fn wrapped(i: Cursor) -> Option<Duo> { i.exact() }

pub fn ambiguous<I, J, T>(i: &mut I, j: &mut J) -> (Option<T>, Option<T>)
where
    I: Iterator<Item = T::Elem>,
    J: Iterator<Item = T::Elem>,
    T: Group,
{
    (T::pull(i), T::pull(j))
}
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "borrowed.rs"
            source.write_text(source_text)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            blocked = {f["name"]: f["todo"] for f in report["functions"] if f["todo"]}
            self.assertEqual(blocked, {"ambiguous": "conflicting iterator method witnesses"})
            oracle = root / "oracle.rs"
            oracle.write_text(source_text + r"""
fn main() {
    for buffered in [false, true] {
        let mut c = Cursor { x: 0 };
        let mut buf = None;
        for _ in 0..3 {
            let pair = if buffered { run_save(&mut c, &mut buf) } else { run(&mut c) };
            let (a, b) = pair.map(|d| (d.a, d.b)).unwrap_or((-1, -1));
            println!("{} {} {} {}", a, b, c.x, buf.unwrap_or(-1));
        }
    }
    for x in 0..=3 {
        let (a, b) = wrapped(Cursor { x }).map(|d| (d.a, d.b)).unwrap_or((-1, -1));
        println!("{a} {b}");
    }
}
""")
            subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", root / "oracle"],
                check=True,
            )
            rows = subprocess.check_output([root / "oracle"], text=True).splitlines()
            self.assertEqual(len(rows), 10)
            with (port / "port.blood").open("a") as out:
                out.write(r"""
impl BaTrait_Extension for Cursor {}
impl BaIterMethod_Group_pull<Cursor> for Duo {
    fn apply(mut source: Cursor) -> Option<Self> { Duo_pull___mut_Cursor(mut source) }
}
impl BaIterMethod_Group_pull_save<Cursor, Option<i32>> for Duo {
    fn apply(mut source: Cursor, mut buffer: Option<i32>) -> Option<Self> {
        Duo_pull_save___mut_Cursor(mut source, mut buffer)
    }
}
""")
                params = "<i32, Cursor, i32, Option<i32>, Duo>"
                for label, plain, saved in [
                    ("generic", "take" + params, "save" + params),
                    ("specialization", "take__Cursor_Duo", "save__Cursor_Duo"),
                    ("caller", "run", "run_save"),
                ]:
                    for function, args, results in [
                        (plain, "mut c", rows[:3]),
                        (saved, "mut c, mut buf", rows[3:6]),
                    ]:
                        out.write(f'test "{label} {function}" {{\n')
                        out.write("    let c = Cursor { x: 0 }\n")
                        out.write("    let buf: Option<i32> = .None\n")
                        for index, row in enumerate(results):
                            a, b, cursor, buffer = row.split()
                            out.write(f"    let pair{index} = {function}({args})\n")
                            if a == "-1":
                                out.write(f"    assert pair{index}.is_none()\n")
                            else:
                                out.write(f"""
    let d{index} = pair{index}.unwrap_or(Duo {{ a: -1, b: -1 }})
    assert d{index}.a == {a}
    assert d{index}.b == {b}
""")
                            out.write(f"    assert c.x == {cursor}\n")
                            out.write(f"    assert buf.unwrap_or(-1) == {buffer}\n")
                        out.write("}\n")
                for function in ["exact" + params, "exact__Cursor_Duo", "wrapped"]:
                    out.write(f'test "forward {function}" {{\n')
                    for index, row in enumerate(rows[6:]):
                        a, b = row.split()
                        out.write(f"    let r{index} = {function}(Cursor {{ x: {index} }})\n")
                        if a == "-1":
                            out.write(f"    assert r{index}.is_none()\n")
                        else:
                            out.write(f"""
    let d{index} = r{index}.unwrap_or(Duo {{ a: -1, b: -1 }})
    assert d{index}.a == {a}
    assert d{index}.b == {b}
""")
                    out.write("}\n")
            self.check_native(root, port, 9)

    def test_into_iter_bound_survives_generic_forwarding(self):
        source_text = r"""
pub trait Reduce<V>: Iterator {
    fn reduce_values(self) -> V;
}
#[derive(Copy, Clone)]
pub struct Start { pub x: i32 }
#[derive(Copy, Clone)]
pub struct Cursor { pub x: i32 }
impl Iterator for Cursor {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.x == 0 { None } else { self.x -= 1; Some(self.x) }
    }
}
impl IntoIterator for Start {
    type Item = i32;
    type IntoIter = Cursor;
    fn into_iter(self) -> Cursor { Cursor { x: self.x + 1 } }
}
impl Reduce<i64> for Cursor {
    fn reduce_values(mut self) -> i64 {
        let mut t = 1i64;
        while let Some(n) = self.next() {
            t = t * 10 + n as i64;
        }
        t
    }
}
pub fn dispatch<V, I: IntoIterator>(start: I) -> V
where I::IntoIter: Reduce<V>
{
    start.into_iter().reduce_values()
}
pub fn forward<R, J: IntoIterator>(start: J) -> R
where J::IntoIter: Reduce<R> { dispatch(start) }
pub fn run(s: Start) -> i64 { forward(s) }
pub struct Hold<I: Iterator, F> { pub iter: I, pub tag: F, pub last: Option<I::Item> }
pub trait Extra: Iterator {
    fn consume(&mut self) -> Option<Self::Item> { self.next() }
    fn stash<F>(mut self, tag: F) -> Hold<Self, F> where Self: Sized {
        let last = self.next();
        Hold { iter: self, tag, last }
    }
}
impl<I: Iterator + ?Sized> Extra for I {}
pub fn make<I: IntoIterator, F>(i: I, f: F) -> Hold<I::IntoIter, F> {
    Extra::stash(i.into_iter(), f)
}
pub fn tagged(s: Start, tag: i16) -> Hold<Cursor, i16> { make(s, tag) }
pub trait Choose: Iterator {
    fn pick<T>(self, a: T, _b: T) -> T where Self: Sized { a }
}
impl Choose for Cursor {
    fn pick<T>(self, _a: T, b: T) -> T { b }
}
pub fn choose<I: IntoIterator, T>(i: I, a: T, b: T) -> T
where I::IntoIter: Choose {
    Choose::pick(i.into_iter(), a, b)
}
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "projected.rs"
            source.write_text(source_text)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual([f["name"] for f in report["functions"] if f["todo"]], ["choose"])
            oracle = root / "oracle.rs"
            oracle.write_text(source_text + r"""
fn main() {
    for x in [-1, 0, 4] {
        let h = tagged(Start { x }, 15);
        println!("{} {} {} {}", run(Start { x }), h.tag, h.iter.x, h.last.unwrap_or(-1));
    }
}
""")
            subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", root / "oracle"],
                check=True,
            )
            expected = subprocess.check_output([root / "oracle"], text=True).splitlines()
            with (port / "port.blood").open("a") as out:
                out.write(r"""
impl BaTrait_Reduce<i64> for Cursor {
    fn reduce_values_V(move arg0: Self) -> i64 { Cursor_reduce_values(arg0) }
}
impl BaTrait_Extra<i32> for Cursor {}
""")
                for label, function in [
                    ("generic", "dispatch<i64, i32, Cursor, Start>"),
                    ("generic forwarder", "forward<i64, i32, Cursor, Start>"),
                    ("specialization", "dispatch__i64_Start"),
                    ("caller", "run"),
                ]:
                    out.write(f'test "{label} into iterator bound" {{\n')
                    for x, row in zip([-1, 0, 4], expected, strict=True):
                        value = row.split()[0]
                        out.write(f"    assert {function}(Start {{ x: {x} }}) == {value}i64\n")
                    out.write("}\n")
                for function in ["make<i32, Cursor, Start, i16>", "make__Start_i16", "tagged"]:
                    out.write(f'test "projected default {function}" {{\n')
                    for index, row in enumerate(expected):
                        _, tag, cursor, last = row.split()
                        x = [-1, 0, 4][index]
                        out.write(f"""
    let h{index} = {function}(Start {{ x: {x} }}, 15i16)
    assert h{index}.tag == {tag}i16
    assert h{index}.iter.x == {cursor}
    assert h{index}.last.unwrap_or(-1) == {last}
""")
                    out.write("}\n")
            self.check_native(root, port, 7)

    def test_static_item_mapper_at_tail_loop_exit(self):
        source_text = r"""
pub trait Convert<T> {
    type Output;
    fn scale(v: T) -> Self::Output;
}
#[derive(Copy, Clone)]
pub struct Cursor { pub n: i32 }
impl Iterator for Cursor {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.n == 0 { return None; }
        self.n -= 1;
        Some(self.n)
    }
}
#[derive(Copy, Clone)]
pub struct Scaler { pub n: i32 }
impl Convert<i32> for Scaler {
    type Output = i64;
    fn scale(v: i32) -> i64 { (v * 7 + 2) as i64 }
}
pub fn advance<I: Iterator, F: Convert<I::Item>>(
    iter: &mut I, mut skip: usize, _op: &F
) -> Option<F::Output> {
    loop {
        if skip == 0 { break iter.next().map(F::scale); }
        if iter.next().is_none() { break None; }
        skip -= 1;
    }
}
pub fn run(c: &mut Cursor, n: usize, op: &Scaler) -> Option<i64> { advance(c, n, op) }
pub fn nested(c: &mut Cursor) -> Option<i32> {
    let v = loop { break c.next(); };
    v.map(|x| x + 1)
}
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "tail.rs"
            source.write_text(source_text)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(
                [f["name"] for f in report["functions"] if f["todo"]], ["nested"]
            )
            oracle = root / "oracle.rs"
            oracle.write_text(source_text + r"""
fn main() {
    for skip in [0, 1, 2, 3, 5] {
        let mut c = Cursor { n: 3 };
        let value = run(&mut c, skip, &Scaler { n: 0 });
        println!("{} {} {}", skip, value.unwrap_or(-1), c.n);
    }
}
""")
            subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", root / "oracle"],
                check=True,
            )
            rows = subprocess.check_output([root / "oracle"], text=True).splitlines()
            with (port / "port.blood").open("a") as out:
                out.write(r"""
impl BaTrait_Convert<i32, i64> for Scaler {
    fn scale_T(move arg0: i32) -> i64 { Scaler_scale(arg0) }
}
""")
                for label, function in [
                    ("generic", "advance<i32, Cursor, i64, Scaler>"),
                    ("specialized", "advance__Cursor_Scaler"),
                    ("caller", "run"),
                ]:
                    out.write(f'test "{label} map at tail loop exit" {{\n')
                    out.write("    let op = Scaler { n: 0 }\n")
                    for row in rows:
                        skip, value, remaining = row.split()
                        expected = ".None" if value == "-1" else f".Some({value})"
                        out.write(f"""
    let c{skip} = Cursor {{ n: 3 }}
    assert {function}(mut c{skip}, {skip}u64, op) == Option<i64>{expected}
    assert c{skip}.n == {remaining}
""")
                    out.write("}\n")
            self.check_native(root, port, 3)

    def test_cached_item_is_taken_once_before_resuming_iteration(self):
        source_text = r"""
pub struct Data { pub n: i32 }
#[derive(Clone, Copy)]
pub struct Counter { pub n: i32 }
impl Iterator for Counter {
    type Item = Data;
    fn next(&mut self) -> Option<Data> {
        self.n += 1;
        if self.n == 2 { None } else { Some(Data { n: self.n }) }
    }
}
pub fn cached<I: Iterator>(slot: &mut Option<I::Item>, i: &mut I) -> Option<I::Item> {
    if let full @ Some(..) = slot.take() { return full; }
    i.next()
}
pub fn run(s: &mut Option<Data>, c: &mut Counter) -> Option<Data> { cached(s, c) }
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "cached.rs"
            source.write_text(source_text)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            oracle = root / "oracle.rs"
            oracle.write_text(source_text + r"""
fn main() {
    let mut slot = Some(Data { n: 42 });
    let mut c = Counter { n: 0 };
    for _ in 0..4 {
        let item = run(&mut slot, &mut c);
        assert!(slot.is_none());
        println!("{} {}", item.map_or(-1, |x| x.n), c.n);
    }
}
""")
            subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", root / "oracle"],
                check=True,
            )
            rows = subprocess.check_output([root / "oracle"], text=True).splitlines()
            with (port / "port.blood").open("a") as out:
                for label, function in [
                    ("generic", "cached<Data, Counter>"),
                    ("specialized", "cached__Counter"),
                    ("caller", "run"),
                ]:
                    out.write(f"""
test "{label} cached item" {{
    let slot = Option<Data>.Some(Data {{ n: 42 }})
    let c = Counter {{ n: 0 }}
""")
                    for row in rows:
                        value, count = row.split()
                        out.write(f"""
    match {function}(mut slot, mut c) {{
        .Some(x) => assert x.n == {value},
        .None => assert {value} == -1i32
    }}
    assert slot.is_none()
    assert c.n == {count}
""")
                    out.write("}\n")
            self.check_native(root, port, 3)

    def test_higher_ranked_shared_input_then_move_the_noncopy_item(self):
        source_text = r"""
pub trait Inspect<T> {
    type Key;
    fn inspect(&mut self, input: T) -> Self::Key;
}
pub struct Data { pub n: i32 }
#[derive(Copy, Clone)]
pub struct Reader { pub n: i32 }
impl Iterator for Reader {
    type Item = Data;
    fn next(&mut self) -> Option<Data> {
        if self.n == 0 { return None; }
        self.n -= 1;
        Some(Data { n: self.n })
    }
}
#[derive(Copy, Clone)]
pub struct Recorder { pub seen: i32 }
impl<'a> Inspect<&'a Data> for Recorder {
    type Key = i32;
    fn inspect(&mut self, input: &'a Data) -> i32 {
        self.seen = self.seen * 10 + input.n;
        self.seen
    }
}
pub fn watch<I, F, K>(iter: &mut I, action: &mut F) -> Option<(K, I::Item)>
where I: Iterator, F: for<'a> Inspect<&'a I::Item, Key = K> {
    let x = iter.next()?;
    let key = action.inspect(&x);
    Some((key, x))
}
pub fn run(r: &mut Reader, c: &mut Recorder) -> Option<(i32, Data)> {
    watch(r, c)
}
pub fn escaping<'a, I, F, K>(x: &'a I::Item, action: &mut F) -> K
where I: Iterator, F: Inspect<&'a I::Item, Key = K> {
    action.inspect(x)
}
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "inspect.rs"
            port = root / "port"
            source.write_text(source_text)
            subprocess.run([*CLI, source, port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(
                [f["name"] for f in report["functions"] if f["todo"]], ["escaping"]
            )
            oracle = root / "oracle.rs"
            oracle.write_text(source_text + r"""
fn main() {
    let mut r = Reader { n: 3 };
    let mut c = Recorder { seen: 5 };
    while let Some((key, item)) = run(&mut r, &mut c) {
        println!("{} {}", key, item.n);
    }
    println!("{} {}", r.n, c.seen);
}
""")
            subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", root / "oracle"],
                check=True,
            )
            rows = subprocess.check_output([root / "oracle"], text=True).splitlines()
            remaining, trace = rows.pop().split()
            with (port / "port.blood").open("a") as out:
                out.write(r"""
impl BaTrait_Inspect<Data, i32> for Recorder {
    fn inspect_ref_T(mut arg0: Self, arg1: Data) -> i32 {
        Recorder_inspect(mut arg0, arg1)
    }
}
""")
                for label, function in [
                    ("generic", "watch<Data, Reader, Recorder, i32>"),
                    ("specialized", "watch__Reader_Recorder_i32"),
                    ("caller", "run"),
                ]:
                    out.write(f"""
test "{label} read then move" {{
    let r = Reader {{ n: 3 }}
    let c = Recorder {{ seen: 5 }}
""")
                    for row in rows:
                        key, value = row.split()
                        out.write(f"""
    match {function}(mut r, mut c) {{
        .Some(v) => {{ assert v.0 == {key}; assert v.1.n == {value} }},
        .None => assert false
    }}
""")
                    out.write(f"""
    assert {function}(mut r, mut c).is_none()
    assert r.n == {remaining}
    assert c.seen == {trace}
}}
""")
            self.check_native(root, port, 3)
