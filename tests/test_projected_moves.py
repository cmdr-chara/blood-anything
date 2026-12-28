import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest


SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

SOURCE = r"""
pub trait Supply {
    type Item;
    fn take(&mut self) -> Self::Item;
}
pub trait Apply<T> {
    type Out;
    fn apply(&mut self, input: T) -> Self::Out;
}
pub fn forward<'a, S: Supply, A: Apply<S::Item>>(s: &'a mut S, a: &mut A) -> A::Out {
    a.apply(s.take())
}
pub fn through<'a, S: Supply, A: Apply<S::Item>>(s: &'a mut S, a: &mut A) -> A::Out {
    forward(s, a)
}
#[derive(Clone, Copy)]
pub struct Counter { pub n: u32 }
impl Supply for Counter {
    type Item = u32;
    fn take(&mut self) -> u32 { self.n += 1; self.n }
}
#[derive(Clone, Copy)]
pub struct Accum { pub n: u32 }
impl Apply<u32> for Accum {
    type Out = u32;
    fn apply(&mut self, input: u32) -> u32 { self.n = self.n * 10 + input; self.n }
}
pub fn twice(s: &mut Counter, a: &mut Accum) -> u32 {
    let first = forward(s, a);
    first + through(s, a)
}
pub struct Resource { pub n: u32 }
impl Drop for Resource { fn drop(&mut self) { panic!() } }
pub fn pass<T>(x: T) -> T { x }
pub fn rejected(x: Resource) -> Resource { pass(x) }
pub struct Token { pub n: u32 }
pub struct Source { pub n: u32 }
pub struct Sink { pub n: u32 }
impl Supply for Source {
    type Item = Token;
    fn take(&mut self) -> Token { self.n += 1; Token { n: self.n } }
}
impl Apply<Token> for Sink {
    type Out = Token;
    fn apply(&mut self, input: Token) -> Token {
        self.n = self.n * 10 + input.n;
        input
    }
}
pub trait Packed<T> {
    type Result;
}
pub fn nested<S: Supply, A: Packed<Option<S::Item>>>(a: A::Result) -> A::Result { a }
"""

ORACLE = """
fn main() {
    let mut s = Counter { n: 0 };
    let mut a = Accum { n: 0 };
    assert_eq!(forward(&mut s, &mut a), 1);
    assert_eq!(through(&mut s, &mut a), 12);
    assert_eq!(forward(&mut s, &mut a), 123);
    assert_eq!(through(&mut s, &mut a), 1234);
    assert_eq!(twice(&mut s, &mut a), 135801);
    assert_eq!((s.n, a.n), (6, 123456));

    let mut s = Source { n: 0 };
    let mut a = Sink { n: 0 };
    let x = forward(&mut s, &mut a);
    let y = through(&mut s, &mut a);
    assert_eq!((x.n, y.n, s.n, a.n), (1, 2, 2, 12));
}
"""

# The generic trait ABI is public. Supply its parameterized impls by
# forwarding to the translated concrete methods.
DIRECT = """
namespace baport

impl BaTrait_Apply<u32, u32> for Accum {
    fn apply_T(mut this: Accum, move input: u32) -> u32 { Accum_apply(mut this, input) }
}

test "apply an owned item twice" {
    let s = Counter { n: 0 }
    let a = Accum { n: 0 }
    assert forward<u32, Counter, u32, Accum>(mut s, mut a) == 1
    assert through<u32, Counter, u32, Accum>(mut s, mut a) == 12
    assert forward__Counter_Accum(mut s, mut a) == 123
    assert through__Counter_Accum(mut s, mut a) == 1234
    assert twice(mut s, mut a) == 135801
    assert s.n == 6
    assert a.n == 123456
}

impl BaTrait_Apply<Token, Token> for Sink {
    fn apply_T(mut this: Sink, move input: Token) -> Token { Sink_apply(mut this, move input) }
}

test "forward a noncopy token" {
    let s = Source { n: 0 }
    let a = Sink { n: 0 }
    let x = forward<Token, Source, Token, Sink>(mut s, mut a)
    let y = through<Token, Source, Token, Sink>(mut s, mut a)
    assert x.n == 1
    assert y.n == 2
    assert a.n == 12
    assert s.n == 2
}
"""


BORROWS = """
use std::borrow::Borrow;
pub trait Measure<T>: Borrow<[u32]> {
    type Out;
    fn width(&self) -> usize { self.borrow().len() }
}
impl<T> Measure<T> for Vec<u32> { type Out = Vec<T>; }
pub struct Group<I: Iterator, B> { pub extra: I, pub other: I::Item, pub data: B }
impl<I: Iterator, B: Measure<I::Item>> Group<I, B> {
    pub fn width(&self) -> usize { self.data.width() }
}
pub fn extend<I: Iterator>(group: &mut Group<I, Vec<u32>>) -> usize {
    let before = group.width();
    group.data.push(42);
    10 * before + group.width()
}
impl<I: Iterator, B: Measure<I::Item>> Group<I, B> {
    pub fn consume(self) -> usize {
        let Self { data, .. } = self;
        data.borrow().len()
    }
}
pub fn finish<I: Iterator>(group: Group<I, Vec<u32>>) -> usize {
    let size = group.width();
    size * 100 + group.consume()
}
#[derive(Copy, Clone)]
pub struct Stream { pub n: u32 }
impl Iterator for Stream {
    type Item = u32;
    fn next(&mut self) -> Option<u32> { None }
}
pub fn caller(mut group: Group<Stream, Vec<u32>>) -> usize {
    let first = extend(&mut group);
    first + finish(group)
}
struct Guard;
impl Drop for Guard {
    fn drop(&mut self) { panic!("drop ran") }
}
pub trait Changed<T>: Borrow<[u32]> {
    type Out;
    fn width(&self) -> usize { self.borrow().len() }
}
impl<T> Changed<T> for Vec<u32> {
    type Out = Vec<T>;
    fn width(&self) -> usize {
        let _guard = Guard;
        let view: &[u32] = self.borrow();
        view.len()
    }
}
pub fn look<I: Iterator, B: Changed<I::Item>>(group: &Group<I, B>) -> usize {
    group.data.width()
}
pub fn reject<I: Iterator>(group: &Group<I, Vec<u32>>) -> usize {
    look(group)
}
"""

BORROW_ORACLE = """
fn sample() -> Group<Stream, Vec<u32>> {
    Group { extra: Stream { n: 0 }, other: 1, data: vec![7] }
}

fn main() {
    let mut group = sample();
    assert_eq!(group.width(), 1);
    assert_eq!(extend(&mut group), 12);
    assert_eq!(extend(&mut group), 23);
    assert_eq!(group.data, vec![7, 42, 42]);
    assert_eq!(finish(group), 303);
    assert_eq!(finish(sample()), 101);
    assert_eq!(caller(sample()), 214);
    assert!(std::panic::catch_unwind(|| reject(&sample())).is_err());
}
"""

