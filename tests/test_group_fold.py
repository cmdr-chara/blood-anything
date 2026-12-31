"""Owned grouping with stateful calls, conditional deletion and panic."""

import ast
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

from test_key_table import ITERTOOLS, native, translate

SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

SOURCE = """
use std::{collections::HashMap, hash::{Hash, BuildHasher, RandomState}};

pub struct Batch<I, S> { data: I, seed: S }
impl<I, S, K, V> Batch<I, S>
where I: Iterator<Item=(K, V)>, S: BuildHasher, K: Hash + Eq {
    pub fn accumulate<F, R>(self, mut f: F) -> HashMap<K, R, S>
    where F: FnMut(Option<R>, &K, V) -> Option<R> {
        let mut m = HashMap::with_hasher(self.seed);
        self.data.for_each(|(k, v)| {
            let old = m.remove(&k);
            if let Some(x) = f(old, &k, v) {
                m.insert(k, x);
            }
        });
        m
    }
    pub fn combine<F>(self, mut f: F) -> HashMap<K, V, S>
    where F: FnMut(V, &K, V) -> V {
        self.accumulate(|a,k,v| {
            Some(match a { Some(x) => f(x,k,v), None => v })
        })
    }
    pub fn alias<F>(self, f: F) -> HashMap<K, V, S>
    where F: FnMut(V, &K, V) -> V {
        self.combine(f)
    }
    pub fn seeded<F, R: Clone>(self, seed: R, f: F) -> HashMap<K, R, S>
    where F: FnMut(R, &K, V) -> R {
        self.initialize(|_, _| seed.clone(), f)
    }
    pub fn larger<F>(self, mut cmp: F) -> HashMap<K, V, S>
    where F: FnMut(&K, &V, &V) -> std::cmp::Ordering {
        self.combine(|a, k, v| match cmp(k, &a, &v) {
            std::cmp::Ordering::Less | std::cmp::Ordering::Equal => v,
            std::cmp::Ordering::Greater => a,
        })
    }
    pub fn smaller<F>(self, mut cmp: F) -> HashMap<K, V, S>
    where F: FnMut(&K, &V, &V) -> std::cmp::Ordering {
        self.combine(|a, k, v| match cmp(k, &a, &v) {
            std::cmp::Ordering::Less | std::cmp::Ordering::Equal => a,
            std::cmp::Ordering::Greater => v,
        })
    }
    pub fn initialize<J, F, R>(self, mut init: J, mut op: F) -> HashMap<K, R, S>
    where J: FnMut(&K, &V) -> R, F: FnMut(R, &K, V) -> R {
        self.accumulate(|a,k,v| {
            let x = a.unwrap_or_else(|| init(k,&v));
            Some(op(x,k,v))
        })
    }
    pub fn twice<F>(self, mut f: F) -> HashMap<K, V, S>
    where F: FnMut(V, &K, V) -> V, V: Copy {
        self.accumulate(|a,k,v| {
            Some(match a { Some(x) => { f(x,k,v); f(x,k,v) }, None => v })
        })
    }
}
type Input = Batch<std::vec::IntoIter<(i32,i32)>, RandomState>;
type Update = fn(Option<i32>, &i32, i32) -> Option<i32>;
type Merge = fn(i32, &i32, i32) -> i32;
type Answer = Result<i32,i32>;
pub fn direct(b: Input, f: Update) -> HashMap<i32,i32> { b.accumulate(f) }
pub fn error(b: Input, f: fn(Option<Answer>, &i32, i32) -> Option<Answer>) -> HashMap<i32,Answer> { b.accumulate(f) }
pub fn combine_call(b: Input, f: Merge) -> HashMap<i32,i32> { b.combine(f) }
pub fn alias_call(b: Input, f: Merge) -> HashMap<i32,i32> { b.alias(f) }
pub fn init_call(b: Input, i: fn(&i32,&i32) -> i32, f: Merge) -> HashMap<i32,i32> { b.initialize(i,f) }
type Compare = fn(&i32,&i32,&i32) -> std::cmp::Ordering;
pub fn large_call(b: Input, f: Compare) -> HashMap<i32,i32> { b.larger(f) }
pub fn small_call(b: Input, f: Compare) -> HashMap<i32,i32> { b.smaller(f) }
pub fn seed_call(b: Input, init: i32, f: Merge) -> HashMap<i32,i32> { b.seeded(init,f) }
#[derive(Copy)]
pub struct Loud(pub i32);
impl Clone for Loud {
    fn clone(&self) -> Self { panic!("clone") }
}
pub fn noisy(b: Input, init: Loud, f: fn(Loud,&i32,i32)->Loud) -> HashMap<i32,Loud> {
    b.seeded(init,f)
}
pub fn captured(b: Input, mut n: i32) -> HashMap<i32,i32> {
    b.accumulate(|a,k,v| { n += 1; update(a,k,v).map(|x| x+n) })
}
pub fn unknown<F: FnMut(Option<i32>, &i32, i32) -> Option<i32>>(b: Input, f: F) -> HashMap<i32,i32> {
    b.accumulate(f)
}
pub fn update(a: Option<i32>, k: &i32, v: i32) -> Option<i32> {
    if v == 0 { None } else { Some(a.unwrap_or(0) + *k + v) }
}
pub fn add(a: i32, k: &i32, v: i32) -> i32 { a + *k + v }
pub fn start(k: &i32, v: &i32) -> i32 { *k + *v }
pub fn other_iter(b: Batch<std::iter::Rev<std::vec::IntoIter<(i32,i32)>>,RandomState>, f: Update)
    -> HashMap<i32,i32> { b.accumulate(f) }
pub fn other_builder(b: Batch<std::vec::IntoIter<(i32,i32)>, std::hash::BuildHasherDefault<std::hash::DefaultHasher>>, f: Update)
    -> HashMap<i32,i32,std::hash::BuildHasherDefault<std::hash::DefaultHasher>> { b.accumulate(f) }
pub struct Guard;
impl Drop for Guard { fn drop(&mut self) { panic!("guard"); } }
pub fn guarded(b: Batch<std::vec::IntoIter<(i32,Guard)>,RandomState>, f: fn(Option<i32>,&i32,Guard)->Option<i32>)
    -> HashMap<i32,i32> { b.accumulate(f) }
#[derive(Copy,Clone,Eq)]
pub struct Key(i32);
impl PartialEq for Key { fn eq(&self, other: &Self) -> bool { self.0%2 == other.0%2 } }
impl Hash for Key { fn hash<H: std::hash::Hasher>(&self,h:&mut H) { (self.0%2).hash(h) } }
pub fn other_key(b: Batch<std::vec::IntoIter<(Key,i32)>,RandomState>, f: fn(Option<i32>,&Key,i32)->Option<i32>)
    -> HashMap<Key,i32> { b.accumulate(f) }
"""

