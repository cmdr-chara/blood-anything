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
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

SOURCE = r"""
pub struct Ops<T, F> {
    pub data: Vec<T>,
    pub first: F,
    pub second: F,
}
impl<T: Copy, F: Fn(T, T) -> T> Ops<T, F> {
    pub fn merge(&mut self, i: usize) {
        self.data[i] = (self.first)(self.data[i + 1], self.data[i + 2]);
    }
    pub fn run(&mut self, i: usize) -> T {
        self.merge(i);
        (self.second)(self.data[i], self.data[i + 1])
    }
}
pub fn concrete(o: &mut Ops<i32, fn(i32, i32) -> i32>) -> i32 {
    o.run(0)
}
pub struct State<F> {
    pub left: F,
    pub right: F,
    pub acc: i32,
}
impl<F: FnMut(&mut i32) -> i32> State<F> {
    pub fn step(&mut self) -> i32 {
        let a = (self.left)(&mut self.acc);
        let b = (self.right)(&mut self.acc);
        let c = (self.left)(&mut self.acc);
        a * 10000 + b * 100 + c
    }
}
pub fn relay<F: FnMut(&mut i32) -> i32>(s: &mut State<F>) -> i32 {
    s.step()
}
pub fn order<F: Fn(i32, i32) -> i32>(o: &Ops<i32, F>, mut x: i32) -> i32 {
    (o.first)(
        {
            x += 1;
            x
        },
        {
            x *= 3;
            x
        },
    )
}

pub struct Key<F>(pub F);
impl<F: FnMut(&i32) -> i32> Key<F> {
    pub fn pair(&mut self, x: i32, y: i32) -> i32 {
        (self.0)(&x) * 10 + (self.0)(&y)
    }
}

pub struct Predicate<F>(pub F);
impl<F: FnMut(&i32, &i32) -> bool> Predicate<F> {
    pub fn choose(&mut self, x: i32, y: i32) -> i32 {
        if (self.0)(&x, &y) { x } else { y }
    }
}
pub struct Mapper<F>(pub F);
impl<F> Mapper<F> {
    pub fn map<A, B>(&mut self, value: A) -> B
    where
        F: FnMut(A) -> B,
    {
        (self.0)(value)
    }
}

pub fn temporary<F: FnMut(i32) -> i32>(f: F) -> i32 {
    (Mapper(f).0)(1)
}
pub fn drop_capture(x: i32) -> i32 {
    let text = x.to_string();
    let mut m = Mapper(move |n: i32| n + text.len() as i32);
    m.map(x)
}
pub fn reassign(mut f: fn(i32) -> i32, g: fn(i32) -> i32, x: i32) -> i32 {
    f({
        f = g;
        x
    }) + f(x)
}

pub struct Built<T, F> {
    pub values: Vec<T>,
    pub merge: F,
}
pub fn prefix<T: Copy>(source: &[T], out: &mut [T]) {
    out.clone_from_slice(&source[..out.len()]);
}
pub fn fill(source: &[i32], out: &mut [i32]) { prefix(source, out); }
pub fn build<T: Copy, F: Fn(T, T) -> T>(src: &[T], initial: T, merge: F) -> Built<T, F> {
    let n = src.len() + 1;
    let mut values = vec![initial; n];
    values[1..n].clone_from_slice(src);
    values[0] = merge(values[1], values[2]);
    Built { values, merge }
}
pub fn use_build(src: &[i32], combine: fn(i32, i32) -> i32) -> Built<i32, fn(i32, i32) -> i32> {
    build(src, 0, combine)
}
pub struct Pending<T> {
    pub values: Vec<T>,
    pub pending: Option<T>,
    pub merge: fn(T, T) -> T,
}
pub fn apply<T: Copy + Default + std::ops::Add<Output=T>>(p: &mut Pending<T>, inc: T) -> T {
    let delta = p.pending.unwrap_or_default();
    p.pending = None;
    p.values[0] = (p.merge)(p.values[1], inc + delta);
    p.values[0]
}
pub fn apply_next<T: Copy + Default + std::ops::Add<Output=T>>(p: &mut Pending<T>, inc: T) -> T {
    apply(p, inc)
}
pub fn apply_i32(p: &mut Pending<i32>) -> i32 { apply(p, 3) }
pub fn choose<T: Copy + Default>(x: Option<T>) -> T { Option::unwrap_or_default(x) }
pub fn chosen(x: Option<i32>) -> i32 { choose(x) }
"""

ORACLE = r"""
#[derive(Copy)]
struct Item(i32);
impl Clone for Item {
    fn clone(&self) -> Self { Item(self.0 + 100) }
    fn clone_from(&mut self, other: &Self) { self.0 += other.0; }
}
impl Default for Item {
    fn default() -> Self { Item(7) }
}
impl std::ops::Add for Item {
    type Output = Item;
    fn add(self, other: Self) -> Self { Item(self.0 * 2 + other.0) }
}
fn main() {
    fn op(k: i32) -> impl Fn(i32, i32) -> i32 { move |x, y| k*x - y }
    let mut s = Ops { data: vec![0, 7, 3], first: op(1), second: op(2) };
    s.merge(0);
    assert_eq!(s.data[0], 4);
    assert_eq!(s.run(0), 1);
    assert_eq!(order(&s, 3), -8);
    let mut p: Ops<i32, fn(i32,i32) -> i32> = Ops {
        data: vec![0, 7, 3], first: |x,y| x-y, second: |x,y| 2*x-y,
    };
    p.merge(0);
    assert_eq!(p.data[0], 4);
    assert_eq!(p.run(0), 1);
    assert_eq!(concrete(&mut p), 1);

    fn counter(mut count: i32) -> impl FnMut(&mut i32) -> i32 {
        move |x| { count += 1; *x += count; *x }
    }
    let mut state = State { left: counter(1), right: counter(5), acc: 0 };
    assert_eq!(state.step(), 20811);
    assert_eq!(state.acc, 11);
    assert_eq!(relay(&mut state), 152227);
    assert_eq!(state.acc, 27);

    let mut n = 0;
    let mut keys = Key(|x: &i32| { n += 1; n*x });
    assert_eq!(keys.pair(3, 4), 38);
    assert_eq!(n, 2);
    let mut count = 0;
    let mut pred = Predicate(|x: &i32, y: &i32| { count += 1; x+count < *y });
    assert_eq!(pred.choose(2, 4), 2);
    assert_eq!(pred.choose(2, 4), 4);
    let mut c = 2;
    let mut m = Mapper(|xs: Vec<i32>| { c += 1; xs[0]-c });
    assert_eq!(m.map(vec![11]), 8);
    assert_eq!(c, 3);
    assert_eq!(reassign(|x| x+5, |x| x-3, 1), 4);

    let test = build(&[Item(11), Item(5)], Item(3), |x, y| Item(x.0 - y.0));
    assert_eq!(test.values[1].0, 114);
    assert_eq!(test.values[2].0, 8);
    assert_eq!(test.values[0].0, 106);
    let built = use_build(&[11, 5], |x, y| x-y);
    assert_eq!(built.values, vec![6, 11, 5]);
    assert_eq!((built.merge)(1, 4), -3);

    let mut items = [Item(3), Item(7)];
    prefix(&[Item(11), Item(5), Item(40)], &mut items);
    assert_eq!((items[0].0, items[1].0), (14, 12));
    let mut reused = vec![Item(3)];
    reused.clone_from(&vec![Item(11), Item(5)]);
    assert_eq!((reused[0].0, reused[1].0), (14, 105));
    reused.clone_from(&vec![Item(4)]);
    assert_eq!((reused.len(), reused[0].0), (1, 18));
    reused.clone_from(&Vec::new());
    assert!(reused.is_empty());
    let mut out = [1, 2];
    fill(&[8, 9, 10], &mut out);
    assert_eq!(out, [8, 9]);
    fill(&[], &mut []);

    let mut p = Pending { values: vec![Item(0), Item(21)], pending: Some(Item(4)),
                          merge: |x, y| Item(x.0 - y.0) };
    assert_eq!(apply(&mut p, Item(3)).0, 11);
    assert!(p.pending.is_none());
    assert_eq!(apply_next(&mut p, Item(3)).0, 8);
    assert_eq!(p.values[0].0, 8);
    assert_eq!(choose::<Item>(None).0, 7);
    let mut q = Pending { values: vec![0, 21], pending: Some(4), merge: |x,y| x-y };
    assert_eq!(apply(&mut q, 3), 14);
    assert_eq!(apply_i32(&mut q), 18);
    assert_eq!(chosen(Some(9)), 9);
    assert_eq!(chosen(None), 0);
}
"""