BORROW_DIRECT = """
namespace baport

impl BaTrait_Measure<u32, Vec<u32>> for Vec<u32> {
    fn width_T(arg0: Vec<u32>) -> u64 { width__std__vec__Vec_u32__u32(arg0) }
}

fn sample() -> Group<Stream, Vec<u32>, u32> {
    let data: Vec<u32> = Vec.new()
    data.push(7)
    Group<Stream, Vec<u32>, u32> { extra: Stream { n: 0 }, other: 1, data: move data }
}

test "shared observation preserves storage until consumption" {
    let group = sample()
    assert Group_I__B__width<u32, Stream, Vec<u32>, Vec<u32>>(group) == 1
    assert Group_I__B__width__Stream_std__vec__Vec_u32_(group) == 1
    assert extend<u32, Stream>(mut group) == 12
    assert extend__Stream(mut group) == 23
    assert group.data[0] == 7
    assert group.data[2] == 42
    assert finish<u32, Stream>(move group) == 303
    assert finish__Stream(move sample()) == 101
    assert caller(move sample()) == 214
}
"""


GETTERS = """
pub struct Counts<I> { pub count: u32, pub inner: I }
impl<I> Counts<I> {
    pub fn current(&self) -> u32 { self.count }
}
pub struct Holder<I, B> { pub info: Counts<I>, pub data: B }
impl<I, B> Holder<I, B> {
    pub fn info(&self) -> &Counts<I> { &self.info }
    pub fn trap(&self) -> &Counts<I> {
        assert!(self.info.count < 7);
        &self.info
    }
}
pub fn change<I>(x: &mut Holder<I, Vec<u32>>) -> u32 {
    let before = x.info().current();
    x.info.count += 1;
    x.data.push(before);
    before * 10 + x.info().current()
}
pub fn trap_call<I>(x: &Holder<I, Vec<u32>>) -> u32 { x.trap().current() }
pub fn twice(x: &mut Holder<u32, Vec<u32>>) -> u32 { change(x) + change(x) }
"""

GETTER_ORACLE = """
fn main() {
    let mut x = Holder { info: Counts { count: 3, inner: 9u32 }, data: vec![] };
    assert_eq!(change(&mut x), 34);
    assert_eq!(change::<u32>(&mut x), 45);
    assert_eq!(twice(&mut x), 123);
    assert_eq!(x.info.count, 7);
    assert_eq!(x.info.inner, 9);
    assert_eq!(x.data, vec![3, 4, 5, 6]);
    assert!(std::panic::catch_unwind(|| trap_call(&x)).is_err());
}
"""

GETTER_DIRECT = """
namespace baport
test "a getter reads the same field after mutation" {
    let info = Counts<u32> { count: 3, inner: 9 }
    let x = Holder<u32, Vec<u32>> { info: move info, data: [] }
    assert change<u32>(mut x) == 34
    assert change__u32(mut x) == 45
    assert twice(mut x) == 123
    assert x.info.count == 7
    assert x.info.inner == 9
    assert x.data.len() == 4
    assert x.data[0] == 3
    assert x.data[3] == 6
}
"""


LOANS = """
use std::borrow::BorrowMut;
pub fn advance<T: BorrowMut<[u32]>>(input: &mut T) -> usize {
    let xs = input.borrow_mut();
    let mut at = xs.len();
    for (i, value) in xs.iter().enumerate().rev() {
        if *value == 0 { continue }
        at = i;
        break;
    }
    if at < xs.len() { xs[at] -= 1 }
    at
}
pub fn twice(input: &mut Vec<u32>) -> usize {
    advance(input) * 10 + advance(input)
}
"""

LOAN_ORACLE = """
struct Tracked { calls: u32, data: Vec<u32> }
impl std::borrow::Borrow<[u32]> for Tracked {
    fn borrow(&self) -> &[u32] { &self.data[1..] }
}
impl BorrowMut<[u32]> for Tracked {
    fn borrow_mut(&mut self) -> &mut [u32] {
        self.calls += 1;
        &mut self.data[1..]
    }
}
fn main() {
    let mut x = vec![2u32, 1, 1, 0];
    assert_eq!(advance(&mut x), 2);
    assert_eq!(advance::<Vec<u32>>(&mut x), 1);
    assert_eq!(twice(&mut x), 0);
    assert_eq!(x, vec![0; 4]);
    assert_eq!(advance(&mut x), 4);
    let mut y = Tracked { calls: 0, data: vec![4, 2, 1] };
    assert_eq!(advance(&mut y), 1);
    assert_eq!(y.calls, 1);
    assert_eq!(y.data, vec![4, 2, 0]);
    assert_eq!(advance(&mut y), 0);
    assert_eq!(y.calls, 2);
    assert_eq!(y.data, vec![4, 1, 0]);
}
"""

LOAN_DIRECT = """
namespace baport
struct Tracked { calls: u32, data: Vec<u32> }
impl BaTrait_std_borrow_BorrowMut for Tracked {
    fn borrow_mut__u32_(mut arg0: Tracked) -> [u32] {
        arg0.calls += 1
        arg0.data[1..]
    }
}
test "one mutable loan per call" {
    let x: Vec<u32> = [2, 1, 1, 0]
    assert advance<Vec<u32>>(mut x) == 2
    assert advance__std__vec__Vec_u32_(mut x) == 1
    assert twice(mut x) == 0
    assert x[0] == 0
    assert advance<Vec<u32>>(mut x) == 4
    let y = Tracked { calls: 0, data: [4, 2, 1] }
    assert advance<Tracked>(mut y) == 1
    assert y.calls == 1
    assert y.data[2] == 0
    assert advance<Tracked>(mut y) == 0
    assert y.calls == 2
    assert y.data[1] == 1
    assert y.data[0] == 4
}
"""


PARTIAL = """
pub trait Feed {
    type Item;
    fn take(&mut self) -> Self::Item;
}
pub trait Pick<T> {
    type Out;
    fn choose<F: Feed<Item = T>>(&self, src: &mut F) -> Self::Out;
}
impl<T> Pick<T> for Vec<u32> {
    type Out = T;
    fn choose<F: Feed<Item = T>>(&self, src: &mut F) -> T {
        if self.len() > 1 { let _unused = src.take(); }
        src.take()
    }
}
pub struct State<F, P> { pub src: F, pub picks: P }
impl<F: Feed, P: Pick<F::Item>> State<F,P> {
    pub fn step(&mut self) -> P::Out { self.picks.choose(&mut self.src) }
}
pub fn run<S: Feed>(st: &mut State<S, Vec<u32>>) -> S::Item { st.step() }
pub struct Token { pub n: u32 }
pub struct Source { pub n: u32 }
impl Feed for Source {
    type Item = Token;
    fn take(&mut self) -> Token { self.n += 1; Token { n: self.n } }
}
pub fn concrete(st: &mut State<Source, Vec<u32>>) -> Token { run(st) }
pub struct Resource { pub n: u32 }
impl Drop for Resource { fn drop(&mut self) { panic!() } }
impl Feed for Resource {
    type Item = u32;
    fn take(&mut self) -> u32 { self.n }
}
pub fn reject(st: &mut State<Resource, Vec<u32>>) -> u32 { run(st) }
"""

