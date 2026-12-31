"""Cardinality of stateful hash tables, including the pinned itertools adaptors."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, ROOT, TOOLCHAIN, installed

ITERTOOLS = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", ROOT.parent / "clones/itertools"))

SOURCE = """
use std::collections::HashMap;
use std::hash::{BuildHasher, DefaultHasher, Hash, Hasher, RandomState};

pub struct Store<T, K, S> {
    pub tag: T,
    pub cache: HashMap<K, (), S>,
}

pub fn assemble<T, K: Hash + Eq, S: BuildHasher>(tag: T, state: S) -> Store<T, K, S> {
    Store { tag, cache: HashMap::with_hasher(state) }
}
pub fn inspect<T, K, S>(s: &Store<T, K, S>) -> (usize, bool) {
    (s.cache.len(), s.cache.is_empty())
}

#[derive(Clone, Copy)]
pub struct Seed(pub u32);
impl BuildHasher for Seed {
    type Hasher = DefaultHasher;
    fn build_hasher(&self) -> DefaultHasher { panic!("builder invoked") }
}

pub fn touch(n: &mut u32, x: u32) -> u32 { *n = *n * 10 + x; *n }
pub fn direct(n: &mut u32) -> Store<u32, i32, Seed> {
    Store { tag: touch(n, 1), cache: HashMap::with_hasher(Seed(touch(n, 2))) }
}
pub fn ordered(n: &mut u32) -> Store<u32, i32, Seed> {
    assemble(touch(n, 1), Seed(touch(n, 2)))
}
pub fn show(s: &Store<u32, i32, Seed>) -> (usize, bool) { inspect(s) }
pub fn effect(n: &mut u32) -> bool { direct(n).cache.is_empty() }

pub struct Parity(pub u32);
impl PartialEq for Parity {
    fn eq(&self, rhs: &Self) -> bool { self.0 % 2 == rhs.0 % 2 }
}
impl Eq for Parity {}
impl Hash for Parity {
    fn hash<H: Hasher>(&self, h: &mut H) { (self.0 % 2).hash(h) }
}
pub fn custom(s: &Store<u32, Parity, Seed>) -> (usize, bool) { inspect(s) }
pub fn change(s: &mut Store<u32, Parity, RandomState>, k: Parity) -> bool {
    s.cache.insert(k, ()).is_none()
}
pub fn insert<K: Eq + Hash, S: BuildHasher>(s: &mut Store<u32, K, S>, k: K) -> bool {
    s.cache.insert(k, ()).is_none()
}
pub fn entry(s: &mut Store<u32, i32, Seed>, k: i32) { s.cache.entry(k).or_insert(()); }
type Concrete = Store<u32, i32, RandomState>;
pub fn leak(y: Concrete) -> HashMap<i32, ()> { let Store { cache, .. } = y; cache }
pub fn replace(y: &mut Concrete) { y.cache = HashMap::new() }
pub fn rebuild(y: Concrete) -> Concrete { Store { cache: HashMap::new(), ..y } }
pub fn inherited(y: Concrete) -> Concrete { Store { tag: 4, ..y } }
pub fn closure(y: &Concrete) -> usize { (|| usize::from(y.cache.contains_key(&1)))() }
pub fn concrete_insert(y: &mut Concrete, k: i32) -> bool { insert(y, k) }
pub fn lookup(y: &Concrete) -> bool { y.cache.contains_key(&1) }
pub fn alias(y: &Concrete) -> usize { let t = &y.cache; t.len() }
#[derive(Default)]
pub struct Derived<S> { pub map: HashMap<i32, (), S> }
pub fn from_default() -> Derived<RandomState> { Derived::default() }

pub struct Other;
impl Other {
    pub fn with_hasher<S>(_: S) -> HashMap<i32, (), S> { panic!("different constructor") }
}
pub fn fake<S>(s: S) -> Store<u32, i32, S> { Store { tag: 1, cache: Other::with_hasher(s) } }