NATIVE = r"""
pub struct Op { factor: i32 }
impl BaFnVV<i32, i32, i32> for Op {
    fn invoke(this: Self, x: i32, y: i32) -> i32 { this.factor * x - y }
}

pub struct Counter { count: i32 }
impl BaFnMutM<i32, i32> for Counter {
    fn invoke(mut this: Self, mut x: i32) -> i32 {
        this.count += 1
        x += this.count
        x
    }
}

fn sub(a: i32, b: i32) -> i32 { a - b }
fn twice(a: i32, b: i32) -> i32 { 2 * a - b }

test "shared dispatch and order" {
    let s = Ops { data: [0i32, 7, 3].to_vec(), first: Op { factor: 1 }, second: Op { factor: 2 } }
    Ops_T__F__merge<i32,Op>(mut s, 0)
    assert s.data[0] == 4
    assert Ops_T__F__run<i32,Op>(mut s, 0) == 1
    assert order<Op>(s, 3) == -8
}

test "fn pointer dispatch" {
    let p: Ops<i32, fn(i32,i32) -> i32> = Ops { data: [0i32, 7, 3].to_vec(), first: sub, second: twice }
    @MERGE@(mut p, 0)
    assert p.data[0] == 4
    assert @RUN@(mut p, 0) == 1
    assert concrete(mut p) == 1
}

test "distinct mutable state" {
    let s = State { left: Counter { count: 1 }, right: Counter { count: 5 }, acc: 0 }
    assert State_F__step<Counter>(mut s) == 20811
    assert s.left.count == 3 && s.right.count == 6 && s.acc == 11
    assert relay<Counter>(mut s) == 152227
    assert s.left.count == 5 && s.right.count == 7 && s.acc == 27
}

impl BaFnMutR<i32, i32> for Counter {
    fn invoke(mut this: Self, x: i32) -> i32 {
        this.count += 1
        this.count * x
    }
}
impl BaFnMutRR<i32, i32, bool> for Counter {
    fn invoke(mut this: Self, x: i32, y: i32) -> bool {
        this.count += 1
        x + this.count < y
    }
}
impl BaFnMutV<Vec<i32>, i32> for Counter {
    fn invoke(mut this: Self, move xs: Vec<i32>) -> i32 {
        this.count += 1
        xs[0] - this.count
    }
}
fn plus(x: i32) -> i32 { x + 5 }
fn minus(x: i32) -> i32 { x - 3 }

test "borrow, move and callee identity" {
    let keys = Key { field0: Counter { count: 0 } }
    assert Key_F__pair<Counter>(mut keys, 3, 4) == 38
    assert keys.field0.count == 2
    let pred = Predicate { field0: Counter { count: 0 } }
    assert Predicate_F__choose<Counter>(mut pred, 2, 4) == 2
    assert Predicate_F__choose<Counter>(mut pred, 2, 4) == 4
    let m = Mapper { field0: Counter { count: 2 } }
    assert Mapper_F__map<Counter, Vec<i32>, i32>(mut m, move [11i32].to_vec()) == 8
    assert m.field0.count == 3
    assert reassign(plus, minus, 1) == 4
}

@derive(Copy)
pub struct Item { n: i32 }
impl BaTrait_std_clone_Clone for Item {
    fn clone_op(x: Self) -> Self { Item { n: x.n + 100 } }
    fn clone_from(mut x: Self, y: Self) -> () { x.n += y.n }
}
pub struct Diff {}
impl BaFnVV<Item, Item, Item> for Diff {
    fn invoke(this: Self, x: Item, y: Item) -> Item { Item { n: x.n - y.n } }
}
test "invoke before storing and preserve custom Clone" {
    let items = [Item { n: 11 }, Item { n: 5 }].to_vec()
    let t = build<Item, Diff>(items, move Item { n: 3 }, move Diff {})
    assert t.values[1].n == 114 && t.values[2].n == 8
    assert t.values[0].n == 106
    let numbers = [11i32, 5].to_vec()
    let s = @BUILD@(numbers, 0, sub)
    assert s.values[0] == 6
    let b = use_build(numbers, sub)
    assert b.values[0] == 6 && b.values[1] == 11 && b.values[2] == 5
    let f = b.merge
    assert f(1, 4) == -3
}
test "clone a prefix into all destination slots" {
    let items = [Item { n: 3 }, Item { n: 7 }].to_vec()
    let src = [Item { n: 11 }, Item { n: 5 }, Item { n: 40 }].to_vec()
    prefix<Item>(src, mut items)
    assert items[0].n == 14 && items[1].n == 12
    let reused = [Item { n: 3 }].to_vec()
    let longer = [Item { n: 11 }, Item { n: 5 }].to_vec()
    BaTrait_std_clone_Clone.clone_from(mut reused, longer)
    assert reused[0].n == 14 && reused[1].n == 105
    let shorter = [Item { n: 4 }].to_vec()
    BaTrait_std_clone_Clone.clone_from(mut reused, shorter)
    assert reused.len() == 1 && reused[0].n == 18
    let none: Vec<Item> = []
    BaTrait_std_clone_Clone.clone_from(mut reused, none)
    assert reused.len() == 0
    let numbers = [8i32, 9, 10].to_vec()
    let direct = [1i32, 2].to_vec()
    @PREFIX@(numbers, mut direct)
    assert direct[0] == 8 && direct[1] == 9
    let out = [1i32, 2].to_vec()
    fill(numbers, mut out)
    assert out[0] == 8 && out[1] == 9
    let empty: Vec<i32> = []
    fill(numbers, mut empty)
    assert empty.len() == 0
}
impl BaTrait_std_default_Default for Item {
    fn default() -> Self { Item { n: 7 } }
}
impl BaTrait_std_ops_Add<Item> for Item {
    fn add(move x: Self, move y: Self) -> Self { Item { n: x.n * 2 + y.n } }
}
impl BaTrait_std_marker_Copy for Item {
    fn copy_value(value: Self) -> Self { value }
    fn copy_result(move value: Self) -> Self { value }
}
fn diff(x: Item, y: Item) -> Item { Item { n: x.n - y.n } }
test "copy callback result, dispatch Default and preserve implicit Copy" {
    let p = Pending<Item> { values: [Item { n: 0 }, Item { n: 21 }].to_vec(),
                            pending: Option<Item>.Some(Item { n: 4 }), merge: diff }
    assert apply<Item>(mut p, move Item { n: 3 }).n == 11
    assert p.pending.is_none()
    assert apply_next<Item>(mut p, move Item { n: 3 }).n == 8
    assert p.values[0].n == 8
    assert choose<Item>(move Option<Item>.None).n == 7
    let q = Pending<i32> { values: [0i32,21].to_vec(), pending: Option<i32>.Some(4), merge: sub }
    assert @APPLY@(mut q, 3) == 14
    assert apply_i32(mut q) == 18
    assert @CHOOSE@(Option<i32>.Some(9)) == 9
    assert chosen(Option<i32>.None) == 0
}
"""