PARTIAL_ORACLE = """
fn main() {
    let mut st = State { src: Source { n: 0 }, picks: vec![2u32] };
    assert_eq!(st.picks.choose(&mut st.src).n, 1);
    st.picks.push(3);
    assert_eq!(st.step().n, 3);
    assert_eq!(run(&mut st).n, 5);
    assert_eq!(concrete(&mut st).n, 7);
    assert_eq!(st.src.n, 7);
}
"""

PARTIAL_DIRECT = """
namespace baport
test "vector impl retains the generic source and non Copy item" {
    let st = State<Source, Vec<u32>> { src: Source { n: 0 }, picks: [2] }
    let a = std__vec__Vec_u32__choose<Token, Source>(st.picks, mut st.src)
    assert a.n == 1
    st.picks.push(3)
    let b = State_F__P__step__F_std__vec__Vec_u32_<Token, Source>(mut st)
    assert b.n == 3
    let c = run<Token, Source>(mut st)
    assert c.n == 5
    let d = concrete(mut st)
    assert d.n == 7
    assert st.src.n == 7
}
"""


SNAPSHOT_PARTIAL = """
use std::cell::Cell;

pub trait Position { fn position(&self) -> u32; }
#[derive(Clone, Copy)]
pub struct CopyReader { pos: u32 }
impl Position for CopyReader { fn position(&self) -> u32 { self.pos } }
pub struct SliceReader<'a> { bytes: &'a [u8], index: usize }
impl<'a> Position for SliceReader<'a> {
    fn position(&self) -> u32 { self.bytes.len() as u32 + self.index as u32 }
}
pub struct CellReader<'a> { bytes: &'a [u8], index: Cell<u32> }
impl<'a> Position for CellReader<'a> {
    fn position(&self) -> u32 { self.bytes.len() as u32 + self.index.get() }
}

pub trait Visit {
    type Out;
    fn visit(self, value: u32) -> Self::Out;
}
pub struct Plus(pub u32);
impl Visit for Plus {
    type Out = u32;
    fn visit(self, value: u32) -> u32 { value + self.0 }
}
#[derive(Clone, Copy)]
pub struct CopyPlus(pub u32);
impl Visit for CopyPlus {
    type Out = u32;
    fn visit(self, value: u32) -> u32 { value + self.0 }
}

pub struct Parser<R> { read: R, scratch: Vec<u8> }
fn apply(f: impl FnOnce(u32) -> u32) -> u32 { f(2) }
impl<R: Position> Parser<R> {
    fn error(&self, code: u32) -> u32 {
        self.read.position() + code + self.scratch.len() as u32
    }
    pub fn fix(&self) -> u32 { apply(move |code| self.error(code)) }
    pub fn finish<V: Visit>(&mut self, visitor: V) -> V::Out {
        self.scratch.push(1);
        visitor.visit(self.fix())
    }
}

pub fn run<V: Visit>(n: u32, visitor: V) -> V::Out {
    let data = [n as u8, 2, 3];
    let mut parser = Parser {
        read: SliceReader {
            bytes: &data[..((n % 3 + 1) as usize)],
            index: (n % 2) as usize,
        },
        scratch: vec![4],
    };
    parser.finish(visitor)
}
pub fn concrete(n: u32) -> u32 { run(n, Plus(3)) }
pub fn copy_case(n: u32) -> u32 {
    let mut parser = Parser {
        read: CopyReader { pos: n % 7 },
        scratch: vec![n as u8],
    };
    parser.finish(CopyPlus(3))
}
pub fn reject<V: Visit>(n: u32, visitor: V) -> V::Out {
    let data = [n as u8, 2];
    let mut parser = Parser {
        read: CellReader { bytes: &data, index: Cell::new(n % 2) },
        scratch: vec![4],
    };
    parser.finish(visitor)
}
"""

SNAPSHOT_PARTIAL_ORACLE = """
fn main() {
    assert_eq!(run(5, Plus(3)), 11);
    assert_eq!(run(4, Plus(7)), 13);
    assert_eq!(concrete(5), 11);
    assert_eq!(copy_case(5), 12);
    assert_eq!(copy_case(11), 11);
}
"""

SNAPSHOT_PARTIAL_DIRECT = """
namespace baport
fn slice_parser() -> Parser<SliceReader> {
    Parser<SliceReader> { read: SliceReader { bytes: [1u8, 2u8], index: 1u64 }, scratch: [4u8] }
}
fn copy_parser() -> Parser<CopyReader> {
    Parser<CopyReader> { read: CopyReader { pos: 5u32 }, scratch: [7u8] }
}
test "snapshot receiver partial instance keeps visitor generic" {
    assert run<u32, Plus>(5u32, move Plus { field0: 3 }) == 11
    assert run<u32, Plus>(4u32, move Plus { field0: 7 }) == 13
    assert concrete(5u32) == 11
    assert copy_case(5u32) == 12
    assert copy_case(11u32) == 11
    let copy = copy_parser()
    assert Parser_R__finish<CopyReader, u32, CopyPlus>(mut copy, move CopyPlus { field0: 3 }) == 12
    let slice = slice_parser()
    assert Parser_R__finish__SliceReader_____V<u32, Plus>(mut slice, move Plus { field0: 3 }) == 10
}
"""


SHARED_METHOD = """
pub trait Score {
    type Point;
    fn score(&self) -> u32;
}
pub struct Table<S: Score> { pub src: S, pub factor: u32 }
pub trait Lookup<T> {
    type Out;
    fn read<S: Score<Point = T>>(&self, table: &Table<S>) -> Self::Out;
}
pub struct Token { pub n: u32 }
impl<T> Lookup<T> for Vec<u32> {
    type Out = Token;
    fn read<S: Score<Point = T>>(&self, table: &Table<S>) -> Token {
        Token { n: table.src.score() * table.factor + self.len() as u32 }
    }
}
pub struct State<S: Score, K> { pub table: Table<S>, pub keys: K }
impl<S: Score, K: Lookup<S::Point>> State<S, K> {
    pub fn step(&mut self) -> K::Out {
        self.table.factor += 1;
        self.keys.read(&self.table)
    }
    pub fn through(&mut self) -> K::Out { self.step() }
}
pub fn run<X: Score>(st: &mut State<X, Vec<u32>>) -> Token { st.through() }
pub struct Game { pub n: u32 }
impl Score for Game {
    type Point = u32;
    fn score(&self) -> u32 { self.n }
}
pub fn concrete(st: &mut State<Game, Vec<u32>>) -> Token { run(st) }
pub fn temporary<S: Score, K: Lookup<S::Point>>(src: S, keys: K) -> K::Out {
    keys.read(&Table { src, factor: 1 })
}
"""