ORACLE = """
fn main() {
    let input = || Batch {
        data: vec![(1,3),(2,4),(1,0),(2,-5),(1,6),(3,0),(2,1)].into_iter(),
        seed: RandomState::new(),
    };
    let report = |map: HashMap<i32,i32>| {
        println!("    assert m.len() == {}",map.len());
        for k in 1..=3 {
            if let Some(x) = map.get(&k) {
                println!("    assert (try m.get({k}i32)).ok().unwrap_or(-999) == {x}i32");
            }
        }
        println!("}}");
    };
    report(direct(input(),update));
    report(combine_call(input(),add));
    report(alias_call(input(),add));
    report(init_call(input(),start,add));
    let compare: Compare = |_,a,b| (a%3).cmp(&(b%3));
    report(large_call(input(),compare));
    report(small_call(input(),compare));
    report(seed_call(input(),10,add));
    report(captured(input(),0));
    let mut n = 0;
    report(input().combine(|a,k,v| { n+=1; add(a,k,v)+n }));
    let mut n = 0;
    report(input().alias(|a,k,v| { n+=1; add(a,k,v)+n }));
    let (mut i,mut n) = (0,0);
    report(input().initialize(|k,v| {i+=1; start(k,v)+i},|a,k,v| {n+=1; add(a,k,v)+n}));
    let mut n = 0;
    report(input().larger(|k,a,b| { n+=1; if n==2 { compare(k,b,a) } else { compare(k,a,b) } }));
    let mut n = 0;
    report(input().smaller(|k,a,b| { n+=1; if n==2 { compare(k,b,a) } else { compare(k,a,b) } }));
    let mut n = 0;
    report(input().seeded(10,|a,k,v| {n+=1; add(a,k,v)+n}));
    assert!(std::panic::catch_unwind(|| noisy(input(), Loud(1), |x,_,_| x)).is_err());
    let answers = error(input(), |a,k,v| match v {
        0 => None,
        v if v < 0 => Some(Err(v)),
        _ => Some(a.unwrap_or(Ok(0)).map(|x|x+k+v)),
    });
    assert_eq!(answers, HashMap::from([(1, Ok(7)), (2, Err(-5))]));
    let mut trace = vec![];
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        input().accumulate(|a,k,v| {
            trace.push((a,*k,v));
            assert!(!(a==Some(4) && *k==1 && v==0));
            Some(a.unwrap_or(0)+k+v)
        })
    })).is_err());
    assert_eq!(trace, [(None,1,3),(None,2,4),(Some(4),1,0)]);
}
"""