OWNER_SOURCE = r"""
pub struct Mapper<F>(pub F);
pub fn once<F: FnOnce(i32) -> i32>(m: Mapper<F>) -> i32 {
    (m.0)(3)
}
pub fn once_call(m: Mapper<fn(i32) -> i32>) -> i32 {
    once(m)
}
pub fn temporary<F: FnMut(i32) -> i32 + Copy>(f: F) -> i32 {
    (Mapper(f).0)(1)
}
pub fn temp_call(f: fn(i32) -> i32) -> i32 {
    temporary(f)
}
pub fn consume<F: FnOnce(i32) -> i32>(f: F) -> i32 {
    (Mapper(f).0)(4)
}
pub fn relay<F: FnOnce(i32) -> i32>(m: Mapper<F>) -> i32 {
    once(m)
}
pub struct Action<F> {
    pub apply: F,
}
pub fn order<F: FnMut(i32) -> i32 + Copy>(f: F, trace: &mut i32) -> i32 {
    (Action {
        apply: {
            *trace += 1;
            f
        },
    }
    .apply)({
        *trace *= 3;
        *trace
    })
}
pub fn maker<F: Copy>(f: F, trace: &mut i32) -> Action<F> {
    *trace += 1;
    Action { apply: f }
}
pub fn order_call<F: FnMut(i32) -> i32 + Copy>(f: F, trace: &mut i32) -> i32 {
    (maker(f, trace).apply)({
        *trace *= 3;
        *trace
    })
}
pub fn guard<F: FnOnce(i32) -> i32>(m: Mapper<F>, v: &[i32]) -> i32 {
    (m.0)(v[0])
}
pub fn twocalls<F: FnOnce(i32) -> i32 + Copy>(m: Mapper<F>) -> i32 {
    (m.0)(1) + (m.0)(2)
}
pub fn affine<F: FnOnce(Vec<i32>) -> Vec<i32>>(m: Mapper<F>, arg: Vec<i32>) -> Vec<i32> {
    (m.0)(arg)
}
pub struct Owns<F> {
    pub f: F,
    pub extra: Vec<i32>,
}
pub fn extra<F: FnOnce(i32) -> i32>(m: Owns<F>) -> i32 {
    (m.f)(8)
}
pub fn drop_temp<F: FnMut(i32) -> i32>(f: F) -> i32 {
    (Mapper(f).0)(1)
}
pub fn borrowed<F: FnOnce(i32) -> i32 + Copy>(m: &Mapper<F>) -> i32 {
    (m.0)(1)
}
pub fn return_ref<'a, F: FnOnce(&'a i32) -> &'a i32>(m: Mapper<F>, v: &'a i32) -> &'a i32 {
    (m.0)(v)
}
pub fn shared<F: Fn(i32) -> i32 + Copy>(f: F) -> i32 {
    (Mapper(f).0)(2)
}
pub struct Guarded<F>(pub F);
impl<F> Drop for Guarded<F> {
    fn drop(&mut self) {}
}
pub fn dtor<F: FnMut(i32) -> i32 + Copy>(f: F) -> i32 {
    (Guarded(f).0)(1)
}
"""

OWNER_ORACLE = r"""
fn main() {
    let data = vec![2, 7];
    let m = Mapper(move |x| {
        drop(data);
        x + 1
    });
    assert_eq!(once(m), 4);
    let data = vec![2, 7];
    assert_eq!(
        consume(move |x| {
            let y = data[1];
            drop(data);
            x + y
        }),
        11
    );
    assert_eq!(relay(Mapper(|x| 11 - x)), 8);
    assert_eq!(once_call(Mapper(|x| x * 5)), 15);
    assert_eq!(temp_call(|x| x - 5), -4);
    let mut count = 10;
    let f = move |x: i32| {
        count += x;
        count
    };
    assert_eq!(temporary(f), 11);
    let mut trace = 1;
    assert_eq!(order(f, &mut trace), 16);
    assert_eq!(trace, 6);
    assert_eq!(order_call(f, &mut trace), 31);
    assert_eq!(trace, 21);
    assert_eq!(shared(|x| x + 10), 12);
    let payload = vec![4];
    let finish = Mapper(move |xs: Vec<i32>| vec![xs[0], payload.into_iter().next().unwrap()]);
    assert_eq!(affine(finish, vec![8]), vec![8, 4]);
    assert_eq!(twocalls(Mapper(|x| x + 1)), 5);
}
"""

OWNER_NATIVE = r"""
@derive(Copy)
pub struct Step { n:i32 }
impl BaFnMutV<i32,i32> for Step {
    fn invoke(mut this: Self, move x: i32) -> i32 { this.n += x; this.n }
}
fn minusFive(x:i32) -> i32 { x - 5 }
test "temp calls" {
    assert temporary<Step>(move Step { n:10 }) == 11
    let trace = 1i32
    assert order<Step>(move Step { n:10 }, mut trace) == 16
    assert trace == 6
    assert order_call<Step>(move Step { n:10 }, mut trace) == 31
    assert trace == 21
    assert @TEMPORARY@(minusFive) == -4
    assert temp_call(minusFive) == -4
}
impl BaFnV<i32,i32> for Step {
    fn invoke(this: Self, x: i32) -> i32 { this.n + x }
}
test "temporary shared" {
    assert shared<Step>(move Step { n:10 }) == 12
}
pub struct Owned { values: Vec<i32> }
impl BaFnOnceV<i32,i32> for Owned {
    fn invoke(move this: Self, move x: i32) -> i32 { this.values[0] + x }
}
pub struct Finish { values: Vec<i32> }
impl BaFnOnceV<Vec<i32>,Vec<i32>> for Finish {
    fn invoke(move this: Self, move xs: Vec<i32>) -> Vec<i32> {
        [xs[0], this.values[0]].to_vec()
    }
}
fn times5(x:i32) -> i32 { x * 5 }
test "consume once" {
    let m = Mapper { field0: Owned { values: [1i32].to_vec() } }
    assert once<Owned>(move m) == 4
    assert consume<Owned>(move Owned { values: [7i32].to_vec() }) == 11
    assert relay<Owned>(move Mapper { field0: Owned { values: [5i32].to_vec() } }) == 8
    assert once_call(move Mapper<fn(i32)->i32> {field0:times5}) == 15
    assert @ONCE@(move Mapper<fn(i32)->i32> {field0:times5}) == 15
    let out = affine<Finish>(move Mapper { field0: Finish { values:[4i32].to_vec() } }, move [8i32].to_vec())
    assert out.len() == 2 && out[0] == 8 && out[1] == 4
}
"""