SHARED_METHOD_ORACLE = """
fn main() {
    let mut st = State {
        table: Table { src: Game { n: 3 }, factor: 0 },
        keys: vec![1u32],
    };
    assert_eq!(st.step().n, 4);
    assert_eq!(st.through().n, 7);
    st.keys.push(2);
    assert_eq!(st.step().n, 11);
    assert_eq!(st.through().n, 14);
    assert_eq!(run(&mut st).n, 17);
    assert_eq!(concrete(&mut st).n, 20);
    assert_eq!(st.table.factor, 6);
}
"""

SHARED_METHOD_DIRECT = """
namespace baport
impl BaTrait_Lookup<u32, Token> for Vec<u32> {}
impl BaMethod_Lookup_read<Table<Game>, Token> for Vec<u32> {
    fn invoke(arg0: Vec<u32>, arg1: Table<Game>) -> Token {
        std__vec__Vec_u32__read<u32, Game>(arg0, arg1)
    }
}
test "forward a generic method over a nested shared source" {
    let table = Table<Game> { src: Game { n: 3 }, factor: 0 }
    let st = State<Game, Vec<u32>> { table: move table, keys: [1] }
    let a = State_S__K__step<u32, Game, Token, Vec<u32>>(mut st)
    assert a.n == 4
    let b = State_S__K__through<u32, Game, Token, Vec<u32>>(mut st)
    assert b.n == 7
    st.keys.push(2)
    let c = State_S__K__step__S_std__vec__Vec_u32_<u32, Game>(mut st)
    assert c.n == 11
    let d = State_S__K__through__S_std__vec__Vec_u32_<u32, Game>(mut st)
    assert d.n == 14
    let e = run<u32, Game>(mut st)
    assert e.n == 17
    let f = concrete(mut st)
    assert f.n == 20
    assert st.table.factor == 6
}
"""


BORROWED_FOLD = r"""
pub struct Steps { pub left: u32 }
pub struct Cursor { pub n: u32 }
impl Iterator for Steps {
    type Item = Cursor;
    fn next(&mut self) -> Option<Self::Item> {
        if self.left == 0 { return None; }
        self.left -= 1;
        Some(Cursor { n: self.left })
    }
}
pub fn twice<B, F>(mut it: Steps, mut init: B, mut f: F) -> B
where F: FnMut(B, Cursor) -> B {
    init = it.by_ref().fold(init, &mut f);
    it.left = 2;
    it.by_ref().fold(init, &mut f)
}
pub fn use_it(it: Steps) -> u32 {
    twice(it, 0u32, |n, x| n * 10 + x.n)
}
pub struct Bad { pub left: u32 }
impl Iterator for Bad {
    type Item = Cursor;
    fn next(&mut self) -> Option<Self::Item> { None }
    fn by_ref(&mut self) -> &mut Self { panic!() }
}
pub fn reject<B, F>(mut it: Bad, init: B, mut f: F) -> B
where F: FnMut(B, Cursor) -> B {
    it.by_ref().fold(init, &mut f)
}
pub struct Shortcut;
impl Iterator for Shortcut {
    type Item = Cursor;
    fn next(&mut self) -> Option<Self::Item> { None }
    fn try_fold<B, F, R>(&mut self, _: B, _: F) -> R { panic!() }
}
pub fn shortcut<B, F>(mut it: Shortcut, init: B, mut f: F) -> B
where F: FnMut(B, Cursor) -> B {
    it.by_ref().fold(init, &mut f)
}
pub struct Rows<I: Iterator> { pub source: I }
impl<I: Iterator> Iterator for Rows<I> {
    type Item = Vec<I::Item>;
    fn next(&mut self) -> Option<Self::Item> {
        match self.source.next() {
            Some(value) => Some(vec![value]),
            None => None,
        }
    }
}
pub fn rows<I: Iterator, B, F>(mut it: Rows<I>, init: B, mut f: F) -> B
where F: FnMut(B, Vec<I::Item>) -> B {
    it.by_ref().fold(init, &mut f)
}
pub fn counted(it: Rows<Steps>) -> u32 {
    rows(it, 0u32, |n, x| n * 10 + x[0].n)
}
pub struct Guard;
impl Drop for Guard { fn drop(&mut self) { panic!() } }
pub fn drops(it: Steps, init: Guard) -> Guard {
    twice(it, init, |a, _| a)
}
"""

FOLD_ORACLE = """
fn main() {
    let out = twice(Steps { left: 3 }, Cursor { n: 0 }, |a, x| Cursor { n: a.n * 10 + x.n });
    assert_eq!(out.n, 21010);
    assert_eq!(use_it(Steps { left: 3 }), 21010);
    assert_eq!(use_it(Steps { left: 0 }), 10);
    let rows = Rows { source: Steps { left: 3 } };
    assert_eq!(counted(rows), 210);
    assert!(std::panic::catch_unwind(|| reject(Bad { left: 1 }, 0, |a, _| a)).is_err());
    assert!(std::panic::catch_unwind(|| shortcut(Shortcut, 0, |a, _| a)).is_err());
    assert!(std::panic::catch_unwind(|| drop(drops(Steps { left: 2 }, Guard))).is_err());
}
"""

FOLD_DIRECT = """
namespace baport
test "move each cursor and accumulator across repeated borrows" {
    let it = Steps { left: 3 }
    let a = Cursor { n: 0 }
    let out = twice<Cursor>(move it, move a, { (move n: Cursor, move x: Cursor) -> Cursor =>
        Cursor { n: n.n * 10 + x.n }
    })
    assert out.n == 21010
    assert use_it(move Steps { left: 3 }) == 21010
    assert use_it(move Steps { left: 0 }) == 10
}
test "forward an owned vector of associated items" {
    let a = Rows<Steps> { source: Steps { left: 3 } }
    let b = Rows<Steps> { source: Steps { left: 3 } }
    let c = Rows<Steps> { source: Steps { left: 3 } }
    assert Rows_I__next<Cursor, Steps>(mut a).is_some()
    assert a.source.left == 2
    let out = rows<Cursor, Steps, u32>(move b, move 0u32, {
        (move n: u32, move x: Vec<Cursor>) -> u32 => n * 10 + x[0].n
    })
    assert out == 210
    assert counted(move c) == 210
}
"""