pub struct Flags<K, S> { pub tag: u32, table: HashMap<K, bool, S> }
pub struct Nested<K, S> { inner: Flags<K, S> }
pub fn flags<K, S>(tag: u32, seed: S) -> Nested<K, S> {
    Nested { inner: Flags { tag, table: HashMap::with_hasher(seed) } }
}
pub fn init(n: &mut u32) -> Nested<i32, Seed> {
    flags(touch(n, 1), Seed(touch(n, 2)))
}
pub fn modify(s: &mut Nested<Parity, Seed>, k: Parity) {
    s.inner.table.insert(k, true);
}
pub fn detach(s: Nested<i32, RandomState>) -> HashMap<i32, bool> {
    let Flags { table, .. } = s.inner;
    table
}
pub fn transfer<K, S>(table: HashMap<K, bool, S>) -> Flags<K, S> {
    Flags { tag: 42, table }
}
"""

ORACLE = """
fn main() {
    let mut n = 0;
    let result = ordered(&mut n);
    let mut steps = 0;
    let flags = init(&mut steps);
    assert!(flags.inner.table.is_empty());
    assert_eq!((flags.inner.tag, flags.inner.table.hasher().0, steps),
               (result.tag, result.cache.hasher().0, n));
    assert_eq!(show(&result), (0, true));
    let mut again = 0;
    let second = direct(&mut again);
    assert_eq!((second.tag, second.cache.hasher().0, again),
               (result.tag, result.cache.hasher().0, n));
    let mut trace = 0;
    assert!(effect(&mut trace));
    assert_eq!(trace, n);
    let untouched = assemble(0, Seed(42));
    assert_eq!(custom(&untouched), (0, true));
    let mut other = assemble(0u32, RandomState::new());
    assert!(change(&mut other, Parity(1)));
    assert!(!change(&mut other, Parity(3)));
    assert!(change(&mut other, Parity(2)));
    assert_eq!(inspect(&other), (2, false));
    let mut primitive = assemble(0u32, RandomState::new());
    for k in [1, 1, 0] {
        primitive.cache.insert(k, ());
    }
    println!("{} {} {} {}", result.tag, result.cache.hasher().0, n, inspect(&primitive).0);
}
"""

REDUCTIONS = """
use std::collections::HashMap;
use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher, Hash, RandomState};
pub struct Batch<I: Iterator, S> {
    cursor: I,
    history: HashMap<I::Item, (), S>,
}
pub struct Rows<F, K, S, I> {
    projection: F,
    cache: HashMap<K, (), S>,
    rest: I,
}
fn population<K: Hash + Eq, S: BuildHasher, A: IntoIterator<Item = K>>(
    mut m: HashMap<K, (), S>,
    a: A,
) -> usize {
    let before = m.len();
    m.extend(a.into_iter().map(|q| (q, ())));
    m.len() - before
}
pub fn tally<I: Iterator, S: BuildHasher>(x: Batch<I, S>) -> usize
where
    I::Item: Eq + Hash,
{
    let items = x.cursor;
    let seen = x.history;
    population(seen, items)
}
pub fn mapped<I: Iterator, F: FnMut(&I::Item) -> K, K: Eq + Hash, S: BuildHasher>(
    x: Rows<F, K, S, I>,
) -> usize {
    let mut step = x.projection;
    population(x.cache, x.rest.map(move |entry| step(&entry)))
}
pub fn finish(x: Batch<std::vec::IntoIter<i32>, RandomState>) -> usize {
    tally(x)
}
pub fn finish_by(x: Rows<fn(&i32) -> i32, i32, RandomState, std::vec::IntoIter<i32>>) -> usize {
    mapped(x)
}
pub fn bad_builder(x: Batch<std::vec::IntoIter<i32>, BuildHasherDefault<DefaultHasher>>) -> usize {
    tally(x)
}
pub fn bad_stream(x: Batch<std::ops::Range<i32>, RandomState>) -> usize {
    tally(x)
}
pub fn extra<I: Iterator, F: FnMut(&I::Item) -> K, K: Eq + Hash, S: BuildHasher>(
    x: Rows<F, K, S, I>,
) -> usize {
    let mut step = x.projection;
    population(
        x.cache,
        x.rest.map(move |entry| {
            step(&entry);
            step(&entry)
        }),
    )
}
pub fn wrong_order<I: Iterator, S: BuildHasher>(x: Batch<I, S>) -> usize
where
    I: DoubleEndedIterator,
    I::Item: Eq + Hash,
{
    population(x.history, x.cursor.rev())
}
#[derive(Clone, Eq)]
pub struct Parity(i32);
impl PartialEq for Parity {
    fn eq(&self, b: &Self) -> bool {
        self.0 % 2 == b.0 % 2
    }
}
impl Hash for Parity {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        (self.0 % 2).hash(h)
    }
}
pub fn parity(x: Batch<std::vec::IntoIter<Parity>, RandomState>) -> usize {
    tally(x)
}
use std::collections::hash_map::Entry;
pub fn pick<I: DoubleEndedIterator, S: BuildHasher>(x: &mut Batch<I, S>) -> Option<I::Item>
where
    I::Item: Clone + Eq + Hash,
{
    let table = &mut x.history;
    (&mut x.cursor).rev().find_map(|v| {
        if let Entry::Vacant(slot) = table.entry(v) {
            let copy = slot.key().clone();
            slot.insert(());
            Some(copy)
        } else {
            None
        }
    })
}
pub fn pick_by<I: Iterator, F: FnMut(&I::Item) -> K, K: Eq + Hash, S: BuildHasher>(
    x: &mut Rows<F, K, S, I>,
) -> Option<I::Item> {
    let table = &mut x.cache;
    let cb = &mut x.projection;
    x.rest.find(|entry| table.insert(cb(entry), ()).is_none())
}
pub fn pick_direct(x: &mut Batch<std::vec::IntoIter<i32>, RandomState>) -> Option<i32> {
    pick(x)
}
pub fn pick_by_direct(
    x: &mut Rows<fn(&i32) -> i32, i32, RandomState, std::vec::IntoIter<i32>>,
) -> Option<i32> {
    pick_by(x)
}
pub fn custom_builder(
    x: &mut Batch<std::vec::IntoIter<i32>, BuildHasherDefault<DefaultHasher>>,
) -> Option<i32> {
    pick(x)
}
pub fn other_stream(x: &mut Batch<std::ops::Range<i32>, RandomState>) -> Option<i32> {
    pick(x)
}
pub fn custom_key(x: &mut Batch<std::vec::IntoIter<Parity>, RandomState>) -> Option<Parity> {
    pick(x)
}
pub fn wrong_variant<I: Iterator, S: BuildHasher>(x: &mut Batch<I, S>) -> Option<I::Item>
where
    I::Item: Clone + Eq + Hash,
{
    let Batch { cursor, history } = x;
    cursor.find_map(|v| {
        if let Entry::Occupied(slot) = history.entry(v) {
            return Some(slot.key().clone());
        }
        None
    })
}
pub fn forgotten_insert<I: Iterator, S: BuildHasher>(x: &mut Batch<I, S>) -> Option<I::Item>
where
    I::Item: Clone + Eq + Hash,
{
    let Batch { cursor, history } = x;
    cursor.find_map(|v| {
        if let Entry::Vacant(slot) = history.entry(v) {
            let copy = slot.key().clone();
            return Some(copy);
        }
        None
    })
}
pub fn repeated<I: Iterator, F: FnMut(&I::Item) -> K, K: Eq + Hash, S: BuildHasher>(
    x: &mut Rows<F, K, S, I>,
) -> Option<I::Item> {
    let Rows {
        projection,
        cache,
        rest,
    } = x;
    rest.find(|entry| {
        projection(entry);
        cache.insert(projection(entry), ()).is_none()
    })
}
pub fn occupied<I: Iterator, F: FnMut(&I::Item) -> K, K: Eq + Hash, S: BuildHasher>(
    x: &mut Rows<F, K, S, I>,
) -> Option<I::Item> {
    let Rows {
        projection,
        cache,
        rest,
    } = x;
    rest.find(|entry| cache.insert(projection(entry), ()).is_some())
}