WITNESSES = """
pub fn compareMod(key: i32, a: i32, b: i32) -> Ext_std__cmp__Ordering {
    if a % 3 < b % 3 { .Less } else if a % 3 > b % 3 { .Greater } else { .Equal }
}
@derive(Copy)
pub struct Comparator { n: i32 }
impl BaGroupCompare<i32, i32> for Comparator {
    fn compare(mut operation: Self, key: i32, left: i32, right: i32) -> Ext_std__cmp__Ordering {
        operation.n = operation.n + 1
        if operation.n == 2 { compareMod(key, right, left) } else { compareMod(key, left, right) }
    }
}
@derive(Copy)
pub struct Counter { n: i32 }

impl BaGroupOp<Option<i32>, i32, i32> for Counter {
    fn apply(mut operation: Self, acc: Option<i32>, key: i32, value: i32) -> Option<i32> {
        operation.n = operation.n + 1
        if value == 0 { .None } else { .Some(acc.unwrap_or(0) + key + value + operation.n) }
    }
}
@derive(Copy)
pub struct Adder { n: i32 }
impl BaGroupOp<i32, i32, i32> for Adder {
    fn apply(mut operation: Self, acc: i32, key: i32, value: i32) -> i32 {
        operation.n = operation.n + 1
        acc + key + value + operation.n
    }
}
impl BaGroupInit<i32, i32, i32> for Counter {
    fn start(mut init: Self, key: i32, value: i32) -> i32 {
        init.n = init.n + 1
        key + value + init.n
    }
}
pub fn checkedUpdate(a: Option<std.Result<i32,i32>>, k: i32, v: i32) -> Option<std.Result<i32,i32>> {
    if v == 0 { .None }
    else if v < 0 { .Some(.Err(v)) }
    else {
        let previous = a.unwrap_or(.Ok(0))
        match previous {
            .Ok(x) => .Some(.Ok(x + k + v)),
            .Err(e) => .Some(.Err(e))
        }
    }
}
pub fn stopHere(a: Option<i32>, k: i32, v: i32) -> Option<i32> {
    assert !(a.unwrap_or(0) == 4 && k == 1 && v == 0)
    .Some(a.unwrap_or(0) + k + v)
}
@derive(Copy)
pub struct Fallible { n: i32 }
impl BaGroupOp<Option<std.Result<i32,i32>>,i32,i32> for Fallible {
    fn apply(mut operation: Self, acc: Option<std.Result<i32,i32>>, key: i32, value: i32) -> Option<std.Result<i32,i32>> {
        checkedUpdate(acc, key, value)
    }
}
@derive(Copy)
pub struct Stopper { n: i32 }
impl BaGroupOp<Option<i32>,i32,i32> for Stopper {
    fn apply(mut operation: Self, acc: Option<i32>, key: i32, value: i32) -> Option<i32> {
        operation.n = operation.n + 1
        if operation.n == 3 { stopHere(acc, key, value) } else { .Some(acc.unwrap_or(0)+key+value) }
    }
}
"""

BATCH = """
    let xs: Vec<(i32,i32)> = [(1,3),(2,4),(1,0),(2,-5),(1,6),(3,0),(2,1)]
    let b = Batch<Vec<(i32,i32)>, Ext_std__hash__RandomState> {
        data: move xs, seed: Ext_std__hash__RandomState { k0: 7, k1: 8 }
    }
"""

ANSWERS = """
    assert m.len() == 2
    let a = (try m.get(1i32)).ok().unwrap_or(.Err(0))
    let b2 = (try m.get(2i32)).ok().unwrap_or(.Ok(0))
    assert a.ok().unwrap_or(0) == 7
    assert b2.err().unwrap_or(0) == -5
}
"""


@unittest.skipUnless(shutil.which("blood"), "requires Blood")
class GroupFoldTest(unittest.TestCase):
    def test_collect_dispatch(self):
        method = """
    pub fn buckets<C: Default + Extend<V>>(self) -> HashMap<K, C, S> {
        let mut out = HashMap::with_hasher(self.seed);
        self.data.for_each(|(k, v)| {
            out.entry(k).or_insert_with(C::default).extend(Some(v));
        });
        out
    }
"""
        methods = method
        for name, before, after in [
            ("eager", "or_insert_with(C::default)", "or_insert(C::default())"),
            ("noisy", "C::default)", '|| { println!("init"); C::default() })'),
            ("empty", "Some(v)", "{ drop(v); None::<V> }"),
            ("redirect", "Some(v)", '{ println!("item"); Some(v) }'),
        ]:
            methods += method.replace("buckets", name).replace(before, after)
        source = SOURCE.replace("    pub fn twice", methods + "    pub fn twice") + """
pub fn lists(b: Input) -> HashMap<i32,Vec<i32>> { b.buckets() }
pub fn sets(b: Input) -> HashMap<i32,std::collections::HashSet<i32>> { b.buckets() }
pub fn custom_key(b: Batch<std::vec::IntoIter<(Key,i32)>,RandomState>) -> HashMap<Key,Vec<i32>> {
    b.buckets()
}
pub fn custom_seed(b: Batch<std::vec::IntoIter<(i32,i32)>,std::hash::BuildHasherDefault<std::hash::DefaultHasher>>)
    -> HashMap<i32,Vec<i32>,std::hash::BuildHasherDefault<std::hash::DefaultHasher>> { b.buckets() }
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "lib.rs"
            src.write_text(source)
            out = root / "port"
            report = translate(src, out)
            todo = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("eager", "noisy", "empty", "redirect"):
                self.assertTrue(todo[f"Batch_I__S__{name}"], name)
            for name in ("sets", "custom_key", "custom_seed"):
                self.assertTrue(todo[name], name)
            self.assertIsNone(todo["lists"])
            instances = [f["name"] for f in report["instances"] if not f["todo"]
                         and f["name"].startswith("Batch_I__S__buckets__")]
            self.assertEqual(len(instances), 1)
            src.write_text(source + """