CHANNEL_SOURCE = r"""
#[derive(Copy, Clone)]
pub struct Pixel { channels: [u8; 2], alpha: u8 }
pub fn visit<F: FnMut(usize, u8)>(mut f: F, n: usize) {
    for i in 0..n { f(i, i as u8 + 2); }
}
pub fn write(buf: &mut [Pixel], n: usize) {
    visit(|i, v| buf[i].channels[1] = v, n);
    visit(|i, v| buf[i].alpha = v, n);
}
pub fn forward(buf: &mut [Pixel], n: usize) { write(buf, n) }
pub fn indirect(buf: &mut [Pixel], n: usize) { forward(buf, n) }
pub fn side_effect(buf: &mut [u8], n: usize) {
    let mut pos = 0;
    visit(|_, v| buf[{ pos += 1; pos }] = v, n);
}
pub fn moved(buf: &mut [u8], n: usize) {
    visit(move |i, v| buf[i] = v, n);
}
"""

CHANNEL_ORACLE = r"""
fn main() {
    for n in 0..=3 {
        let mut buf = [Pixel { channels: [19, 20], alpha: 21 }; 3];
        indirect(&mut buf, n);
        for p in buf { println!("{} {} {}", p.channels[0], p.channels[1], p.alpha); }
    }
}
"""

SLICE_SOURCE = r"""
pub fn repeat<F: FnMut(&mut [u8]) -> Result<(), u8>>(
    buf: &mut [u8], mut apply: F,
) -> Result<(), u8> {
    apply(buf)?;
    apply(buf)?;
    buf[1] = 99;
    Ok(())
}
pub fn computed<F: FnMut(&mut [u8]) -> Result<(), u8>>(
    buf: &mut [u8], mut apply: F,
) -> Result<(), u8> {
    apply(&mut buf[1..])
}
"""

SLICE_ORACLE = r"""
fn main() {
    for stop in 0..=2 {
        let mut buf = [7, 8];
        let mut count = 0;
        let result = repeat(&mut buf, |row| {
            count += 1;
            row[0] += count;
            if count == stop { Err(count) } else { Ok(()) }
        });
        println!("{} {} {}", result.err().unwrap_or(0), buf[0], buf[1]);
    }
}
"""

SLICE_NATIVE = r"""
priv struct Action { count: u8, stop: u8 }
impl BaFnMutM<[u8], std.Result<(), u8>> for Action {
    fn invoke(mut this: Self, mut row: [u8]) -> std.Result<(), u8> {
        this.count += 1
        row[0] += this.count
        if this.count == this.stop { .Err(this.count) } else { .Ok(()) }
    }
}
"""

FALLIBLE_SOURCE = r"""
pub trait Predicate<Item, T> {
    fn combine(&mut self, x: T, y: Item) -> Result<T, (T, T)>;
}
impl<F, Item, T> Predicate<Item, T> for F
where
    F: FnMut(T, Item) -> Result<T, (T, T)>,
{
    fn combine(&mut self, x: T, y: Item) -> Result<T, (T, T)> {
        self(x, y)
    }
}
pub fn invoke<F, T, E>(f: &mut F, x: T) -> Result<T, E>
where
    F: FnMut(T) -> Result<T, E>,
{
    f(x)
}
pub fn relay<F, T, E>(f: &mut F, x: T) -> Result<T, E>
where
    F: FnMut(T) -> Result<T, E>,
{
    invoke(f, x)
}
pub struct Mapper<F> {
    pub op: F,
}
pub fn apply<F, T, E>(m: &mut Mapper<F>, x: T) -> Result<T, E>
where
    F: FnMut(T) -> Result<T, E>,
{
    (m.op)(x)
}
pub fn concrete<F: FnMut(i32) -> Result<i32, i32>>(f: &mut F, x: i32) -> Result<i32, i32> {
    f(x)
}
pub fn run<F: FnMut(i32) -> Result<i32, i32>>(f: &mut F, x: i32) -> i32 {
    match concrete(f, x) {
        Ok(n) => n,
        Err(n) => n + 21,
    }
}
pub fn via<F: FnMut(i32) -> Result<i32, i32>>(f: &mut F, x: i32) -> i32 {
    match f(x) {
        Ok(n) => n,
        Err(n) => n + 21,
    }
}
pub fn called(f: &mut fn(i32) -> Result<i32, i32>) -> i32 {
    via(f, 8)
}
pub fn bad<'a, F: FnMut(&'a i32) -> Result<i32, &'a i32>>(
    f: &mut F,
    x: &'a i32,
) -> Result<i32, &'a i32> {
    f(x)
}
pub fn thrown<F: FnMut(i32) -> Result<i32, i32>>(f: &mut F, x: i32) -> Result<i32, i32> {
    Ok(f(x)? + 1)
}
"""

FALLIBLE_ORACLE = r"""
fn main() {
    let mut count = 0;
    let mut combine = |x, y| {
        count += 1;
        if x == y { Ok(x + count) } else { Err((x, y)) }
    };
    assert_eq!(combine.combine(4, 4), Ok(5));
    assert_eq!(combine.combine(6, 7), Err((6, 7)));
    assert_eq!(count, 2);

    fn counter(n: &mut i32) -> impl FnMut(i32) -> Result<i32, i32> + '_ {
        move |x| {
            *n += 1;
            if x > 0 { Ok(x + *n) } else { Err(*n - x) }
        }
    }
    let mut count = 0;
    {
        let mut f = counter(&mut count);
        assert_eq!(invoke(&mut f, 4), Ok(5));
        assert_eq!(relay(&mut f, -1), Err(3));
        let mut m = Mapper { op: f };
        assert_eq!(apply(&mut m, -2), Err(5));
    }
    assert_eq!(count, 3);

    let mut count = 0;
    {
        let mut f = counter(&mut count);
        assert_eq!(run(&mut f, 4), 5);
        assert_eq!(run(&mut f, -1), 24);
        assert_eq!(via(&mut f, -2), 26);
        assert_eq!(via(&mut f, 3), 7);
        assert_eq!(thrown(&mut f, 6), Ok(12));
        assert_eq!(thrown(&mut f, -4), Err(10));
    }
    assert_eq!(count, 6);
    let mut p: fn(i32) -> Result<i32, i32> = |x| if x > 0 { Ok(x * x) } else { Err(9) };
    assert_eq!(via(&mut p, -1), 30);
    assert_eq!(called(&mut p), 64);

    let mut calls = 0;
    let mut take = |x: Vec<i32>, y: Vec<i32>| {
        calls += 1;
        Err((x, y))
    };
    assert_eq!(take.combine(vec![3], vec![9]), Err((vec![3], vec![9])));
    assert_eq!(calls, 1);
}
"""