use std::collections::HashSet;
pub fn distinct<I: Iterator, S: BuildHasher>(stream: &mut I, seed: S) -> bool
where I::Item: Hash + Eq {
    let mut seen = HashSet::with_hasher(seed);
    stream.all(|x| seen.insert(x))
}
pub fn distinct_direct(it: &mut std::vec::IntoIter<i32>, seed: RandomState) -> bool {
    distinct(it, seed)
}
pub fn distinct_custom(it: &mut std::vec::IntoIter<Parity>, seed: RandomState) -> bool {
    distinct(it, seed)
}
pub fn distinct_builder(it: &mut std::vec::IntoIter<i32>, seed: BuildHasherDefault<DefaultHasher>) -> bool {
    distinct(it, seed)
}
pub struct Poll;
impl Iterator for Poll {
    type Item = i32;
    fn next(&mut self) -> Option<i32> { None }
    fn all<F: FnMut(i32) -> bool>(&mut self, _: F) -> bool { panic!() }
}
pub fn distinct_override(it: &mut Poll, seed: RandomState) -> bool { distinct(it, seed) }
pub fn repeated_insert<I: Iterator<Item=i32>, S: BuildHasher>(it: &mut I, seed: S) -> bool {
    let mut seen = HashSet::with_hasher(seed);
    it.all(|x| { seen.insert(x); seen.insert(x) })
}
pub fn alternative<I: Iterator, S: BuildHasher>(it: &mut I, seed: S) -> bool
where I::Item: Hash + Eq {
    let mut seen = HashSet::with_hasher(seed);
    it.any(|x| seen.insert(x))
}
pub trait Histogram: Iterator + Sized {
    fn tally_items<S: BuildHasher>(self, seed: S) -> HashMap<Self::Item, usize, S>
    where Self::Item: Eq + Hash {
        let mut counts = HashMap::with_hasher(seed);
        self.for_each(|key| *counts.entry(key).or_default() += 1);
        counts
    }
}
impl<I: Iterator> Histogram for I {}
pub fn transform<I: Iterator, K: Hash + Eq, F: FnMut(I::Item) -> K, S: BuildHasher>(
    input: I, f: F, seed: S,
) -> HashMap<K, usize, S> {
    input.map(f).tally_items(seed)
}
pub fn by_class(it: std::vec::IntoIter<i32>, op: fn(i32) -> u32, seed: RandomState) -> HashMap<u32, usize> {
    transform(it, op, seed)
}
pub fn key_class(i: i32) -> u32 { if i < 0 { 1 } else { 2 } }
pub fn changed_key(it: std::vec::IntoIter<i32>, op: fn(i32) -> Parity, seed: RandomState) -> HashMap<Parity, usize> {
    transform(it, op, seed)
}
pub fn repeated_key<I: Iterator<Item=i32>, K: Hash + Eq, F: FnMut(i32) -> K, S: BuildHasher>(
    input: I, mut f: F, seed: S,
) -> HashMap<K, usize, S> {
    input.map(|x| { f(x); f(x) }).tally_items(seed)
}
pub trait Different: Iterator + Sized {
    fn replaced<S: BuildHasher>(self, seed: S) -> HashMap<Self::Item, usize, S>
    where Self::Item: Eq + Hash {
        let mut counts = HashMap::with_hasher(seed);
        self.for_each(|key| *counts.entry(key).or_default() += 1);
        counts
    }
}
impl<I: Iterator> Different for I {
    fn replaced<S: BuildHasher>(self, _: S) -> HashMap<Self::Item, usize, S>
    where Self::Item: Eq + Hash { panic!() }
}
pub fn wrong_dispatch<I: Iterator, K: Hash + Eq, F: FnMut(I::Item) -> K, S: BuildHasher>(
    input: I, f: F, seed: S,
) -> HashMap<K, usize, S> {
    input.map(f).replaced(seed)
}
"""

REDUCTION_ORACLE = """
fn main() {
    let counts = by_class(vec![4, -1, 0, 5, -7].into_iter(), key_class, RandomState::new());
    println!("{} {} {}", counts.len(), counts[&1], counts[&2]);
    let mut it = vec![5, 2, 5, -1, 7].into_iter();
    let result = distinct_direct(&mut it, RandomState::new());
    println!("{} {:?}", result, it.as_slice());
    let cursor = || vec![4, 5, 1, 4, 6].into_iter();
    let history = || HashMap::from([(1, ())]);
    let a = finish(Batch { cursor: cursor(), history: history() });
    let b = finish_by(Rows { projection: |x| x % 3, cache: history(), rest: cursor() });
    assert_eq!(parity(Batch {
        cursor: vec![Parity(1), Parity(3), Parity(4)].into_iter(), history: HashMap::new(),
    }), 2);
    let mut batch = Batch { cursor: cursor(), history: history() };
    let mut rows = Rows { projection: (|x: &i32| x % 3) as fn(&i32) -> i32,
        cache: history(), rest: cursor() };
    let last = pick_direct(&mut batch).unwrap();
    let first = pick_by_direct(&mut rows).unwrap();
    println!("{} {} {} {} {} {}", a, b, last, first, finish(batch), finish_by(rows));
}
"""

FLAG_SOURCE = """
use std::{collections::HashMap, hash::{BuildHasher, Hash, RandomState}};
pub trait Split<K,V> {
    fn view(&self) -> &K;
    fn release(self) -> K;
    fn output(self) -> V;
}
pub trait Op<K,V> {
    type Row: Split<K,V>;
    fn apply(&mut self, v: V) -> Self::Row;
}
pub struct State<F,K,B> { table: HashMap<K,bool,B>, op: F, n: usize }
pub fn second<F: Op<K,V>, K: Eq+Hash, V, B: BuildHasher>(s: &mut State<F,K,B>, v: V) -> Option<V> {
    let row = s.op.apply(v);
    match s.table.get_mut(row.view()) {
        None => { s.table.insert(row.release(), false); s.n += 1; None }
        Some(true) => None,
        Some(slot) => { *slot = true; s.n -= 1; Some(row.output()) }
    }
}
pub struct Pair { k: u32, v: u32 }
impl Split<u32,u32> for Pair {
    fn view(&self) -> &u32 { &self.k }
    fn release(self) -> u32 { self.k }
    fn output(self) -> u32 { self.v + 15 }
}
pub struct Mod { count: u32 }
impl Op<u32,u32> for Mod {
    type Row = Pair;
    fn apply(&mut self, v:u32) -> Pair {
        self.count += 1;
        Pair { k: v % 3, v }
    }
}
pub fn step(s: &mut State<Mod,u32,RandomState>, v: u32) -> Option<u32> { second(s, v) }
pub fn custom(s: &mut State<Mod,u32,std::hash::BuildHasherDefault<std::hash::DefaultHasher>>, v:u32)
    -> Option<u32> { second(s, v) }
"""

FIND_SOURCE = FLAG_SOURCE.split("pub fn step(", 1)[0] + """
impl<F,K: Eq+Hash,B: BuildHasher> State<F,K,B> {
    pub fn hit<V>(&mut self, v: V) -> Option<V> where F: Op<K,V> {
        let row = self.op.apply(v);
        match self.table.get_mut(row.view()) {
            None => { self.table.insert(row.release(), false); self.n += 1; None }
            Some(true) => None,
            Some(slot) => { *slot = true; self.n -= 1; Some(row.output()) }
        }
    }
}
pub fn twice<I: Iterator,F: Op<K,I::Item>, K: Eq+Hash, B: BuildHasher>(
    w: &mut Window<I,F,K,B>
) -> Option<I::Item> {
    let Window { input, state } = w;
    input.find_map(|x| { state.n += 1; state.hit(x) })
}
pub fn modified<I: Iterator<Item=u32>,F: Op<K,u32>, K: Eq+Hash, B: BuildHasher>(
    w: &mut Window<I,F,K,B>
) -> Option<u32> {
    let Window { input, state } = w;
    input.find_map(|x| state.hit(x + 1))
}
pub struct Window<I,F,K,B> { input: I, state: State<F,K,B> }
pub fn first<I: Iterator,F: Op<K,I::Item>, K: Eq+Hash, B: BuildHasher>(
    w: &mut Window<I,F,K,B>
) -> Option<I::Item> {
    let Window { input, state } = w;
    input.find_map(|x| state.hit(x))
}
pub fn last<I: DoubleEndedIterator,F: Op<K,I::Item>, K: Eq+Hash, B: BuildHasher>(
    w: &mut Window<I,F,K,B>
) -> Option<I::Item> {
    let Window { input, state } = w;
    input.rev().find_map(|x| state.hit(x))
}
pub fn scan(w: &mut Window<std::vec::IntoIter<u32>,Mod,u32,RandomState>) -> Option<u32> {
    first(w)
}
pub fn back(w: &mut Window<std::vec::IntoIter<u32>,Mod,u32,RandomState>) -> Option<u32> {
    last(w)
}
pub fn other(w: &mut Window<std::ops::Range<u32>,Mod,u32,RandomState>) -> Option<u32> {
    first(w)
}
pub fn custom(w: &mut Window<std::vec::IntoIter<u32>,Mod,u32,
        std::hash::BuildHasherDefault<std::hash::DefaultHasher>>) -> Option<u32> {
    last(w)
}
"""

ITER_ORACLE = """
use std::hash::RandomState;
use itertools::Itertools;