PROJECTED_ITERATOR = r"""
pub trait Drain<S>: Sized {
    type Iter: Iterator<Item = Self>;
}
pub struct Slot<S, T: Drain<S>> {
    pub marker: S,
    pub values: T::Iter,
}
impl<S, T: Drain<S>> Slot<S, T> {
    pub fn pull(&mut self) -> Option<T> {
        self.values.next()
    }
}
pub struct Token { pub n: u32 }
pub struct Steps { pub left: u32 }
impl Iterator for Steps {
    type Item = Token;
    fn next(&mut self) -> Option<Token> {
        if self.left == 0 { return None; }
        self.left -= 1;
        Some(Token { n: self.left })
    }
}
impl Drain<u32> for Token { type Iter = Steps; }
pub fn caller(x: &mut Slot<u32, Token>) -> Option<Token> { x.pull() }
pub fn next_token<S, T: Drain<S>>(x: &mut Slot<S, T>) -> Option<T> { x.pull() }
pub trait Loose<S> {
    type Iter: Iterator;
}
pub fn borrowed_only_here<S, T: Loose<S>>(x: &mut T::Iter) -> Option<T>
where T::Iter: Iterator<Item = T> {
    x.next()
}
pub struct Count { pub left: u32 }
impl Iterator for Count {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.left == 0 { return None; }
        self.left -= 1;
        Some(self.left)
    }
}
impl Drain<u32> for u32 { type Iter = Count; }
pub fn scalar(x: &mut Slot<u32, u32>) -> Option<u32> { x.pull() }
"""

PROJECTED_ITERATOR_ORACLE = """
fn main() {
    let mut a = Slot::<u32, Token> { marker: 0, values: Steps { left: 2 } };
    assert_eq!(a.pull().unwrap().n, 1);
    assert_eq!(next_token(&mut a).unwrap().n, 0);
    assert!(a.pull().is_none());
    let mut b = Slot::<u32, u32> { marker: 0, values: Count { left: 2 } };
    assert_eq!(b.pull(), Some(1));
    assert_eq!(scalar(&mut b), Some(0));
    assert_eq!(scalar(&mut b), None);
}
"""

PROJECTED_ITERATOR_DIRECT = """
namespace baport
impl BaTrait_Drain<u32, Steps> for Token {
    fn iter_next(mut arg0: Steps) -> Option<Token> { Steps_next(mut arg0) }
}
test "the iterator yields the owner of its projection" {
    let a = Slot<u32, Token, Steps> { marker: 0, values: Steps { left: 2 } }
    let first = Slot_S__T__pull<u32, Steps, Token>(mut a)
    assert first.is_some()
    if first is .Some(x) { assert x.n == 1 }
    let second = next_token<u32, Steps, Token>(mut a)
    assert second.is_some()
    if second is .Some(x) { assert x.n == 0 }
    assert Slot_S__T__pull<u32, Steps, Token>(mut a).is_none()
    let b = Slot<u32, u32, Count> { marker: 0, values: Count { left: 2 } }
    assert Slot_S__T__pull__u32_u32(mut b).unwrap_or(42u32) == 1
    assert scalar(mut b).unwrap_or(42u32) == 0
    assert scalar(mut b).is_none()
}
"""


PROJECTED_FROM = r"""
pub trait Build<Marker, Input> {
    type State: From<Input>;
}
pub fn start<T: Build<M, S>, S, M>(x: S) -> T::State { T::State::from(x) }
pub fn relay<Src, Tag, Dst: Build<Tag, Src>>(x: Src) -> Dst::State {
    start::<Dst, Src, Tag>(x)
}
pub struct Source { pub n: u32 }
pub struct Token { pub n: u32 }
pub struct State { pub left: u32 }
impl From<Source> for State {
    fn from(input: Source) -> Self { State { left: input.n + 1 } }
}
impl From<u32> for State {
    fn from(input: u32) -> Self { State { left: input + 2 } }
}
impl Build<u8, Source> for Token { type State = State; }
impl Build<u8, u32> for u32 { type State = State; }
pub fn scalar(x: u32) -> State { start::<u32, u32, u8>(x) }
pub fn other<T: Build<M, S>, S, M>(x: M) -> T::State
where T::State: From<M> { T::State::from(x) }
pub struct Guard { pub n: u32 }
impl Drop for Guard { fn drop(&mut self) { panic!() } }
impl From<Guard> for State {
    fn from(input: Guard) -> Self { State { left: input.n } }
}
impl Build<u8, Guard> for u64 { type State = State; }
pub fn drop_input(x: Guard) -> State { start::<u64, Guard, u8>(x) }
pub fn again(x: u32) -> u32 { scalar(x).left + x }
"""

PROJECTED_FROM_ORACLE = """
fn main() {
    assert_eq!(start::<Token, Source, u8>(Source { n: 3 }).left, 4);
    assert_eq!(relay::<Source, u8, Token>(Source { n: 4 }).left, 5);
    assert_eq!(start::<u32, u32, u8>(3).left, 5);
    assert_eq!(scalar(4).left, 6);
    assert_eq!(again(4), 10);
    assert!(std::panic::catch_unwind(|| drop_input(Guard { n: 4 })).is_err());
}
"""

PROJECTED_FROM_DIRECT = """
namespace baport
impl BaTrait_Build<u8, Source, State> for Token {
    fn state_from_Input(move arg0: Source) -> State { State_from(move arg0) }
}
test "consume the declared input even when caller indices differ" {
    let a = start<State, Token, Source, u8>(move Source { n: 3 })
    let b = relay<Source, u8, State, Token>(move Source { n: 4 })
    assert a.left == 4
    assert b.left == 5
    assert start__u32_u32_u8(3).left == 5
    assert scalar(4).left == 6
    assert again(4) == 10
}
"""


FORWARD_FOLD = """
pub trait Drain: Sized {
    type Iter: Iterator<Item = Self>;
}
pub struct Token {
    pub n: u32,
}
pub struct Feed {
    pub n: u32,
}
pub struct Slot<T: Drain> {
    pub iter: T::Iter,
}
impl Drain for Token {
    type Iter = Feed;
}
impl Iterator for Feed {
    type Item = Token;
    fn next(&mut self) -> Option<Token> {
        None
    }
    fn fold<B, F>(self, init: B, mut f: F) -> B
    where
        F: FnMut(B, Token) -> B,
    {
        let next = f(init, Token { n: self.n });
        f(next, Token { n: 5 })
    }
}
pub fn drain<T: Drain, B, F>(x: Slot<T>, init: B, f: F) -> B
where
    F: FnMut(B, T) -> B,
{
    x.iter.fold(init, f)
}
pub fn relay<B, T: Drain, F>(x: Slot<T>, init: B, mut f: F, head: T) -> B
where
    F: FnMut(B, T) -> B,
{
    let acc = f(init, head);
    drain(x, acc, f)
}
pub struct Guard {
    pub n: u32,
}
impl Drop for Guard {
    fn drop(&mut self) {
        panic!()
    }
}
pub fn opaque(x: Slot<Token>) -> u32 {
    drain(x, 1, |n, _| n + 1)
}
pub fn drops(x: Slot<Token>, init: Guard) -> Guard {
    drain(x, init, |g, _| g)
}
pub struct Numbers;
impl Drain for u32 {
    type Iter = Numbers;
}
impl Iterator for Numbers {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        None
    }
    fn fold<B, F>(self, init: B, mut f: F) -> B
    where
        F: FnMut(B, u32) -> B,
    {
        f(init, 5)
    }
}
pub fn specialized<T: Drain>(x: Slot<T>, init: u32) -> u32 {
    x.iter.fold(init, |n, _| n + 1)
}
pub fn after(init: u32) -> u32 {
    specialized::<u32>(Slot { iter: Numbers }, init) + init
}
"""