FALLIBLE_NATIVE = r"""
pub struct Count { n: i32 }
impl BaFnMutVV<i32,i32,std.Result<i32,(i32,i32)>> for Count {
    fn invoke(mut this: Self, move x: i32, move y: i32) -> std.Result<i32,(i32,i32)> {
        this.n += 1
        if x == y { std.Result<i32,(i32,i32)>.Ok(x + this.n) }
        else { std.Result<i32,(i32,i32)>.Err((x,y)) }
    }
}
impl BaFnMutV<i32,std.Result<i32,i32>> for Count {
    fn invoke(mut this: Self, move x: i32) -> std.Result<i32,i32> {
        this.n += 1
        if x > 0 { std.Result<i32,i32>.Ok(x + this.n) }
        else { std.Result<i32,i32>.Err(this.n - x) }
    }
}
test "mutating pair" {
    let c = Count { n: 0 }
    let a = F_combine<Count,i32,i32>(mut c, 4, 4)
    assert match a { .Ok(x) => x == 5, .Err(_) => false }
    let b = F_combine<Count,i32,i32>(mut c, 6, 7)
    assert match b { .Ok(_) => false, .Err(t) => t.0 == 6 && t.1 == 7 }
    assert c.n == 2
}
test "result value" {
    let c = Count { n: 0 }
    let a = invoke<Count,i32,i32>(mut c, 4)
    assert match a { .Ok(x) => x == 5, .Err(_) => false }
    let b = relay<Count,i32,i32>(mut c, -1)
    assert match b { .Ok(_) => false, .Err(x) => x == 3 }
    let m = Mapper { op: c }
    let z = apply<Count,i32,i32>(mut m, -2)
    assert match z { .Ok(_) => false, .Err(x) => x == 5 }
    assert m.op.n == 3
}
test "result channel" {
    let c = Count { n: 0 }
    assert run<Count>(mut c, 4) == 5
    assert run<Count>(mut c, -1) == 24
    assert via<Count>(mut c, -2) == 26
    assert via<Count>(mut c, 3) == 7
    let ok = try thrown<Count>(mut c, 6)
    assert match ok { .Ok(x) => x == 12, .Err(_) => false }
    let err = try thrown<Count>(mut c, -4)
    assert match err { .Ok(_) => false, .Err(e) => e.value == 10 }
    assert c.n == 6
}
fn squareOrErr(x: i32) -> std.Result<i32,i32> {
    if x > 0 { std.Result<i32,i32>.Ok(x * x) }
    else { std.Result<i32,i32>.Err(9) }
}
test "fallible pointer" {
    let f: fn(i32) -> std.Result<i32,i32> = squareOrErr
    assert @VIA@(mut f, -1) == 30
    assert called(mut f) == 64
}
pub struct Take { n: i32 }
impl BaFnMutVV<Vec<i32>,Vec<i32>,std.Result<Vec<i32>,(Vec<i32>,Vec<i32>)>> for Take {
    fn invoke(mut this: Self, move x: Vec<i32>, move y: Vec<i32>) -> std.Result<Vec<i32>,(Vec<i32>,Vec<i32>)> {
        this.n += 1
        std.Result<Vec<i32>,(Vec<i32>,Vec<i32>)>.Err((x,y))
    }
}
test "fallible affine" {
    let pred = Take { n: 0 }
    let out = F_combine<Take,Vec<i32>,Vec<i32>>(mut pred, move [3i32].to_vec(), move [9i32].to_vec())
    assert match out { .Ok(_) => false, .Err(t) => t.0[0] == 3 && t.1[0] == 9 }
    assert pred.n == 1
}
"""

LOAN_SOURCE = r"""
pub fn adjust<F: Fn(&[i32]) -> Vec<i32>>(f: F, data: &mut Vec<i32>, n: usize) -> &mut Vec<i32> {
    let mut last = vec![1; data.len()];
    for _ in 0..n {
        let work = f(data);
        for ((x, y), z) in data.iter_mut().zip(last.iter_mut()).zip(work.iter()) {
            *y += *z;
            *x -= *y;
        }
    }
    data
}
pub fn use_adjust(data: &mut Vec<i32>, delta: i32) {
    adjust(|x| vec![x[0] + delta, 2], data, 2);
    data.push(99);
}
pub fn small(a: &mut [i32], b: &mut [i32], c: &[i32], n: usize) {
    for (x, (y, z)) in a.iter_mut().zip(b.iter_mut().zip(c.iter())).take(n) {
        *x += *z;
        *y += *x;
    }
}
pub fn computed(a: &mut [i32], b: &mut [i32], c: &[i32]) {
    for ((x, y), z) in a[1..].iter_mut().zip(b.iter_mut()).zip(c.iter()) {
        *x += *z;
        *y += *x;
    }
}
pub fn different<'a, F: Fn(i32) -> i32>(
    f: F,
    a: &'a mut Vec<i32>,
    b: &'a mut Vec<i32>,
) -> &'a mut Vec<i32> {
    if f(3) > 0 { a } else { b }
}
pub fn adjust_then_write(data: &mut Vec<i32>) {
    adjust(|x| vec![x[0], 2], data, 1).push(42);
}
pub fn apply_delta<U: Into<i32> + Copy>(a: &mut [i32], b: &mut [i32], c: &[i32], delta: U) {
    for (x, (y, z)) in a.iter_mut().zip(b.iter_mut().zip(c.iter())) {
        *x += *z + delta.into();
        *y += *x;
    }
}
pub fn call_delta(a: &mut [i32], b: &mut [i32], c: &[i32]) {
    apply_delta(a, b, c, 3u8);
}
"""

LOAN_ORACLE = r"""
fn main() {
    let mut x = vec![5, 12, 7];
    assert_eq!(adjust(|x| vec![x[0] + 2, 2], &mut x, 2), &[-10, 4, 7]);
    assert_eq!(x, vec![-10, 4, 7]);
    let mut y = vec![5, 12, 7];
    use_adjust(&mut y, 2);
    assert_eq!(y, vec![-10, 4, 7, 99]);
    let mut z = vec![5, 12, 7];
    adjust_then_write(&mut z);
    assert_eq!(z, vec![-1, 9, 7, 42]);
    let mut a = [1, 2, 3];
    let mut b = [4, 5];
    small(&mut a, &mut b, &[8, 9, 10], 1);
    assert_eq!(a, [9, 2, 3]);
    assert_eq!(b, [13, 5]);
    small(&mut a, &mut b, &[], 3);
    assert_eq!(a, [9, 2, 3]);
    assert_eq!(b, [13, 5]);
    apply_delta(&mut a, &mut b, &[8, 9, 10], 3u8);
    assert_eq!(a, [20, 14, 3]);
    assert_eq!(b, [33, 19]);
    call_delta(&mut a, &mut b, &[8, 9, 10]);
    assert_eq!(a, [31, 26, 3]);
    assert_eq!(b, [64, 45]);
}
"""