struct Cursor(std::vec::IntoIter<i32>, bool);
struct UnusedSeed(u32);
impl std::hash::BuildHasher for UnusedSeed {
    type Hasher = std::hash::DefaultHasher;
    fn build_hasher(&self) -> Self::Hasher { panic!("unexpected hash with {}", self.0) }
}
impl Iterator for Cursor {
    type Item = i32;
    fn next(&mut self) -> Option<i32> { self.0.next() }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.0.len(), self.1.then_some(self.0.len()))
    }
}
fn main() {
    fn mark(trace: &mut u32, step: u32) -> u32 {
        *trace = *trace * 10 + step;
        *trace
    }
    let mut trace = 0;
    let mut calls = 0;
    let state = Cursor(vec![mark(&mut trace, 1) as i32].into_iter(), true).unique_by_with_hasher(
        { mark(&mut trace, 2); |v| { calls += 1; *v } },
        { mark(&mut trace, 3); RandomState::new() },
    );
    assert_eq!(state.size_hint(), (1, Some(1)));
    drop(state);
    println!("{} {}", trace, calls);
    for data in [vec![], vec![4], vec![4, 1, 1, 2], vec![3, 2, 5, 5, 7, 3, 1]] {
        println!("{:?}", data);
        let mut trace = 0;
        let mut calls = 0;
        let output = data.into_iter().counts_by_with_hasher(|value: i32| {
            trace = trace * 10 + value;
            calls += 1;
            (value + calls) % 3
        }, RandomState::new());
        println!("{} {} {} {} {} {}", trace, calls, output.len(),
                 output.get(&0).copied().unwrap_or(0), output.get(&1).copied().unwrap_or(0),
                 output.get(&2).copied().unwrap_or(0));
    }
    for data in [vec![], vec![-1], vec![5, 5, 5, 5], vec![1, 2, 3, 4],
                 vec![1, -2, 1, -2, 7, 7, 9], vec![1, 2, 3, 1]] {
        let mut it = data.into_iter();
        println!("{:?}", it.as_slice());
        for _ in 0..3 {
            let distinct = it.all_unique_with_hasher(RandomState::new());
            println!("{} {:?}", distinct, it.as_slice());
        }
    }
    for data in [vec![], vec![2], vec![5, 5, 5, 5], vec![1, 2, 2, 1, 4, 3, 3, 2, 1]] {
        let calls = std::cell::Cell::new(0);
        let order = std::cell::Cell::new(0i64);
        let mut plain = data.clone().into_iter().unique_with_hasher(RandomState::new());
        let mut by = data.into_iter().unique_by_with_hasher(|v| {
            calls.set(calls.get() + 1);
            order.set(order.get() * 10 + *v as i64);
            *v - calls.get()
        }, RandomState::new());
        for back in [true, false, false, true, false, true, true] {
            let a = if back { plain.next_back() } else { plain.next() };
            let b = if back { by.next_back() } else { by.next() };
            println!("{} {} {} {} {} {} {}", back, a.unwrap_or(-1), b.unwrap_or(-1),
                calls.get(), order.get(), plain.size_hint().1.unwrap(), by.size_hint().1.unwrap());
        }
    }
    for exact in [true, false] {
        for start in 0..=4 {
            let data = [5, 5, 7, 8];
            let input = || Cursor(data[start..].to_vec().into_iter(), exact);
            let identity = input().duplicates_with_hasher(UnusedSeed(13));
            let mut projections = 0;
            let projected = input().duplicates_by_with_hasher(
                |v| { projections += 1; *v - projections }, UnusedSeed(31),
            );
            assert_eq!(identity.size_hint(), projected.size_hint());
            let (dup_low, dup_high) = projected.size_hint();
            drop(projected);
            assert_eq!(projections, 0);
            let mut plain = input().unique_with_hasher(RandomState::new());
            let mut by = input().unique_by_with_hasher(|v| *v % 2, RandomState::new());
            for step in 0..=1 {
                assert_eq!(plain.size_hint(), by.size_hint());
                let (low, high) = plain.size_hint();
                println!("{} {} {} {} {}", exact, start, step, low, high.unwrap_or(99));
                if step == 0 {
                    assert_eq!(plain.next(), data.get(start).copied());
                    assert_eq!(by.next(), data.get(start).copied());
                }
            }
            let mut at = 0;
            let mut changing = data[start..].to_vec().into_iter().unique_by_with_hasher(
                |v| { at += 1; *v - at }, RandomState::new(),
            );
            let _ = changing.next();
            let projected = changing.count();
            assert_eq!(at as usize, data.len() - start);
            println!("{} {} {} {} {} {}", plain.count(), by.count(), projected,
                     dup_low, dup_high.unwrap_or(99), projections);
        }
    }
}
"""


def cursor_setup(data):
    return f"""
    let p = Unique<Vec<i32>, Ext_std__hash__RandomState, i32> {{
        iter: unique_by_with_hasher<Vec<i32>, i32, (), Ext_std__hash__RandomState>(
            {data}, (), Ext_std__hash__RandomState {{ k0: 1, k1: 2 }})
    }}
    let b = unique_by_with_hasher<Vec<i32>, i32, ChangingKey, Ext_std__hash__RandomState>(
        {data}, ChangingKey {{ at: 0, order: 0 }}, Ext_std__hash__RandomState {{ k0: 3, k1: 4 }})
"""


def hint(lo, hi):
    upper = "Option<u64>.None" if hi == "99" else f"Option<u64>.Some({hi}u64)"
    return f"({lo}u64, {upper})"


def distinct_step(method, expected):
    result, tail = expected.split(" ", 1)
    check = f"""
    assert {method}(mut it, Ext_std__hash__RandomState {{ k0: 1, k1: 2 }}) == {result}