FORWARD_FOLD_ORACLE = """
fn main() {
    let slot = || Slot::<Token> { iter: Feed { n:4 } };
    assert_eq!(slot().iter.next().is_none(), true);
    let start = Token { n:1 };
    let result = drain(slot(), start, |a,b| Token { n:a.n*10+b.n });
    assert_eq!(result.n,145);
    let mut c = 0u32;
    let result = relay(slot(), Token { n:1 }, |a,b| {
        c += 1;
        Token { n: a.n*10+b.n+c }
    }, Token { n:2 });
    assert_eq!(result.n,1368);
    assert_eq!(c,3);
    assert_eq!(specialized::<u32>(Slot { iter:Numbers },1),2);
    assert_eq!(specialized::<u32>(Slot { iter:Numbers },2),3);
    assert_eq!(after(3),7);
    assert_eq!(opaque(slot()),3);
    assert!(std::panic::catch_unwind(|| drop(drops(slot(), Guard { n:4 }))).is_err());
}
"""

FORWARD_FOLD_DIRECT = """
namespace baport
impl BaIteratorFold<Token, Token> for Feed {
    fn fold(move iter: Feed, move init: Token, f: (move Token, move Token) -> Token) -> Token {
        Feed_fold<Token>(move iter, move init, f)
    }
}
fn step(move a: Token, move b: Token) -> Token { Token { n: a.n * 10 + b.n } }
test "dispatch to fold" {
    let x = Slot<Token, Feed> { iter: Feed { n: 4 } }
    assert drain<Feed, Token, Token>(move x, move Token { n: 1 }, step).n == 145
    let y = Slot<Token, Feed> { iter: Feed { n: 4 } }
    let c = 0u32
    assert relay<Token, Feed, Token>(move y, move Token { n: 1 }, { (move a: Token, move b: Token) -> Token => { c += 1; Token { n: a.n * 10 + b.n + c } } }, move Token { n: 2 }).n == 1368
    assert c == 3
    let z = Slot<u32, Numbers> { iter: Numbers {} }
    assert specialized<Numbers, u32>(move z, 1) == 2
    let w = Slot<u32, Numbers> { iter: Numbers {} }
    assert specialized__u32(move w, 2) == 3
    assert after(3) == 7
}
"""


TUPLE_FOLD = """
use std::iter::once as single;

pub fn transfer<I, A, B, C, D>(src: I) -> (C, D)
where I: Iterator<Item = (A, B)>, C: Default + Extend<A>, D: Default + Extend<B> {
    let mut pair = (C::default(), D::default());
    let (x, y) = &mut pair;
    src.fold((), |(), (a, b)| {
        y.extend(single(b));
        x.extend(single(a));
    });
    pair
}

pub fn relay<I, A, B, C, D>(src: I) -> (C, D)
where I: Iterator<Item = (A, B)>, C: Default + Extend<A>, D: Default + Extend<B> {
    transfer(src)
}

#[derive(Clone, Copy)]
pub struct Span(pub u32);
impl Iterator for Span {
    type Item = (u32, u64);
    fn next(&mut self) -> Option<Self::Item> {
        if self.0 == 0 { return None; }
        let n = self.0;
        self.0 -= 1;
        Some((n, 10 * n as u64))
    }
}
pub fn using(n: u32) -> (Vec<u32>, Vec<u64>) { relay(Span(n)) }

fn once<A>(_a: A) -> std::iter::Once<A> {
    panic!("observable");
}
pub fn fake<I: Iterator<Item = (A,)>, A, C: Default + Extend<A>>(src: I) -> (C,) {
    let mut pair = (C::default(),);
    let (x,) = &mut pair;
    src.fold((), |(), (a,)| { x.extend(once(a)); });
    pair
}
pub fn discarded<I: Iterator<Item = (A, B)>, A, B, C: Default + Extend<A>>(src: I) -> (C,) {
    let mut pair = (C::default(),);
    let (x,) = &mut pair;
    src.fold((), |(), (a, _)| { x.extend(single(a)); });
    pair
}
pub fn moved<I: Iterator<Item = (A,)>, A, C: Default + Extend<A>>(src: I) -> (C,) {
    let mut pair = (C::default(),);
    let (x,) = &mut pair;
    src.fold((), move |(), (a,)| { x.extend(single(a)); });
    pair
}
#[derive(Clone, Copy)]
pub struct Override(pub u32);
impl Iterator for Override {
    type Item = (u32, u64);
    fn next(&mut self) -> Option<Self::Item> { panic!() }
    fn fold<B, F: FnMut(B, Self::Item) -> B>(self, init: B, mut f: F) -> B {
        f(init, (self.0, 7))
    }
}
pub fn overridden(n: u32) -> (Vec<u32>, Vec<u64>) { transfer(Override(n)) }
pub struct Guard(pub u32);
impl Drop for Guard {
    fn drop(&mut self) { panic!() }
}
pub fn resource<I: Iterator<Item = (Guard, u64)>>(src: I) -> (Vec<Guard>, Vec<u64>) {
    transfer(src)
}

pub fn reversed<I, A, C>(src: I) -> (C,)
where I: Iterator<Item = (A, A)>, C: Default + Extend<A> {
    let mut result = (C::default(),);
    let (x,) = &mut result;
    src.fold((), |(), (a, b)| {
        x.extend(single(b));
        x.extend(single(a));
    });
    result
}
"""

TUPLE_FOLD_ORACLE = """
struct Token(u32);
struct Bag(u32);
impl Default for Bag {
    fn default() -> Self { Bag(5) }
}
impl Extend<Token> for Bag {
    fn extend<T: IntoIterator<Item = Token>>(&mut self, items: T) {
        let mut it = items.into_iter();
        assert_eq!(it.size_hint(), (1, Some(1)));
        self.0 = 10 * self.0 + it.next().unwrap().0;
        assert!(it.next().is_none());
    }
}
fn main() {
    let expected = (vec![3, 2, 1], vec![30, 20, 10]);
    assert_eq!(transfer(Span(3)), expected);
    assert_eq!(relay(Span(3)), expected);
    assert_eq!(using(3), expected);
    assert_eq!(using(0), (vec![], vec![]));
    assert_eq!(overridden(4), (vec![4], vec![7]));
    let rows = vec![(Token(1), Token(2)), (Token(3), Token(4))];
    let (bag,): (Bag,) = reversed(rows.into_iter());
    assert_eq!(bag.0, 52143);
    assert!(std::panic::catch_unwind(|| {
        let _: (Vec<u32>,) = fake(std::iter::once((1,)));
    }).is_err());
    assert!(std::panic::catch_unwind(|| {
        let _: (Vec<u32>,) = discarded(std::iter::once((1, Guard(2))));
    }).is_err());
}
"""