LOAN_NATIVE = r"""
test "direct whole loan and captured callback" {
    let x = [5i32,12,7].to_vec()
    let result = adjust({(p: [i32]) -> Vec<i32> => [p[0]+2, 2].to_vec()}, mut x, 2)
    assert x[0] == -10 && x[1] == 4 && x[2] == 7
    assert result[0][0] == -10 && result[0][1] == 4
    let y = [5i32,12,7].to_vec()
    use_adjust(mut y, 2)
    assert y[0] == -10 && y[1] == 4 && y[2] == 7 && y[3] == 99
    let z = [5i32,12,7].to_vec()
    adjust_then_write(mut z)
    assert z[0] == -1 && z[1] == 9 && z[2] == 7 && z[3] == 42
}

impl BaTrait_std_convert_Into<i32> for u8 {
    fn into_T(move x: Self) -> i32 { x.to_i32() }
}

test "nested mutable zip and take" {
    let a = [1i32,2,3].to_vec()
    let b = [4i32,5].to_vec()
    let c = [8i32,9,10].to_vec()
    let empty: Vec<i32> = []
    small(mut a, mut b, c, 1)
    assert a[0] == 9 && a[1] == 2 && a[2] == 3 && b[0] == 13 && b[1] == 5
    small(mut a, mut b, empty, 3)
    assert a[0] == 9 && a[1] == 2 && a[2] == 3 && b[0] == 13 && b[1] == 5
    apply_delta<u8>(mut a, mut b, c, 3u8)
    assert a[0] == 20 && a[1] == 14 && a[2] == 3 && b[0] == 33 && b[1] == 19
    call_delta(mut a, mut b, c)
    assert a[0] == 31 && a[1] == 26 && a[2] == 3 && b[0] == 64 && b[1] == 45
    let u = [9i32,2,3].to_vec()
    let v = [13i32,5].to_vec()
    @APPLY_DELTA@(mut u, mut v, c, 3u8)
    assert u[0] == 20 && u[1] == 14 && u[2] == 3 && v[0] == 33 && v[1] == 19
}
"""


SHARED_SOURCE = r"""
use std::cell::Cell;
pub struct Slots<T> {
    pub items: Vec<T>,
    pub compare: fn(&T, &T) -> bool,
}
pub fn sort_pair<T>(s: &mut Slots<T>, first: usize, second: usize) {
    if (s.compare)(&s.items[first], &s.items[second]) {
        s.items.swap(first, second);
    }
}
pub fn next<T>(s: &mut Slots<T>) {
    sort_pair(s, 1, 2);
    sort_pair(s, 0, 1);
}
pub fn run(s: &mut Slots<i32>) {
    next(s);
}
pub fn reverse_if<T: Ord>(data: &mut [T], descending: bool) {
    use std::cmp::Ordering;
    let compare: fn(&T, &T) -> Ordering = if descending {
        |a, b| b.cmp(a)
    } else {
        |a, b| a.cmp(b)
    };
    if compare(&data[0], &data[1]) == Ordering::Greater {
        data.swap(0, 1);
    }
}
pub fn ascending(data: &mut [i32]) {
    reverse_if(data, false);
}
pub fn interior(s: &mut Slots<Cell<i32>>) {
    next(s);
}
pub fn concrete_cell(s: &mut Slots<Cell<i32>>) {
    sort_pair(s, 1, 2);
}
pub fn effect<T>(s: &mut Slots<T>, p: &mut usize) -> bool {
    (s.compare)(&s.items[{ *p += 1; *p }], &s.items[0])
}
pub struct RefOperator<T> {
    pub items: Vec<T>,
    pub pick: fn(&T, &T) -> T,
}
pub fn select<T>(s: &RefOperator<T>) -> T {
    (s.pick)(&s.items[0], &s.items[1])
}
"""

SHARED_ORACLE = r"""
fn main() {
    let mut s = Slots { items: vec![5, 7, 2], compare: |a, b| a > b };
    sort_pair(&mut s, 0, 2);
    assert_eq!(s.items, [2, 7, 5]);
    next(&mut s);
    assert_eq!(s.items, [2, 5, 7]);
    s.compare = |a, b| a < b;
    run(&mut s);
    assert_eq!(s.items, [7, 2, 5]);
    sort_pair(&mut s, 1, 2);
    assert_eq!(s.items, [7, 5, 2]);
    let mut t = Slots { items: vec![5, 7, 2], compare: |a, b| a > b };
    next(&mut t);
    assert_eq!(t.items, [2, 5, 7]);
    reverse_if(&mut t.items, true);
    assert_eq!(t.items, [5, 2, 7]);
    ascending(&mut t.items);
    assert_eq!(t.items, [2, 5, 7]);
    reverse_if(&mut t.items, true);
    assert_eq!(t.items, [5, 2, 7]);
}
"""

SHARED_NATIVE = r"""
fn greater(a: i32, b: i32) -> bool { a > b }
fn less(a: i32, b: i32) -> bool { a < b }
test "shared element projections respect the current field and argument order" {
    let s = Slots<i32> { items: [5i32,7,2].to_vec(), compare: greater }
    sort_pair<i32>(mut s, 0, 2)
    assert s.items[0] == 2 && s.items[1] == 7 && s.items[2] == 5
    next<i32>(mut s)
    assert s.items[0] == 2 && s.items[1] == 5 && s.items[2] == 7
    s.compare = less
    run(mut s)
    assert s.items[0] == 7 && s.items[1] == 2 && s.items[2] == 5
    @SORT_PAIR@(mut s, 1, 2)
    assert s.items[0] == 7 && s.items[1] == 5 && s.items[2] == 2
    let t = Slots<i32> { items: [5i32,7,2].to_vec(), compare: greater }
    @NEXT@(mut t)
    assert t.items[0] == 2 && t.items[1] == 5 && t.items[2] == 7
    reverse_if<i32>(mut t.items, true)
    assert t.items[0] == 5 && t.items[1] == 2 && t.items[2] == 7
    ascending(mut t.items)
    assert t.items[0] == 2 && t.items[1] == 5 && t.items[2] == 7
    @REVERSE_IF@(mut t.items, true)
    assert t.items[0] == 5 && t.items[1] == 2 && t.items[2] == 7
}
"""