fn main() {
    let m = lists(Batch {
        data: vec![(1,3),(2,4),(1,0),(2,-5),(1,6),(3,0),(2,1)].into_iter(),
        seed: RandomState::new(),
    });
    println!("{m:?}");
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2021", src, "-o", binary], check=True)
            groups = ast.literal_eval(subprocess.check_output([binary], text=True))
            tests = ""
            for fun in ["lists", *instances]:
                tests += f'test "vectors {fun}" {{\n{BATCH}\n    let m = {fun}(move b)\n'
                tests += self.check_groups(groups)
            native(self, out, tests, 2)

    @staticmethod
    def check_groups(groups):
        checks = f"    assert m.len() == {len(groups)}\n"
        for i, (key, values) in enumerate(groups.items()):
            checks += f"    let g{i} = m.remove({key}i32).unwrap_or([])\n"
            checks += f"    assert g{i}.len() == {len(values)}\n"
            for j, value in enumerate(values):
                checks += f"    assert g{i}[{j}] == {value}\n"
        return checks + "}\n"

    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
    def test_real_collect(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="group_list"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nitertools={{path="{ITERTOOLS.resolve().as_posix()}"}}\n'
            )
            (root / "src/main.rs").write_text("""
use itertools::Itertools;
struct Trace(Vec<i32>);
impl Default for Trace {
    fn default() -> Self { Trace(vec![17]) }
}
impl Extend<i32> for Trace {
    fn extend<I: IntoIterator<Item=i32>>(&mut self, items: I) {
        self.0.push(31);
        self.0.extend(items);
    }
}
fn main() {
    for data in [vec![], vec![(3,-1)], vec![(2,1),(2,2),(2,3)],
                 vec![(-1,3),(2,4),(-1,0),(2,-5),(0,2),(-1,6),(3,0),(2,1)]] {
        let mut stream = data.into_iter();
        loop {
            let m = stream.clone().into_grouping_map().collect::<Trace>();
            let groups: std::collections::HashMap<_,_> = m.into_iter().map(|(k,v)| (k,v.0)).collect();
            println!("{:?}|{groups:?}", stream.as_slice());
            if stream.next().is_none() { break; }
        }
    }
}
""")
            rows = subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=root, text=True,
            ).splitlines()
            self.assertEqual(len(rows), 16)
            out = root / "port"
            report = translate(ITERTOOLS / "Cargo.toml", out)
            name = "grouping_map__GroupingMap_I__S__collect"
            self.assertIsNone({f["name"]: f["todo"] for f in report["functions"]}[name])
            tests = """
impl BaGroupCollect<i32> for Vec<i32> {
    fn start() -> Self { [17] }
    fn append(mut group: Self, value: i32) {
        group.push(31)
        group.push(value)
    }
}
"""
            for i, row in enumerate(rows):
                pairs, expected = row.split("|")
                tests += f"""
test "collect groups {i}" {{
    let batch = GroupingMap<Vec<(i32, i32)>, Ext_std__hash__RandomState> {{
        iter: {pairs}, hash_builder: Ext_std__hash__RandomState {{ k0: 7, k1: 8 }}
    }}
    let m = {name}<i32, i32, Vec<i32>>(move batch)
"""
                tests += self.check_groups(ast.literal_eval(expected))
            native(self, out, tests, 16)

    def binary_source(self):
        methods = """
    pub fn joined(self) -> HashMap<K, V, S> where V: std::ops::Add<Output=V> {
        self.combine(|a, _, v| a + v)
    }
    pub fn multiplied(self) -> HashMap<K, V, S> where V: std::ops::Mul<Output=V> {
        self.combine(|a, _, v| a * v)
    }
    pub fn biggest<F: FnMut(&K,&V)->T, T: Ord>(self, mut project: F) -> HashMap<K,V,S> {
        self.larger(|k, a, b| project(k, a).cmp(&project(k, b)))
    }
    pub fn littlest<F: FnMut(&K,&V)->T, T: Ord>(self, mut project: F) -> HashMap<K,V,S> {
        self.smaller(|k, a, b| project(k, a).cmp(&project(k, b)))
    }
    pub fn invert<F: FnMut(&K,&V)->T, T: Ord>(self, mut project: F) -> HashMap<K,V,S> {
        self.smaller(|k, a, b| project(k, b).cmp(&project(k, a)))
    }
    pub fn extra<F: FnMut(&K,&V)->T, T: Ord>(self, mut project: F) -> HashMap<K,V,S> {
        self.larger(|k, a, b| { project(k,a); project(k, a).cmp(&project(k, b)) })
    }
    pub fn greatest(self) -> HashMap<K,V,S> where V: Ord {
        self.larger(|_, a, b| V::cmp(a, b))
    }
    pub fn least(self) -> HashMap<K,V,S> where V: Ord {
        self.smaller(|_, a, b| V::cmp(a, b))
    }
    pub fn reversed(self) -> HashMap<K,V,S> where V: Ord {
        self.larger(|_, a, b| V::cmp(b, a))
    }
    pub fn shadow(self) -> HashMap<K,V,S> where V: Fake {
        self.smaller(|_, a, b| V::cmp(a, b))
    }
    pub fn switched(self) -> HashMap<K, V, S> where V: std::ops::Add<Output=V> {
        self.combine(|a, _, v| v + a)
    }
    pub fn effect(self) -> HashMap<K, V, S> where V: std::ops::Mul<Output=V> {
        self.combine(|a, _, v| { println!("mul"); a * v })
    }
"""
        source = SOURCE.replace("    pub fn twice", methods + "    pub fn twice") + """
pub trait Fake { fn cmp(a: &Self, b: &Self) -> std::cmp::Ordering; }
type Project = fn(&i32,&i32) -> i32;
pub fn score(k:&i32, v:&i32) -> i32 { (*k + *v) * -1 }
pub fn ranked(b: Input, f: Project) -> HashMap<i32,i32> { b.biggest(f) }
pub fn reverse_ranked(b: Input, f: Project) -> HashMap<i32,i32> { b.littlest(f) }
pub fn captured_rank(b: Input, mut n: i32) -> HashMap<i32,i32> {
    b.biggest(|_, v| { n += 1; *v + n })
}
pub fn record_rank(b: Input, f: fn(&i32,&i32)->Score) -> HashMap<i32,i32> { b.biggest(f) }
pub fn top(b: Input) -> HashMap<i32,i32> { b.greatest() }
pub fn bottom(b: Input) -> HashMap<i32,i32> { b.least() }
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Score(i32);
pub fn record(b: Batch<std::vec::IntoIter<(i32,Score)>,RandomState>) -> HashMap<i32,Score> {
    b.least()
}
pub fn plus(b: Input) -> HashMap<i32,i32> { b.joined() }
pub fn times(b: Input) -> HashMap<i32,i32> { b.multiplied() }
impl std::ops::Add for Loud {
    type Output = Self;
    fn add(self, _: Self) -> Self { panic!("observable") }
}
pub fn overloaded(b: Batch<std::vec::IntoIter<(i32,Loud)>,RandomState>) -> HashMap<i32,Loud> {
    b.joined()
}
pub fn backwards(b: Batch<std::iter::Rev<std::vec::IntoIter<(i32,i32)>>,RandomState>) -> HashMap<i32,i32> {
    b.multiplied()
}
pub fn rebuilt(b: Batch<std::vec::IntoIter<(i32,i32)>,std::hash::BuildHasherDefault<std::hash::DefaultHasher>>)
    -> HashMap<i32,i32,std::hash::BuildHasherDefault<std::hash::DefaultHasher>> { b.joined() }
"""
        return source

    def test_binary_wrapping(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            manifest = crate / "Cargo.toml"
            manifest.write_text(
                '[package]\nname="groups"\nversion="0.1.0"\nedition="2021"\n'
                '[profile.dev]\noverflow-checks=false\n'
            )
            source = self.binary_source()
            (crate / "src/lib.rs").write_text(source)
            oracle = root / "oracle.rs"
            oracle.write_text(source + """
fn main() {
    for operation in [plus, times] {
        let m = operation(Batch {
            data: vec![(1, i32::MAX), (1, 2)].into_iter(),
            seed: RandomState::new(),
        });
        println!("{}", m[&1]);
    }
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2021", "-C", "overflow-checks=off",
                            oracle, "-o", binary], check=True)
            expected = subprocess.check_output([binary], text=True).splitlines()
            out = root / "port"
            translate(manifest, out)
            tests = ""
            for operation, value in zip(("plus", "times"), expected, strict=True):
                tests += f'''
test "wrapping {operation}" {{
    let xs: Vec<(i32,i32)> = [(1,2147483647),(1,2)]
    let b = Batch<Vec<(i32,i32)>, Ext_std__hash__RandomState> {{
        data: move xs, seed: Ext_std__hash__RandomState {{ k0: 7, k1: 8 }}
    }}
    let m = {operation}(move b)
    assert (try m.get(1i32)).ok() == Option<i32>.Some({value})
}}
'''
            native(self, out, tests, 2)

    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
    def test_real_projected_order(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="project_order"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nitertools={{path="{ITERTOOLS.resolve().as_posix()}"}}\n'
            )
            (root / "src/main.rs").write_text("""
use itertools::Itertools;
fn main() {
    for data in [vec![], vec![(1, 3)], vec![(1, 2), (1, 7), (1, 1)],
                 vec![(1, 3), (2, 4), (1, 5), (2, 6), (1, 1), (0, 2), (2, 8), (0, 3)]] {
        let mut stream = data.into_iter();
        loop {
            for max in [false, true] {
                let mut trace = Vec::<i32>::new();
                let rank = |k: &i32, v: &i32| {
                    trace.push(k * 10 + v);
                    (k + v + trace.len() as i32) % 4
                };
                let groups = stream.clone().into_grouping_map();
                let m = if max { groups.max_by_key(rank) } else { groups.min_by_key(rank) };
                println!("{:?}|{trace:?}|{m:?}", stream.as_slice());
            }
            if stream.next().is_none() { break; }
        }
    }
}
""")
            rows = subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=root, text=True,
            ).splitlines()
            self.assertEqual(len(rows), 32)
            out = root / "port"
            report = translate(ITERTOOLS / "Cargo.toml", out)
            todo = {f["name"]: f["todo"] for f in report["functions"]}
            tests = """
@derive(Copy)
pub struct Project { at: u64, expected: [i32; 12] }
impl BaFnMutRR<i32, i32, i32> for Project {
    fn invoke(mut this: Self, key: i32, value: i32) -> i32 {
        assert this.expected[this.at] == key * 10 + value
        this.at = this.at + 1
        (key + value + this.at.to_i32()) % 4
    }
}
impl BaGroupOrder for i32 {
    fn greater(left: Self, right: Self) -> bool { left > right }
}
"""
            for i, row in enumerate(rows):
                pairs, trace, groups = map(ast.literal_eval, row.split("|"))
                self.assertEqual(len(trace), 2 * (len(pairs) - len(groups)))
                trace += [-1] * (12 - len(trace))
                method = ("min_by_key", "max_by_key")[i % 2]
                name = f"grouping_map__GroupingMap_I__S__{method}"
                self.assertIsNone(todo[name])
                tests += f"""
test "mutable group {method} {i}" {{
    let batch = GroupingMap<Vec<(i32, i32)>, Ext_std__hash__RandomState> {{
        iter: {pairs}, hash_builder: Ext_std__hash__RandomState {{ k0: 7, k1: 8 }}
    }}
    let op = Project {{ at: 0, expected: {trace} }}
    let m = {name}<i32, i32, i32, Project>(move batch, move op)
    assert m.len() == {len(groups)}
"""
                for key, value in groups.items():
                    tests += f"    assert (try m.get({key}i32)).ok() == Option<i32>.Some({value})\n"
                tests += "}\n"
            native(self, out, tests, 32)

    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
    def test_group_extrema_order(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="group_extrema"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nitertools={{path="{ITERTOOLS.resolve().as_posix()}"}}\n'
            )
            (root / "src/main.rs").write_text("""
use itertools::{Itertools, MinMaxResult::*};
fn main() {
    // Includes equal ranks with different values, an interior value,
    // a new low, a new high and interleaved keys with a single item.
    let mut stream = vec![(1,3), (0,5), (1,7), (1,1), (2,9), (1,4),
                          (1,6), (0,8), (1,11), (0,2)].into_iter();
    loop {
        for mode in 0..3 {
            let g = stream.clone().into_grouping_map();
            let mut trace = Vec::<i32>::new();
            let m = match mode {
                0 => g.minmax(),
                1 => g.minmax_by(|k,a,b| {
                    trace.push(k*10000 + a*100 + b);
                    (a%4).cmp(&(b%4))
                }),
                _ => g.minmax_by_key(|k,x| {
                    trace.push(k*100 + x);
                    (x + trace.len() as i32) % 4
                })
            };
            let mut groups = Vec::new();
            for k in 0..3 {
                match m.get(&k) {
                    None => (),
                    Some(OneElement(x)) => groups.push((k,*x,-1)),
                    Some(MinMax(x,y)) => groups.push((k,*x,*y)),
                    Some(NoElements) => unreachable!(),
                }
            }
            println!("{:?}|{trace:?}|{groups:?}", stream.as_slice());
        }
        if stream.next().is_none() { break; }
    }
}
""")
            rows = subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=root, text=True,
            ).splitlines()
            self.assertEqual(len(rows), 33)
            out = root / "port"
            report = translate(ITERTOOLS / "Cargo.toml", out)
            todo = {f["name"]: f["todo"] for f in report["functions"]}
            tests = """
impl BaGroupLess for i32 {
    fn less(left: Self, right: Self) -> bool { left < right }
}
@derive(Copy)
struct Trace { at: u64, expected: [i32; 32] }
impl BaFnMutRR<i32, i32, i32> for Trace {
    fn invoke(mut this: Self, k: i32, x: i32) -> i32 {
        assert this.expected[this.at] == k * 100 + x
        this.at += 1
        (x + this.at.to_i32()) % 4
    }
}
impl BaGroupCompare<i32, i32> for Trace {
    fn compare(mut this: Self, k: i32, a: i32, b: i32) -> Ext_std__cmp__Ordering {
        assert this.expected[this.at] == k * 10000 + a * 100 + b
        this.at += 1
        if a % 4 < b % 4 { .Less } else if a % 4 > b % 4 { .Greater } else { .Equal }
    }
}
"""
            for i, row in enumerate(rows):
                pairs, trace, groups = map(ast.literal_eval, row.split("|"))
                mode = i % 3
                method = ("minmax", "minmax_by", "minmax_by_key")[mode]
                name = f"grouping_map__GroupingMap_I__S__{method}"
                self.assertIsNone(todo[name])
                extra = ("", ", Trace", ", i32, Trace")[mode]
                trace += [-1] * (32 - len(trace))
                op = f", move Trace {{ at: 0, expected: {trace} }}" if mode else ""
                tests += f"""
test "group {method} {i}" {{
    let batch = GroupingMap<Vec<(i32, i32)>, Ext_std__hash__RandomState> {{
        iter: {pairs}, hash_builder: Ext_std__hash__RandomState {{ k0: 7, k1: 8 }}
    }}
    let m = {name}<i32, i32{extra}>(move batch{op})
    assert m.len() == {len(groups)}
"""
                for k, x, y in groups:
                    pat = "OneElement { field0: a }" if y == -1 else "MinMax { field0: a, field1: b }"
                    want = f"a == {x}" if y == -1 else f"a == {x} && b == {y}"
                    tests += f"""    assert match (try m.get({k}i32)).ok() {{
        .Some(item) => match item {{ .{pat} => {want}, _ => false }},
        .None => false
    }}
"""
                tests += "}\n"
            native(self, out, tests, len(rows))

    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
    def test_group_extrema_reject_changed_steps(self):
        src = (ITERTOOLS / "src/grouping_map.rs").read_text()
        start = src.index("    pub fn minmax_by<")
        method = src[start:src.index("\n    }", start) + 6]
        crate = """
use std::cmp::Ordering;
#[derive(Clone, Copy)]
pub enum MinMaxResult<T> { NoElements, OneElement(T), MinMax(T,T) }
""" + SOURCE
        for name, old, new in [
            ("valid", "", ""),
            ("wrong_tie", "!= Ordering::Less", "== Ordering::Greater"),
            ("swapped", "&val, &min", "&min, &val"),
            ("wrong_high", "MinMax(min, val)", "MinMax(val, min)"),
            ("extra", "Some(match acc", "compare(key,&val,&val); Some(match acc"),
        ]:
            variant = method.replace("minmax_by", name).replace("self.aggregate", "self.accumulate")
            self.assertIn(old, variant)
            crate = crate.replace("    pub fn combine<", variant.replace(old, new) + "\n    pub fn combine<")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "lib.rs"
            source.write_text(crate)
            report = translate(source, root / "port")
            items = {f["rust"].split("::")[-1]: f["todo"] for f in report["functions"]}
            self.assertIsNone(items["valid"])
            for name in ("wrong_tie", "swapped", "wrong_high", "extra"):
                self.assertTrue(items[name])

    def test_binary_dispatch(self):
        source = self.binary_source()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "lib.rs"
            src.write_text(source)
            out = root / "port"
            report = translate(src, out)
            todo = {f["name"]: f["todo"] for f in report["functions"]}
            for name in (
                "Batch_I__S__switched", "Batch_I__S__effect", "Batch_I__S__reversed",
                "Batch_I__S__invert", "Batch_I__S__extra", "captured_rank", "record_rank",
                "Batch_I__S__shadow", "record", "overloaded", "backwards", "rebuilt",
            ):
                self.assertTrue(todo[name], name)
            src.write_text(source + """
fn main() {
    let ops: [fn(Input) -> HashMap<i32,i32>; 6] = [
        plus, times, top, bottom, |b| ranked(b, score), |b| reverse_ranked(b, score),
    ];
    for operation in ops {
        let m = operation(Batch {
            data: vec![(1,3),(2,4),(1,0),(2,-5),(1,6),(3,0),(2,1)].into_iter(),
            seed: RandomState::new(),
        });
        println!("{} {} {} {}", m.len(), m[&1], m[&2], m[&3]);
    }
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2021", src, "-o", binary], check=True)
            rows = subprocess.check_output([binary], text=True).splitlines()
            tests = ""
            calls = [("plus", "joined"), ("times", "multiplied"), ("top", "greatest"), ("bottom", "least")]
            calls.extend([("ranked", "biggest"), ("reverse_ranked", "littlest")])
            self.assertEqual(len(rows), len(calls))
            for (caller, method), row in zip(calls, rows):
                self.assertIsNone(todo[caller])
                instances = [f["name"] for f in report["instances"] if not f["todo"]
                             and f["name"].startswith(f"Batch_I__S__{method}__std__vec__IntoIter__i32__i32")]
                self.assertEqual(len(instances), 1)
                length, *values = row.split()
                arg = ", score" if method in ("biggest", "littlest") else ""
                for fun in [caller, *instances]:
                    tests += f'test "resolved {fun}" {{\n{BATCH}\n    let m = {fun}(move b{arg})\n'
                    tests += f"    assert m.len() == {length}\n"
                    for i, value in enumerate(values, 1):
                        tests += f"    assert (try m.get({i}i32)).ok() == Option<i32>.Some({value})\n"
                    tests += "}\n"
            native(self, out, tests, 12)

    @unittest.skipUnless((ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
    def test_real_binary_groups(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="group_ops"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nitertools={{path="{ITERTOOLS.resolve().as_posix()}"}}\n'
            )
            (root / "src/main.rs").write_text("""
use itertools::Itertools;
#[derive(Clone, Copy)]
struct Trace(i32);
impl PartialEq for Trace {
    fn eq(&self, other: &Self) -> bool { self.cmp(other).is_eq() }
}
impl Eq for Trace {}
impl PartialOrd for Trace {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> { Some(self.cmp(other)) }
}
impl Ord for Trace {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering { (self.0 / 10).cmp(&(other.0 / 10)) }
}
impl std::ops::Add for Trace {
    type Output = Self;
    fn add(self, rhs: Self) -> Self { Trace(self.0 * 10 + rhs.0) }
}
impl std::ops::Mul for Trace {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self { Trace(self.0 * 10 - rhs.0) }
}
fn main() {
    for data in [vec![], vec![(1, -3)], vec![(2, 0), (2, 4), (1, -7)],
                 vec![(1, 3), (-2, 4), (1, 5), (-2, -6), (1, -1), (0, 2)],
                 vec![(1, 31), (1, 23), (1, 27), (1, 32), (2, 14), (2, 13)]] {
        for skip in 0..=data.len() {
            let mut stream = data.clone().into_iter();
            for _ in 0..skip { stream.next(); }
            let pairs = stream.as_slice();
            let values: Vec<_> = pairs.iter().map(|&(k,v)| (k,Trace(v))).collect();
            let groups = || values.clone().into_iter().into_grouping_map();
            for map in [groups().sum(), groups().product(), groups().max(), groups().min()] {
                print!("{pairs:?}|{}", map.len());
                for (k, v) in map { print!(" {k} {}", v.0); }
                println!();
            }
        }
    }
}
""")
            rows = subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=root, text=True,
            ).splitlines()
            self.assertEqual(len(rows), 84)
            out = root / "port"
            report = translate(ITERTOOLS / "Cargo.toml", out)
            todo = {f["name"]: f["todo"] for f in report["functions"]}
            tests = """
@derive(Copy)
pub struct Trace { n: i32 }
impl BaGroupOrder for Trace {
    fn greater(left: Self, right: Self) -> bool { left.n / 10 > right.n / 10 }
}
impl BaGroupAdd for Trace {
    fn combine(left: Self, right: Self) -> Self { Trace { n: left.n * 10 + right.n } }
}
impl BaGroupMul for Trace {
    fn combine(left: Self, right: Self) -> Self { Trace { n: left.n * 10 - right.n } }
}
"""
            for i, row in enumerate(rows):
                pairs, expected = row.split("|")
                length, *values = expected.split()
                data = ", ".join(f"({key}, Trace {{ n: {value} }})" for key, value in ast.literal_eval(pairs))
                method = ("sum", "product", "max", "min")[i % 4]
                name = f"grouping_map__GroupingMap_I__S__{method}"
                self.assertIsNone(todo[name])
                tests += f"""
test "group {method} {i}" {{
    let batch = GroupingMap<Vec<(i32, Trace)>, Ext_std__hash__RandomState> {{
        iter: [{data}], hash_builder: Ext_std__hash__RandomState {{ k0: 7, k1: 8 }}
    }}
    let m = {name}<i32, Trace>(move batch)
    assert m.len() == {length}
"""
                for k, v in zip(values[::2], values[1::2]):
                    tests += f"    assert (try m.get({k}i32)).ok().unwrap_or(Trace {{ n: -9999 }}).n == {v}\n"
                tests += "}\n"
            native(self, out, tests, 84)

    def test_group_state_and_instances(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            manifest = root / "Cargo.toml"
            manifest.write_text('[package]\nname="group_probe"\nversion="0.1.0"\nedition="2021"\n')
            (root / "src/lib.rs").write_text(SOURCE)
            (root / "src/main.rs").write_text(SOURCE + ORACLE)
            oracle = subprocess.run(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=root, check=True,
                text=True, capture_output=True,
            ).stdout.split("}\n")
            self.assertEqual(len(oracle), 15)
            out = root / "port"
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc", manifest, out],
                check=True, stdout=subprocess.PIPE,
            )
            port = out / "port.blood"
            text = port.read_text()
            for name in ("noisy", "captured", "other_key", "other_builder", "unknown", "other_iter", "guarded"):
                self.assertIn(f"// TODO {name} at", text)
            self.assertIn("// TODO Batch::<I, S>::twice at", text)
            text += WITNESSES

            def case(label, fun, args, assertions):
                return f'test "group {label}" {{' + BATCH + f"    let m = {fun}(move b, {args})\n" + assertions

            for index, (method, caller, args, params, witnesses) in enumerate([
                ("accumulate", "direct", "update", "i32,Counter", "Counter { n: 0 }"),
                ("combine", "combine_call", "add", "Adder", "Adder { n: 0 }"),
                ("alias", "alias_call", "add", "Adder", "Adder { n: 0 }"),
                ("initialize", "init_call", "start, add", "i32,Counter,Adder", "Counter { n: 0 }, Adder { n: 0 }"),
                ("larger", "large_call", "compareMod", "Comparator", "Comparator { n: 0 }"),
                ("smaller", "small_call", "compareMod", "Comparator", "Comparator { n: 0 }"),
                ("seeded", "seed_call", "10i32, add", "i32,Adder", "10i32, Adder { n: 0 }"),
                ("accumulate", "error", "checkedUpdate", None, None),
            ]):
                generic = f"Batch_I__S__{method}"
                instance = re.search(rf"pub fn {caller}\(.*\n    ({generic}__\w+)\(", text)
                self.assertIsNotNone(instance, caller)
                expected = ANSWERS if params is None else oracle[index] + "}\n"
                text += case(caller, caller, args, expected)
                text += case(caller + " instance", instance[1], args, expected)
                if params:
                    text += case(method, f"{generic}<i32,i32,{params}>", witnesses, oracle[index+7] + "}\n")
            text += case(
                "generic error", "Batch_I__S__accumulate<i32,i32,std.Result<i32,i32>,Fallible>",
                "Fallible { n: 0 }", ANSWERS,
            )
            text += case(
                "generic panic", "Batch_I__S__accumulate<i32,i32,i32,Stopper>",
                "Stopper { n: 0 }", "    assert m.len() > 0\n}\n",
            )
            text += case("panic", "direct", "stopHere", "    assert m.len() > 0\n}\n")
            port.write_text(text)
            subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                           cwd=out, check=True)
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "port.blood", "--db", root / "native.db"], cwd=out,
                env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), text=True,
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            )
            self.assertIn("executed=26 passed=24 failed=2 skipped=0 refused=0", run.stdout)
            self.assertEqual(run.stdout.count("blood trap: assertion_failed in baport:baport.stopHere at"), 2, run.stdout)