TUPLE_FOLD_DIRECT = """
namespace baport

impl BaTrait_std_default_Default for Vec<u32> { fn default() -> Vec<u32> { [] } }
impl BaTrait_std_default_Default for Vec<u64> { fn default() -> Vec<u64> { [] } }
impl BaExtendOnce<u32> for Vec<u32> {
    fn extend(mut v: Vec<u32>, move a: u32) { v.push(a) }
}
impl BaExtendOnce<u64> for Vec<u64> {
    fn extend(mut v: Vec<u64>, move a: u64) { v.push(a) }
}
impl BaIteratorFold<(u32, u64), ()> for Span {
    fn fold(move src: Span, move init: (), f: (move (), move (u32, u64)) -> ()) -> () {
        while true {
            match Span_next(mut src) { .Some(row) => f(move (), move row), .None => break }
        }
    }
}
impl BaIteratorFold<(u32, u64), ()> for Override {
    fn fold(move src: Override, move init: (), f: (move (), move (u32, u64)) -> ()) -> () {
        Override_fold<()>(src, move init, { (move acc: (), row: (u32, u64)) -> () => { f(move acc, move row) } })
    }
}
fn verify(pair: (Vec<u32>, Vec<u64>)) {
    assert pair.0.len() == 3
    assert pair.1.len() == 3
    assert pair.0[0] == 3 && pair.0[1] == 2 && pair.0[2] == 1
    assert pair.1[0] == 30 && pair.1[1] == 20 && pair.1[2] == 10
}
test "generic and forwarded tuple fold" {
    let src = Span { field0: 3 }
    verify(transfer<Span, u32, u64, Vec<u32>, Vec<u64>>(move src))
    verify(relay<Span, u32, u64, Vec<u32>, Vec<u64>>(move src))
    let special = transfer<Override, u32, u64, Vec<u32>, Vec<u64>>(move Override { field0: 4 })
    assert special.0[0] == 4 && special.1[0] == 7
}
test "specialized tuple fold and its callers" {
    let src = Span { field0: 3 }
    verify(transfer__Span_u32_u64_std__vec__Vec_u32__std__vec__Vec_u64_(src))
    verify(relay__Span_u32_u64_std__vec__Vec_u32__std__vec__Vec_u64_(src))
    verify(using(3))
    let empty = using(0)
    assert empty.0.len() == 0 && empty.1.len() == 0
}
struct Token { n: u32 }
struct Bag { n: u32 }
impl BaTrait_std_default_Default for Bag { fn default() -> Bag { Bag { n: 5 } } }
impl BaExtendOnce<Token> for Bag {
    fn extend(mut v: Bag, move a: Token) { v.n = 10 * v.n + a.n }
}
struct Pairs { seed: u32 }
impl BaTrait_std_iter_Iterator<(Token, Token)> for Pairs {}
impl BaIteratorFold<(Token, Token), ()> for Pairs {
    fn fold(move src: Pairs, move init: (), f: (move (), move (Token, Token)) -> ()) -> () {
        f(move init, move (Token { n: src.seed }, Token { n: 2 }))
        f(move (), move (Token { n: 3 }, Token { n: 4 }))
    }
}
test "owned fields and extension order" {
    let out = reversed<Pairs, Token, Bag>(move Pairs { seed: 1 })
    assert out.field0.n == 52143
}
"""