FOLD_SOURCE = r"""
pub fn go<I: Iterator<Item = Option<i32>>, F: FnMut(i32, i32) -> i32>(
    iter: &mut I,
    mut v: i32,
    mut f: F,
) -> Option<i32> {
    for n in iter {
        v = f(v, n?);
    }
    Some(v)
}
pub fn invoke<I: Iterator<Item = Option<i32>>>(iter: &mut I) -> Option<i32> {
    go(iter, 7, |a, b| a * 10 + b)
}
pub struct Steps {
    pub n: i32,
}
impl Iterator for Steps {
    type Item = Option<i32>;
    fn next(&mut self) -> Option<Self::Item> {
        self.n += 1;
        match self.n {
            1 => Some(Some(2)),
            2 => Some(Some(3)),
            3 => Some(None),
            4 => Some(Some(5)),
            5 => Some(Some(8)),
            _ => None,
        }
    }
}
pub fn call(s: &mut Steps) -> Option<i32> {
    go(s, 7, |a, b| a * 10 + b)
}
pub fn relay<T: Into<i32>>(s: &mut Steps, v: T) -> Option<i32> {
    go(s, v.into(), |a, b| a * 10 + b)
}
pub fn entry(s: &mut Steps) -> Option<i32> {
    relay(s, 7u8)
}
pub struct Errors {
    pub n: i32,
}
impl Iterator for Errors {
    type Item = Result<i32, i32>;
    fn next(&mut self) -> Option<Self::Item> {
        self.n += 1;
        match self.n {
            1 => Some(Ok(2)),
            2 => Some(Ok(3)),
            3 => Some(Err(42)),
            4 => Some(Ok(5)),
            5 => Some(Ok(8)),
            _ => None,
        }
    }
}
pub trait Ops: Iterator {
    fn probe(&mut self) -> Option<Self::Item> {
        self.next()
    }
    fn combine<A, E, B, F>(&mut self, mut start: B, mut f: F) -> Result<B, E>
    where
        Self: Iterator<Item = Result<A, E>>,
        F: FnMut(B, A) -> B,
    {
        for elt in self {
            start = f(start, elt?);
        }
        Ok(start)
    }
    fn accumulate<A, B, F>(&mut self, mut start: B, mut f: F) -> Option<B>
    where
        Self: Iterator<Item = Option<A>>,
        F: FnMut(B, A) -> B,
    {
        for elt in self {
            start = f(start, elt?);
        }
        Some(start)
    }
}
"""

FOLD_ORACLE = r"""
impl Ops for Steps {}
impl Ops for Errors {}
fn digit(a: i32, b: i32) -> i32 { a * 10 + b }
fn main() {
    let mut s = Steps { n: 0 };
    assert_eq!(s.accumulate(7, digit), None);
    assert_eq!(s.n, 3);
    assert_eq!(s.accumulate(7, digit), Some(758));
    assert_eq!(s.n, 6);
    assert_eq!(s.accumulate(7, digit), Some(7));
    assert_eq!(s.n, 7);

    let mut e = Errors { n: 0 };
    assert_eq!(e.combine(7, digit), Err(42));
    assert_eq!(e.n, 3);
    assert_eq!(e.combine(7, digit), Ok(758));
    assert_eq!(e.n, 6);
    assert_eq!(e.combine(7, digit), Ok(7));
    assert_eq!(e.n, 7);

    let mut s = Steps { n: 0 };
    assert_eq!(go(&mut s, 7, digit), None);
    assert_eq!(s.n, 3);
    assert_eq!(relay(&mut s, 7u8), Some(758));
    assert_eq!(relay(&mut Steps { n: 3 }, 7u8), Some(758));
    let mut u = Steps { n: 0 };
    assert_eq!(entry(&mut u), None);
    assert_eq!(u.n, 3);
    assert_eq!(call(&mut u), Some(758));
    assert_eq!(invoke(&mut Steps { n: 3 }), Some(758));
}
"""

FOLD_NATIVE = r"""
impl BaTrait_Ops<Option<i32>> for Steps {}
impl BaTrait_Ops<std.Result<i32,i32>> for Errors {}
fn digit(move a:i32, move b:i32) -> i32 { a * 10 + b }
test "stop after None and resume" {
    let s = Steps { n:0 }
    assert accumulate<Option<i32>,Steps,i32,i32>(mut s, move 7, digit).is_none()
    assert s.n == 3
    assert accumulate<Option<i32>,Steps,i32,i32>(mut s, move 7, digit) == Option<i32>.Some(758)
    assert s.n == 6
    assert accumulate<Option<i32>,Steps,i32,i32>(mut s, move 7, digit) == Option<i32>.Some(7)
    assert s.n == 7
}
test "stop after Err and resume" {
    let s = Errors { n:0 }
    let a = combine<std.Result<i32,i32>,Errors,i32,i32,i32>(mut s, move 7, digit)
    assert match a { .Err(e) => e == 42, .Ok(_) => false }
    assert s.n == 3
    let b = combine<std.Result<i32,i32>,Errors,i32,i32,i32>(mut s, move 7, digit)
    assert match b { .Ok(v) => v == 758, .Err(_) => false }
    assert s.n == 6
    let c = combine<std.Result<i32,i32>,Errors,i32,i32,i32>(mut s, move 7, digit)
    assert match c { .Ok(v) => v == 7, .Err(_) => false }
    assert s.n == 7
}
impl BaTrait_std_convert_Into<i32> for u8 {
    fn into_T(move x: Self) -> i32 { x.to_i32() }
}
test "specialization and callers reuse the same cursor" {
    let s = Steps { n:0 }
    assert go<Steps>(mut s, 7, { (a:i32, b:i32) -> i32 => a*10+b }).is_none()
    assert s.n == 3
    assert relay<u8>(mut s, move 7u8) == Option<i32>.Some(758)
    let t = Steps { n:3 }
    assert @RELAY@(mut t, 7u8) == Option<i32>.Some(758)
    let u = Steps { n:0 }
    assert entry(mut u).is_none()
    assert u.n == 3
    assert call(mut u) == Option<i32>.Some(758)
    let v = Steps { n:3 }
    assert invoke<Steps>(mut v) == Option<i32>.Some(758)
}
"""


RECURSIVE_SOURCE = r"""
pub fn cascade<T, F: FnMut(T, T) -> T>(
    start: T,
    mut rest: Vec<Result<T, Option<T>>>,
    f: &mut F,
) -> T {
    let Some(item) = rest.pop() else { return start };
    match item {
        Ok(x) => cascade(f(start, x), rest, f),
        Err(None) => start,
        Err(Some(x)) => f(start, x),
    }
}
pub fn twice<T, F: FnMut(T, T) -> T>(a: T, b: T, c: T, d: T, mut f: F) -> T {
    let v = cascade(a, vec![Err(Some(c)), Ok(b)], &mut f);
    cascade(v, vec![Err(None), Ok(d)], &mut f)
}
pub fn digits<T: Into<i32>>(a: T) -> i32 {
    let mut calls = 0;
    let out = twice(a.into(), 3, 4, 5, |x, y| {
        calls += 1;
        x * 10 + y + calls
    });
    out + calls * 10000
}
pub fn example() -> i32 {
    digits(2u8)
}
pub fn forward_by_value<F: FnMut(i32) -> i32>(mut f: F) -> i32 {
    f(42)
}
pub fn forward_reborrow<F: FnMut(i32) -> i32>(mut f: F) -> i32 {
    let first = forward_by_value(&mut f);
    f(first)
}
pub fn guarded(x: Result<i32, Option<i32>>) -> i32 {
    match x {
        Ok(x) => x,
        Err(Some(v)) if v > 0 => v,
        _ => 0,
    }
}
pub enum Other { None, Some(i32) }
pub fn unrelated(x: Result<i32, Other>) -> i32 {
    match x {
        Ok(x) => x,
        Err(Other::Some(v)) => v,
        Err(Other::None) => 0,
    }
}
"""