"""
    remaining = json.loads(tail)
    check += f"    assert it.len() == {len(remaining)}\n"
    for i, value in enumerate(remaining):
        check += f"    assert it[{i}] == {value}\n"
    return check


def itertools_oracle(root, source):
    (root / "Cargo.toml").write_text(
        '[package]\nname="iterator_oracle"\nversion="0.1.0"\nedition="2021"\n'
        f'[dependencies]\nitertools={{path={json.dumps(str(ITERTOOLS.resolve()))}}}\n'
    )
    (root / "src").mkdir()
    (root / "src/main.rs").write_text(source)
    return subprocess.check_output(
        ["cargo", f"+{TOOLCHAIN}", "run", "--quiet", "--offline"], cwd=root, text=True
    ).splitlines()


def translate(source, out):
    subprocess.run(
        [*CLI, source, out],
        check=True, stdout=subprocess.PIPE,
    )
    return json.loads((out / "translation.json").read_text())


def native(case, out, tests, count):
    with (out / "port.blood").open("a") as port:
        port.write("\n" + tests)
    env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
    subprocess.run(["blood", "check", "--db", out.parent / "check.db"], cwd=out, check=True, env=env)
    result = subprocess.check_output(
        ["blood", "test", "port.blood", "--engine", "native", "--db", out.parent / "native.db"],
        text=True, cwd=out, env=env,
    )
    case.assertIn(f"executed={count} passed={count} failed=0 skipped=0 refused=0", result)


@unittest.skipUnless(installed(), "requires Blood and rustc")
class KeyTableTest(unittest.TestCase):
    def test_flag_search_dispatch(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            source.write_text(FIND_SOURCE)
            out = root / "port"
            report = translate(source, out)
            todo = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("first", "last", "scan", "back"):
                self.assertIsNone(todo[name], name)
            for name in ("other", "custom", "twice", "modified"):
                self.assertTrue(todo[name], name)
            instances = {f["rust"] for f in report["instances"] if f["todo"] is None}
            self.assertTrue({"first", "last"} <= instances)
            for f in report["instances"]:
                if "Range" in f["name"] or "BuildHasherDefault" in f["name"]:
                    self.assertTrue(f["todo"], f["name"])
            source.write_text(FIND_SOURCE + """