@unittest.skipUnless(
    shutil.which("rustup") and shutil.which("blood")
    and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires Blood and the pinned rustc-dev nightly",
)
class ProjectedMoves(unittest.TestCase):
    def compare(self, rust, oracle, direct, count):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "moves.rs"
            port = root / "port"
            source.write_text(rust + oracle)
            subprocess.run(["rustc", "+" + TOOLCHAIN, source, "-o", root / "oracle"], check=True)
            subprocess.run([root / "oracle"], check=True, stderr=subprocess.PIPE)
            source.write_text(rust)
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc", source, port],
                check=True, stdout=subprocess.PIPE,
            )
            generated = (port / "port.blood").read_text()
            (port / "direct_test.blood").write_text(direct)
            env = {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}
            subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port, env=env, check=True, stdout=subprocess.PIPE,
            )
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "db"],
                cwd=port, env=env,
                text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            )
            self.assertEqual(result.returncode, 0, result.stdout)
            self.assertIn(f"executed={count} passed={count}", result.stdout)
            self.assertIn("failed=0 skipped=0 refused=0", result.stdout)
            return generated

    def test_associated_input_moves_once_and_receivers_can_be_reused(self):
        generated = self.compare(SOURCE, ORACLE, DIRECT, 2)
        self.assertIn("A: BaTrait_Apply<S_Item, A_Out>", generated)
        self.assertIn("BaTrait_Apply.apply_T(mut a, move BaTrait_Supply.take(mut s))", generated)
        self.assertRegex(generated, r"// TODO nested .*unsupported type")
        self.assertRegex(generated, r"// TODO rejected .*Resource")

    def test_shared_read_before_mutation_and_consumption(self):
        generated = self.compare(BORROWS, BORROW_ORACLE, BORROW_DIRECT, 1)
        self.assertIn("impl BaTrait_std_borrow_Borrow for Vec<u32>", generated)
        self.assertRegex(generated, r"// TODO reject .*local trait witness")

    def test_getter_reborrow_ends_before_mutation(self):
        generated = self.compare(GETTERS, GETTER_ORACLE, GETTER_DIRECT, 1)
        self.assertIn("Counts_I__current<I>(x.info)", generated)
        self.assertRegex(generated, r"// TODO trap_call .*generic argument that moves")

    def test_partial_receiver_selects_the_generic_method(self):
        generated = self.compare(PARTIAL, PARTIAL_ORACLE, PARTIAL_DIRECT, 1)
        self.assertIn("std__vec__Vec_u32__choose<F_Item, F>(this.picks, mut this.src)", generated)
        self.assertRegex(generated, r"// TODO reject .*Resource")

    def test_snapshot_receiver_partial_instance_keeps_visitor_generic(self):
        generated = self.compare(
            SNAPSHOT_PARTIAL,
            SNAPSHOT_PARTIAL_ORACLE,
            SNAPSHOT_PARTIAL_DIRECT,
            1,
        )
        self.assertIn(
            "pub fn Parser_R__finish__SliceReader_____V<V_Out, V: BaTrait_Visit<V_Out>>",
            generated,
        )
        self.assertIn(
            "pub fn Parser_R__finish<R: Copy + BaTrait_Position, V_Out, V: Copy + BaTrait_Visit<V_Out>>",
            generated,
        )
        self.assertIn("Parser_R__finish__SliceReader_____V(mut parser, move visitor)", generated)
        self.assertRegex(generated, r"// TODO reject .*borrowed generic argument CellReader")

    def test_shared_method_witness_follows_the_receiver(self):
        generated = self.compare(
            SHARED_METHOD, SHARED_METHOD_ORACLE, SHARED_METHOD_DIRECT, 1,
        )
        self.assertIn("BaMethod_Lookup_read.invoke(this.keys, this.table)", generated)
        self.assertRegex(generated, r"// TODO temporary .*shared method reborrow")

    def test_reborrow_iterator_and_callback_for_fold(self):
        generated = self.compare(BORROWED_FOLD, FOLD_ORACLE, FOLD_DIRECT, 2)
        self.assertIn("move Vec<I_Item>", generated)
        self.assertRegex(generated, r"// TODO reject .*borrowed iterator override")
        self.assertRegex(generated, r"// TODO shortcut .*borrowed iterator override")
        self.assertRegex(generated, r"// TODO drops .*Guard")

    def test_reborrow_projected_iterator_yielding_its_owner(self):
        generated = self.compare(
            PROJECTED_ITERATOR, PROJECTED_ITERATOR_ORACLE, PROJECTED_ITERATOR_DIRECT, 1,
        )
        self.assertIn("BaTrait_Drain.iter_next<T>(mut this.values)", generated)
        self.assertRegex(generated, r"// TODO borrowed_only_here .*uninferable static")
        self.assertRegex(generated, r"// TODO caller .*concrete trait witness")

    def test_projected_from_uses_the_declared_trait_parameter(self):
        generated = self.compare(PROJECTED_FROM, PROJECTED_FROM_ORACLE, PROJECTED_FROM_DIRECT, 1)
        self.assertIn("fn state_from_Input(move arg0: Input) -> Self_State", generated)
        self.assertRegex(generated, r"// TODO other .*generic trait operation argument")
        self.assertRegex(generated, r"// TODO drop_input .*Guard")

    def test_forward_fold_keeps_the_override_and_mutable_callback(self):
        generated = self.compare(FORWARD_FOLD, FORWARD_FOLD_ORACLE, FORWARD_FOLD_DIRECT, 1)
        self.assertIn("BaIteratorFold.fold<T_Iter>(move x.iter, move init, f)", generated)
        self.assertRegex(generated, r"// TODO opaque .*propagated trait requirement")
        self.assertRegex(generated, r"// TODO drops .*Guard")

    def test_option_and_once_extensions_dispatch_separately(self):
        rust = """
use std::option::Option::Some as single;
pub fn send<A, C: Default + Extend<A>>(item: A) -> C {
    let mut out = C::default();
    out.extend(single(item));
    out
}
pub fn via<A, C: Default + Extend<A>>(item: A) -> C { send(item) }
pub fn direct(n: u32) -> Vec<u32> { via(n) }
pub fn relay(n: u32) -> Vec<u32> { direct(n) }
pub fn both<A, C: Default + Extend<A>>(x: A, y: A) -> C {
    let mut out = C::default();
    out.extend(single(x));
    out.extend(std::iter::once(y));
    out
}
#[allow(non_snake_case)]
fn Some<A>(_: A) -> Option<A> { panic!() }
pub fn trap<A, C: Default + Extend<A>>(item: A) -> C {
    let mut out = C::default();
    out.extend(Some(item));
    out
}
pub fn missing<A, C: Default + Extend<A>>() -> C {
    let mut out = C::default();
    out.extend(None::<A>);
    out
}
"""
        oracle = """
struct Token(u32);
#[derive(Default)]
struct Bag(u32);
impl Extend<Token> for Bag {
    fn extend<I: IntoIterator<Item = Token>>(&mut self, items: I) {
        let tag = if std::any::type_name::<I>() == std::any::type_name::<Option<Token>>() {
            10
        } else {
            assert_eq!(std::any::type_name::<I>(), std::any::type_name::<std::iter::Once<Token>>());
            20
        };
        for token in items { self.0 = self.0 * 100 + tag + token.0; }
    }
}
fn main() {
    assert_eq!(both::<_, Bag>(Token(3), Token(4)).0, 1324);
    assert_eq!(relay(u32::MAX), vec![u32::MAX]);
    assert!(std::panic::catch_unwind(|| trap::<_, Vec<_>>(1u32)).is_err());
    assert!(missing::<u32, Vec<_>>().is_empty());
}
"""
        direct = """
namespace baport
pub struct Token { n: u32 }
pub struct Bag { trace: u32 }
impl BaTrait_std_default_Default for Bag { fn default() -> Bag { Bag { trace: 0 } } }
impl BaExtendSome<Token> for Bag {
    fn extend(mut out: Bag, move item: Token) { out.trace = out.trace * 100 + 10 + item.n }
}
impl BaExtendOnce<Token> for Bag {
    fn extend(mut out: Bag, move item: Token) { out.trace = out.trace * 100 + 20 + item.n }
}
impl BaTrait_std_default_Default for Vec<u32> { fn default() -> Vec<u32> { [] } }
impl BaExtendSome<u32> for Vec<u32> {
    fn extend(mut out: Vec<u32>, move item: u32) { out.push(item) }
}
test "singleton dispatch and forwarding" {
    let bag = both<Token, Bag>(move Token { n: 3 }, move Token { n: 4 })
    assert bag.trace == 1324
    let n = 4294967295u32
    assert send<u32, Vec<u32>>(move n)[0] == n
    assert via<u32, Vec<u32>>(move n)[0] == n
    assert send__u32_std__vec__Vec_u32_(n)[0] == n
    assert via__u32_std__vec__Vec_u32_(n)[0] == n
    assert direct(n)[0] == n
    let result = relay(n)
    assert result.len() == 1 && result[0] == n
}
"""
        generated = self.compare(rust, oracle, direct, 1)
        self.assertIn("// TODO trap ", generated)
        self.assertIn("// TODO missing ", generated)

    def test_tuple_fold_moves_fields_and_dispatches_singleton_extensions(self):
        generated = self.compare(TUPLE_FOLD, TUPLE_FOLD_ORACLE, TUPLE_FOLD_DIRECT, 3)
        for name in ("fake", "discarded", "moved", "overridden", "resource"):
            self.assertIn(f"// TODO {name} ", generated)
        self.assertRegex(generated, r"// TODO overridden .*blocked by transfer__Override")
        self.assertRegex(generated, r"// TODO resource .*Guard")

    def test_borrow_mut_dispatches_once_and_keeps_the_subslice(self):
        generated = self.compare(LOANS, LOAN_ORACLE, LOAN_DIRECT, 1)
        self.assertIn("impl BaTrait_std_borrow_BorrowMut for Vec<u32>", generated)
        self.assertIn("baVecLoan(mut input)", generated)


if __name__ == "__main__":
    unittest.main()