RECURSIVE_ORACLE = r"""
fn main() {
    let mut calls = 0;
    let v = cascade(vec![1], vec![Err(Some(vec![3])), Ok(vec![2])], &mut |mut a, b| {
        calls += 1;
        a.extend(b);
        a
    });
    assert_eq!(v, [1, 2, 3]);
    assert_eq!(calls, 2);
    let mut calls = 0;
    assert_eq!(twice(2, 3, 4, 5, |a, b| {
        calls += 1;
        a * 10 + b + calls
    }), 2468);
    assert_eq!(calls, 3);
    assert_eq!(digits(2u8), 32468);
    assert_eq!(example(), 32468);
    let mut calls = 0;
    assert_eq!(forward_reborrow(|x| {
        calls += 1;
        x + calls
    }), 45);
    assert_eq!(calls, 2);
}
"""

RECURSIVE_NATIVE = r"""
impl BaTrait_std_convert_Into<i32> for u8 {
    fn into_T(move x: Self) -> i32 { x.to_i32() }
}
test "move vector out of nested error" {
    let calls:i32 = 0
    let start:Vec<i32> = [1]
    let rest:Vec<std.Result<Vec<i32>,Option<Vec<i32>>>> = [
        std.Result<Vec<i32>,Option<Vec<i32>>>.Err(Option<Vec<i32>>.Some([3])),
        std.Result<Vec<i32>,Option<Vec<i32>>>.Ok([2])
    ]
    let v = cascade<Vec<i32>>(move start, move rest, {
        (move a:Vec<i32>, move b:Vec<i32>) -> Vec<i32> => {
            calls += 1
            for x in b { a.push(x) }
            a
        }
    })
    assert v == [1i32, 2, 3]
    assert calls == 2
}
test "reuse a callback after recursion" {
    let calls:i32 = 0
    let v = twice<i32>(move 2, move 3, move 4, move 5, {
        (move a:i32, move b:i32) -> i32 => {
            calls += 1
            a * 10 + b + calls
        }
    })
    assert v == 2468
    assert calls == 3
    assert digits<u8>(move 2u8) == 32468
    assert @DIGITS@(2u8) == 32468
    assert example() == 32468
    let count:i32 = 0
    let result = forward_reborrow({ (x:i32) -> i32 => {
        count += 1
        x + count
    } })
    assert result == 45
    assert count == 2
}
"""


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("rustup")
    and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires Blood and the pinned rustc-dev nightly",
)
class FieldCallbacks(unittest.TestCase):
    def test_native_witnesses_and_pointer_instances(self):
        self.compare(
            SOURCE, ORACLE, NATIVE, {"temporary", "drop_capture"},
            ("run", "merge", "build", "apply", "choose", "prefix"), 7,
        )

    def test_temporary_owner_and_consuming_receiver(self):
        self.compare(
            OWNER_SOURCE, OWNER_ORACLE, OWNER_NATIVE,
            {"guard", "twocalls", "extra", "drop_temp", "borrowed", "return_ref", "dtor"},
            ("once", "temporary"), 3,
        )

    def test_fallible_callbacks(self):
        self.compare(
            FALLIBLE_SOURCE, FALLIBLE_ORACLE, FALLIBLE_NATIVE, {"bad"}, ("via",), 5,
        )

    def test_callback_writes_to_captured_slice_fields(self):
        def native(oracle):
            lines = oracle.splitlines()
            self.assertEqual(len(lines), 12)
            checks = []
            for n in range(4):
                for name in ("write", "forward", "indirect"):
                    checks.append(f'test "channel {name} {n}" {{')
                    checks.append("let buf: [Pixel; 3] = [Pixel { channels: [19, 20], alpha: 21 }; 3]")
                    checks.append(f"{name}(mut buf, {n})")
                    for i, line in enumerate(lines[n * 3:n * 3 + 3]):
                        a, b, c = map(int, line.split())
                        checks.append(f"assert buf[{i}].channels[0] == {a} && buf[{i}].channels[1] == {b}")
                        checks.append(f"assert buf[{i}].alpha == {c}")
                    checks.append("}")
            return "\n".join(checks)

        self.compare(CHANNEL_SOURCE, CHANNEL_ORACLE, native, {"side_effect", "moved"}, (), 12)

    def test_fallible_callback_reborrows_the_same_slice(self):
        def native(oracle):
            code = SLICE_NATIVE
            for stop, line in enumerate(oracle.splitlines()):
                error, first, second = map(int, line.split())
                code += f"""
test "slice callback stop {stop}" {{
    let data: [u8; 2] = [7, 8]
    let action = Action {{ count: 0, stop: {stop} }}
    let result = try repeat<Action>(mut data, move action)
    assert match result {{ .Ok(_) => 0u8, .Err(e) => e.value }} == {error}u8
    assert data[0] == {first}u8 && data[1] == {second}u8
}}
"""
            return code

        self.compare(SLICE_SOURCE, SLICE_ORACLE, native, {"computed"}, (), 3)

    def test_whole_loan_and_nested_mutable_zip(self):
        self.compare(
            LOAN_SOURCE, LOAN_ORACLE, LOAN_NATIVE, {"computed", "different"}, ("apply_delta",), 2,
        )

    def test_shared_element_pointer(self):
        self.compare(
            SHARED_SOURCE, SHARED_ORACLE, SHARED_NATIVE,
            {"interior", "concrete_cell", "effect", "select"},
            ("sort_pair", "next", "reverse_if"), 1,
        )

    def test_short_circuit_borrowed_iterator(self):
        self.compare(
            FOLD_SOURCE, FOLD_ORACLE, FOLD_NATIVE, set(), ("relay",), 3,
        )

    def test_recursive_callback_and_nested_error(self):
        self.compare(
            RECURSIVE_SOURCE, RECURSIVE_ORACLE, RECURSIVE_NATIVE,
            {"guarded", "unrelated"}, ("digits",), 2,
        )

    def compare(self, rust, main, native, rejected, instances, count):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "callbacks.rs"
            source.write_text(rust)
            oracle = root / "oracle.rs"
            oracle.write_text(rust + main)
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle, "-o", root / "oracle"],
                check=True,
            )
            expected = subprocess.check_output([root / "oracle"], text=True)
            if callable(native):
                native = native(expected)
            port = root / "port"
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc", source, port],
                check=True, stdout=subprocess.PIPE,
            )
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors"], cwd=port, capture_output=True,
            )
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(
                {f["name"] for f in report["functions"] if f["todo"]},
                rejected,
            )
            for name in instances:
                rust_name = f"Ops::<T, F>::{name}" if name in ("run", "merge") else name
                instance, = [
                    item for item in report["instances"]
                    if item["rust"] == rust_name and not item["todo"]
                ]
                native = native.replace(f"@{name.upper()}@", instance["name"])
            with (port / "port.blood").open("a") as output:
                output.write(native)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native-db"],
                cwd=port, text=True, capture_output=True,
                env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            log = result.stdout + result.stderr
            self.assertEqual(result.returncode, 0, log)
            self.assertIn(f"executed={count} passed={count} failed=0 skipped=0 refused=0", log)