fn main() {
    let mut w = Window {
        input: vec![4, 0, 7, 10, 9, 5, 3, 8, 2].into_iter(),
        state: State { table: HashMap::new(), n: 0, op: Mod { count: 0 } },
    };
    for reverse in [false, true, false, true, false] {
        let hit = if reverse { back(&mut w) } else { scan(&mut w) };
        println!("{reverse} {} {} {} {} {}", hit.unwrap_or(0), w.state.n,
                 w.state.op.count, w.state.table.len(), w.input.len());
    }
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2021", source, "-o", binary], check=True)
            tests = """
test "specialized search calls the resolved update" {
    let w = Window<Vec<u32>, Mod, u32, Ext_std__hash__RandomState> {
        input: [4, 0, 7, 10, 9, 5, 3, 8, 2],
        state: State<Mod, u32, Ext_std__hash__RandomState> {
            table: (Map.new(), Ext_std__hash__RandomState { k0: 3, k1: 4 }), n: 0, op: Mod { count: 0 }
        }
    }
"""
            for row in subprocess.check_output([binary], text=True).splitlines():
                reverse, hit, count, calls, length, left = row.split()
                method = "back" if reverse == "true" else "scan"
                tests += f"""
    assert {method}(mut w).unwrap_or(0) == {hit}
    assert w.state.n == {count} && w.state.op.count == {calls}
    assert w.state.table.0.len() == {length} && w.input.len() == {left}
"""
            native(self, out, tests + "}\n", 1)

    def test_flag_dispatch(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            body = FLAG_SOURCE.split("pub fn second", 1)[1].split("pub struct Pair", 1)[0]
            variants = {
                "wrong_initial": body.replace("release(), false", "release(), true"),
                "wrong_slot": body.replace("*slot = true", "*slot = false"),
                "extra_effect": body.replace("let row", "s.n += 3; let row"),
                "wrong_arm": body.replace("Some(true)", "Some(false)"),
                "wrong_count": body.replace("s.n -= 1", "s.n += 1"),
                "guarded": body.replace("Some(true)", "Some(true) if s.n > 0"),
            }
            source.write_text(FLAG_SOURCE + "".join(f"pub fn {name}{fn}" for name, fn in variants.items()))
            out = root / "port"
            report = translate(source, out)
            todo = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("second", "step"):
                self.assertIsNone(todo[name], name)
            for name in (*variants, "custom"):
                self.assertTrue(todo[name], name)
            self.assertTrue(any(f["name"].startswith("second__") and not f["todo"]
                                for f in report["instances"]))
            source.write_text(FLAG_SOURCE + """
fn main() {
    let mut state = State { table: HashMap::new(), n: 0, op: Mod { count: 0 } };
    for v in [4, 7, 10, 0, 5, 3, 8, 2] {
        let hit = step(&mut state, v).unwrap_or(0);
        println!("{v} {hit} {} {} {}", state.n, state.op.count, state.table.len());
    }
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2021", source, "-o", binary], check=True)
            tests = """
test "resolved key projection and both consuming operations" {
    let state = State<Mod, u32, Ext_std__hash__RandomState> {
        table: (Map.new(), Ext_std__hash__RandomState { k0: 3, k1: 4 }), n: 0, op: Mod { count: 0 }
    }
"""
            for row in subprocess.check_output([binary], text=True).splitlines():
                v, hit, count, calls, length = row.split()
                tests += f"""
    assert step(mut state, {v}).unwrap_or(0) == {hit}
    assert state.n == {count} && state.op.count == {calls}
    assert state.table.0.len() == {length} && state.table.1.k0 == 3 && state.table.1.k1 == 4
"""
            native(self, out, tests + "}\n", 1)

    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
    def test_flag_table(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = ITERTOOLS.resolve() / "src"
            source = root / "oracle.rs"
            # Add the observer inside the module that owns the private fields.
            observe = """
    pub fn run() {
        for data in [vec![], vec![1], vec![1, 2, 3, 4], vec![1, 1, 1, 1],
                     vec![5, 6, 9, 10, 8, 7, 11, 13, 15], vec![5, 6, 9, 10, 8, 7, 5, 5, 5]] {
            for start_back in [false, true] {
                println!("cursor {data:?}");
                let calls = std::cell::Cell::new(0);
                let mut cursor = DuplicatesBy::new(data.clone().into_iter(), ByFn(|v: &i32| {
                    calls.set(calls.get() + 1);
                    *v - calls.get()
                }), RandomState::new());
                for step in 0..6 {
                    let reverse = (step % 2 == 1) ^ start_back;
                    let hit = if reverse { cursor.next_back() } else { cursor.next() };
                    let m = &cursor.meta;
                    print!("{reverse} {} {} {} {}", hit.unwrap_or(-1), m.pending, calls.get(), m.used.len());
                    let mut flags: Vec<_> = m.used.iter().collect();
                    flags.sort_unstable();
                    for (k, flag) in flags { print!(" {k} {flag}"); }
                    println!("|{:?}", cursor.iter.as_slice());
                }
            }
        }
        for data in [vec![1, 1, 1, 1], vec![4, 5, 5, 6, 9, 10, 11, 12], vec![3, 2, 1]] {
            let calls = std::cell::Cell::new(0);
            let mut cursor = DuplicatesBy::new(data.iter(), ByFn(|v: &i32| {
                calls.set(calls.get() + 1);
                *v - calls.get()
            }), RandomState::new());
            println!("start");
            for &v in &data {
                let m = &mut cursor.meta;
                let hit = m.filter(v);
                print!("{v} {} {} {} {}", hit.unwrap_or(-1), m.pending, calls.get(), m.used.len());
                let mut flags: Vec<_> = m.used.iter().collect();
                flags.sort_unstable();
                for (k, flag) in flags { print!(" {k} {flag}"); }
                println!();
            }
        }
    }
"""
            source.write_text(f'#[macro_use] #[path="{(src / "impl_macros.rs").as_posix()}"] mod macros;\n'
                              + (src / "duplicates_impl.rs").read_text().replace(
                                  "mod private {", "mod private {" + observe, 1)
                              + "\nfn main() { private::run() }\n")
            binary = root / "oracle"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2021", "-Awarnings",
                            source, "-o", binary], check=True)
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertEqual(len(rows), 18 + 12 * 7)
            out = root / "port"
            report = translate(ITERTOOLS / "Cargo.toml", out)
            todo = {f["name"]: f["todo"] for f in report["functions"]}
            op = "duplicates_impl__private__Meta_Key__F__S__filter"
            self.assertIsNone(todo[op])
            tests = """
pub struct Counter { calls: i32 }
impl BaFnMutR<i32, i32> for Counter {
    fn invoke(mut this: Self, arg0: i32) -> i32 {
        this.calls = this.calls + 1
        arg0 - this.calls
    }
}
impl BaEntryProject<i32, KeyValue<i32, i32>> for ByFn<Counter> {
    fn pack(mut this: Self, item: i32) -> KeyValue<i32, i32> {
        duplicates_impl__private__ByFn_F__make<i32, i32, Counter>(mut this, item)
    }
}
impl BaEntryParts<i32, i32> for KeyValue<i32, i32> {
    fn lookup(this: Self) -> i32 {
        duplicates_impl__private__KeyValue_K__V__key_ref<i32, i32>(this)
    }
    fn into_key(move this: Self) -> i32 {
        duplicates_impl__private__KeyValue_K__V__key<i32, i32>(move this)
    }
    fn into_value(move this: Self) -> i32 {
        duplicates_impl__private__KeyValue_K__V__value<i32, i32>(move this)
    }
}
"""
            for i, row in enumerate(rows):
                if row == "start" or row.startswith("cursor "):
                    data = row.removeprefix("cursor ") if row != "start" else "[]"
                    if i:
                        tests += "}\n"
                    tests += f"""
test "flag table {i}" {{
    let state = duplicates_by_with_hasher<Vec<i32>, i32, Counter, Ext_std__hash__RandomState>(
        {data}, Counter {{ calls: 0 }}, Ext_std__hash__RandomState {{ k0: 5, k1: 8 }})
"""
                    continue
                fields, sep, rest = row.partition("|")
                v, hit, pending, calls, length, *bits = fields.split()
                args = "<i32, i32, KeyValue<i32, i32>, ByFn<Counter>>"
                call = f"{op}{args}(mut state.meta, {v})"
                if sep:
                    method = "next_back" if v == "true" else "next"
                    target = f"duplicates_impl__private__DuplicatesBy_I__Key__F__S__{method}"
                    self.assertIsNone(todo[target])
                    call = f"{target}{args}(mut state)"
                expected = "None" if hit == "-1" else f"Some({hit})"
                tests += f"""
    assert {call} == Option<i32>.{expected}
    assert state.meta.pending == {pending} && state.meta.key_method.field0.calls == {calls}
    assert state.meta.used.0.len() == {length} && state.meta.used.1.k0 == 5 && state.meta.used.1.k1 == 8
"""
                if sep:
                    remaining = json.loads(rest)
                    tests += f"    assert state.iter.len() == {len(remaining)}\n"
                    for j, value in enumerate(remaining):
                        tests += f"    assert state.iter[{j}] == {value}\n"
                for k, flag in zip(bits[::2], bits[1::2]):
                    tests += f"    assert (try state.meta.used.0.get({k})).ok() == Option<bool>.Some({flag})\n"
            native(self, out, tests + "}\n", 15)

    def test_composed_reductions(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "lib.rs"
            src.write_text(REDUCTIONS)
            main = root / "main.rs"
            main.write_text(REDUCTIONS + REDUCTION_ORACLE)
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", main], cwd=root, check=True)
            classes, distinct, expected = subprocess.check_output([root / "main"], text=True).splitlines()
            count, by, last, first, left, remaining = expected.split()
            out = root / "port"
            report = translate(src, out)
            todo = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("finish", "finish_by", "tally", "mapped", "distinct", "distinct_direct",
                         "pick", "pick_by", "pick_direct", "pick_by_direct", "transform", "by_class"):
                self.assertIsNone(todo[name], name)
            for name in ("bad_builder", "bad_stream", "extra", "wrong_order", "parity",
                         "custom_builder", "other_stream", "custom_key", "wrong_variant",
                         "forgotten_insert", "repeated", "occupied", "distinct_custom",
                         "distinct_builder", "distinct_override", "alternative", "repeated_insert",
                         "changed_key", "wrong_dispatch", "repeated_key"):
                self.assertTrue(todo[name], name)
            instances = {
                f["rust"]: f["name"] for f in report["instances"] if f["todo"] is None
            }
            tests = """
fn mod_three(x: i32) -> i32 { x % 3 }
@derive(Copy)
pub struct Modulo {}
impl BaFnMutR<i32, i32> for Modulo {
    fn invoke(mut this: Self, arg0: i32) -> i32 { mod_three(arg0) }
}
"""
            for index, (plain, projected, callback) in enumerate([
                ("tally<i32>", "mapped<i32, i32, Modulo>", "Modulo {}"),
                (instances["tally"], instances["mapped"], "mod_three"),
                ("finish", "finish_by", "mod_three"),
            ]):
                witness = "Modulo" if index == 0 else "fn(i32) -> i32"
                back, front = [
                    ("pick<i32>", "pick_by<i32, i32, Modulo>"),
                    (instances["pick"], instances["pick_by"]),
                    ("pick_direct", "pick_by_direct"),
                ][index]
                setup = f"""
    let a: Map<i32, ()> = Map.new()
    let b: Map<i32, ()> = Map.new()
    a.insert(1, ())
    b.insert(1, ())
    let batch = Batch<Vec<i32>, Ext_std__hash__RandomState, i32> {{
        cursor: [4, 5, 1, 4, 6], history: (move a, Ext_std__hash__RandomState {{ k0: 1, k1: 2 }})
    }}
    let rows = Rows<{witness}, i32, Ext_std__hash__RandomState, Vec<i32>> {{
        projection: {callback}, cache: (move b, Ext_std__hash__RandomState {{ k0: 3, k1: 4 }}),
        rest: [4, 5, 1, 4, 6]
    }}
"""
                tests += f"""
test "remaining entries {index}" {{
{setup}
    assert {plain}(move batch) == {count}
    assert {projected}(move rows) == {by}
}}
test "prepopulated from both ends {index}" {{
{setup}
    assert {back}(mut batch) == Option<i32>.Some({last})
    assert {front}(mut rows) == Option<i32>.Some({first})
    assert {plain}(move batch) == {left}
    assert {projected}(move rows) == {remaining}
}}
"""
            for method in ("distinct<i32>", instances["distinct"], "distinct_direct"):
                tests += f"""
test "first duplicate {method}" {{
    let it: Vec<i32> = [5, 2, 5, -1, 7]
    {distinct_step(method, distinct)}
}}
"""
            length, first, second = classes.split()
            for method in ("transform<u32, i32>", instances["transform"], "by_class"):
                tests += f"""
test "mapped count {method}" {{
    let it: Vec<i32> = [4, -1, 0, 5, -7]
    let counts = {method}(move it, key_class, Ext_std__hash__RandomState {{ k0: 1, k1: 2 }})
    assert counts.len() == {length}
    assert (try counts.get(1u32)).ok().unwrap_or(0) == {first}
    assert (try counts.get(2u32)).ok().unwrap_or(0) == {second}
}}
"""
            native(self, out, tests, 12)

    def test_storage_and_observation_only(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "lib.rs"
            src.write_text(SOURCE)
            main = root / "main.rs"
            main.write_text(SOURCE + ORACLE)
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", main], cwd=root, check=True)
            tag, seed, trace, size = subprocess.check_output([root / "main"], text=True).split()
            out = root / "port"
            report = translate(src, out)
            todo = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("assemble", "inspect", "custom", "show", "ordered", "direct", "effect",
                         "flags", "init"):
                self.assertIsNone(todo[name], name)
            for name in ("change", "insert", "entry", "leak", "replace", "rebuild", "lookup",
                         "alias", "from_default", "fake", "inherited", "concrete_insert", "closure",
                         "modify", "detach", "transfer"):
                self.assertTrue(todo[name], name)
            tests = ""
            for index, call in enumerate([
                "assemble<u32, i32, Seed>(touch(mut n, 1), Seed { field0: touch(mut n, 2) })",
                "assemble__u32_i32_Seed(touch(mut n, 1), Seed { field0: touch(mut n, 2) })",
                "ordered(mut n)", "direct(mut n)",
            ]):
                tests += f"""
test "builder order {index}" {{
    let n: u32 = 0
    let s = {call}
    assert n == {trace}
    assert s.tag == {tag}
    assert s.cache.1.field0 == {seed}
    assert inspect<u32, i32, Seed>(s) == (0u64, true)
    assert inspect__u32_i32_Seed(s) == (0u64, true)
    assert show(s) == (0u64, true)
}}
"""
            tests += f"""
test "receiver and cardinality" {{
    let n: u32 = 0
    assert effect(mut n)
    assert n == {trace}
    let untouched = assemble<u32, Parity, Seed>(0, Seed {{ field0: 42 }})
    assert custom(untouched) == (0u64, true)
    assert inspect<u32, Parity, Seed>(untouched) == (0u64, true)
    let s = assemble<u32, i32, Seed>(0, Seed {{ field0: 0 }})
    s.cache.0.insert(1, ())
    s.cache.0.insert(1, ())
    s.cache.0.insert(0, ())
    assert inspect<u32, i32, Seed>(s) == ({size}u64, false)
    assert inspect__u32_i32_Seed(s) == ({size}u64, false)
}}
"""
            for index, call in enumerate([
                "flags<Parity, Seed>(touch(mut n, 1), Seed { field0: touch(mut n, 2) })",
                "flags__i32_Seed(touch(mut n, 1), Seed { field0: touch(mut n, 2) })",
                "init(mut n)",
            ]):
                tests += f"""
test "nested flags and builder {index}" {{
    let n: u32 = 0
    let s = {call}
    assert n == {trace} && s.inner.tag == {tag}
    assert s.inner.table.0.is_empty() && s.inner.table.1.field0 == {seed}
}}
"""
            native(self, out, tests, 8)

    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
    def test_real_constructors_and_size_hints(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="table_oracle"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nitertools={{path="{ITERTOOLS.resolve().as_posix()}"}}\n'
            )
            (root / "src/main.rs").write_text(ITER_ORACLE)
            rows = subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=root, text=True,
            ).splitlines()
            order, calls = rows.pop(0).split()
            self.assertEqual(calls, "0")
            counts, rows = rows[:8], rows[8:]
            distinct, rows = rows[:24], rows[24:]
            searches, rows = rows[:28], rows[28:]
            self.assertEqual(len(rows), 30)
            out = root / "port"
            report = translate(ITERTOOLS / "Cargo.toml", out)
            todo = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("unique_with_hasher", "unique_by_with_hasher", "all_unique_with_hasher",
                         "unique_with_hasher_2", "unique_by_with_hasher_2", "counts_by_with_hasher",
                         "duplicates_with_hasher", "duplicates_by_with_hasher",
                         "duplicates_with_hasher_2", "duplicates_by_with_hasher_2",
                         "duplicates_impl__private__DuplicatesBy_I__Key__F__S__new",
                         "unique_impl__UniqueBy_I__V__F__S__size_hint",
                         "unique_impl__Unique_I__S__size_hint"):
                self.assertIsNone(todo[name], name)
            for owner in ("UniqueBy_I__V__F__S", "Unique_I__S"):
                self.assertIsNone(todo[f"unique_impl__{owner}__count"])
                for method in ("next", "next_back"):
                    self.assertIsNone(todo[f"unique_impl__{owner}__{method}"])
            fixtures = (ROOT / "benchmarks/iterator_tests.append.blood").read_text()
            tests = fixtures.split('test "', 1)[0]
            tests += f"""
@derive(Copy)
pub struct ChangingKey {{ at: i32, order: i64 }}
impl BaFnMutR<i32, i32> for ChangingKey {{
    fn invoke(mut this: Self, arg0: i32) -> i32 {{
        this.at = this.at + 1
        this.order = this.order * 10 + arg0.to_i64()
        arg0 - this.at
    }}
}}
fn mark_step(mut trace: u32, step: u32) -> u32 {{
    trace = trace * 10 + step
    trace
}}
test "iterator, key function and builder expressions run once in order" {{
    let trace: u32 = 0
    let state = unique_by_with_hasher_2<i32, ScalarProbe, i32, u32, u32>(
        ScalarProbe {{ v0: 0, v1: 0, v2: 0, v3: mark_step(mut trace, 1).to_i32(), at: 3 }},
        mark_step(mut trace, 2), mark_step(mut trace, 3))
    assert trace == {order}
    assert state.iter.v3 == 1 && state.f == 12 && state.used.1 == trace
    assert unique_impl__UniqueBy_I__V__F__S__size_hint<i32, ScalarProbe, i32, u32, u32>(state) == (1u64, Option<u64>.Some(1u64))
}}
"""
            for i in range(0, len(rows), 3):
                exact, start, _, low, high = rows[i].split()
                _, _, _, after_low, after_high = rows[i + 1].split()
                count, by_count, changing, dup_low, dup_high, projections = rows[i + 2].split()
                probe = "ScalarProbe" if exact == "true" else "InexactProbe"
                cursor = f"{probe} {{ v0: 5, v1: 5, v2: 7, v3: 8, at: {start} }}"
                tail = [5, 5, 7, 8][int(start):]
                first = f"Some({tail[0]})" if tail else "None"
                tests += f"""
test "remaining count {i}" {{
{cursor_setup(tail)}
    assert unique_impl__Unique_I__S__next<i32>(mut p) == Option<i32>.{first}
    assert unique_impl__UniqueBy_I__V__F__S__next<i32, i32, ChangingKey>(mut b) == Option<i32>.{first}
    assert unique_impl__Unique_I__S__count<i32>(move p) == {count}
    assert unique_impl__UniqueBy_I__V__F__S__count<i32, i32, ChangingKey>(move b) == {changing}
}}
"""
                for suffix in ("", "_2"):
                    by_types = f"{probe}, i32, u32, u32"
                    if suffix:
                        by_types = "i32, " + by_types
                    plain_hint = f"unique_impl__Unique_I__S__size_hint<i32, {probe}, u32>(p)"
                    by_hint = f"unique_impl__UniqueBy_I__V__F__S__size_hint<i32, {probe}, i32, u32, u32>(b)"
                    dup_types = f"{probe}, i32, ChangingKey, u32"
                    if suffix:
                        dup_types = "i32, " + dup_types
                    tests += f"""
test "lazy duplicates {i} via constructor{suffix}" {{
    let plain = duplicates_with_hasher{suffix}<i32, {probe}, u32>({cursor}, 13)
    let by = duplicates_by_with_hasher{suffix}<{dup_types}>(
        {cursor}, ChangingKey {{ at: 0, order: 0 }}, 31)
    assert plain.iter.at == {start} && by.iter.at == {start}
    assert plain.meta.used.0.is_empty() && by.meta.used.0.is_empty()
    assert plain.meta.used.1 == 13 && by.meta.used.1 == 31
    assert plain.meta.pending == 0 && by.meta.pending == 0
    assert by.meta.key_method.field0.at == {projections} && by.meta.key_method.field0.order == 0
    // The read-only host view carries the Copy callback state inside ByFn.
    let view = DuplicatesByView<{probe}, ChangingKey> {{
        iter: by.iter,
        meta: MetaView<ChangingKey> {{ pending: by.meta.pending, key_method: by.meta.key_method.field0 }}
    }}
    assert duplicates_impl__private__DuplicatesBy_I__Key__F__S__size_hint<
        i32, {probe}, i32, ChangingKey, u32>(view) == {hint(dup_low, dup_high)}
}}
test "state {i} via constructor{suffix}" {{
    let p = unique_with_hasher{suffix}<i32, {probe}, u32>({cursor}, 13)
    let b = unique_by_with_hasher{suffix}<{by_types}>({cursor}, 23, 31)
    assert p.iter.used.1 == 13 && b.used.1 == 31 && b.f == 23
    assert p.iter.iter.at == {start} && b.iter.at == {start}
    assert p.iter.used.0.is_empty() && b.used.0.is_empty()
    assert {plain_hint} == {hint(low, high)}
    assert {by_hint} == {hint(low, high)}
"""
                    # Recreate the state after the first Rust step. Only cardinality
                    # and the existing primitive-key fold are observable here.
                    if tail:
                        tests += f"""
    p.iter.iter.at = {int(start) + 1}
    b.iter.at = {int(start) + 1}
    p.iter.used.0.insert({tail[0]}, ())
    b.used.0.insert({tail[0] % 2}, ())
"""
                    tests += f"""
    assert {plain_hint} == {hint(after_low, after_high)}
    assert {by_hint} == {hint(after_low, after_high)}
    assert count_new_keys<i32>(move p.iter.used.0, {tail[1:]}) == {count}
    assert count_new_keys<i32>(move b.used.0, {[v % 2 for v in tail[1:]]}) == {by_count}
}}
"""
            for index, data in enumerate([[], [2], [5] * 4, [1, 2, 2, 1, 4, 3, 3, 2, 1]]):
                tests += f'test "mixed directions {index}" {{\n' + cursor_setup(data)
                for row in searches[index * 7:index * 7 + 7]:
                    back, plain, by, calls, order, left, remaining = row.split()
                    method = "next_back" if back == "true" else "next"
                    a = "None" if plain == "-1" else f"Some({plain})"
                    b = "None" if by == "-1" else f"Some({by})"
                    tests += f"""
    assert unique_impl__Unique_I__S__{method}<i32>(mut p) == Option<i32>.{a}
    assert unique_impl__UniqueBy_I__V__F__S__{method}<i32, i32, ChangingKey>(mut b) == Option<i32>.{b}
    assert b.f.at == {calls} && b.f.order == {order}i64
    assert p.iter.iter.len() == {left} && b.iter.len() == {remaining}
    assert p.iter.used.1.k0 == 1 && b.used.1.k1 == 4
"""
                tests += "}\n"
            for start in range(0, len(distinct), 4):
                tests += f'test "all remaining {start}" {{\n    let it: Vec<i32> = {distinct[start]}\n'
                for row in distinct[start + 1:start + 4]:
                    tests += distinct_step("all_unique_with_hasher<i32>", row)
                tests += "}\n"
            for i in range(0, len(counts), 2):
                trace, calls, length, *totals = counts[i + 1].split()
                tests += f"""
test "stateful mapping {i}" {{
    let input: Vec<i32> = {counts[i]}
    let trace = 0i32
    let calls = 0i32
    let counts = counts_by_with_hasher<i32, i32>(move input, {{ (value: i32) -> i32 => {{
        trace = trace * 10 + value
        calls = calls + 1
        (value + calls) % 3
    }} }}, Ext_std__hash__RandomState {{ k0: 1, k1: 2 }})
    assert trace == {trace} && calls == {calls}
    assert counts.len() == {length}
"""
                for key, total in enumerate(totals):
                    tests += f"    assert (try counts.get({key}i32)).ok().unwrap_or(0) == {total}\n"
                tests += "}\n"
            native(self, out, tests, 65)
