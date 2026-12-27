"""Owned grouping with stateful calls, conditional deletion and panic."""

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
    pub fn bounds<F>(self, mut cmp: F) -> HashMap<K, Ends<V>, S>
    where F: FnMut(&K, &V, &V) -> std::cmp::Ordering {
        self.accumulate(|old, k, v| {
            Some(match old {
                Some(Ends::First(x)) => {
                    if cmp(k, &v, &x) == std::cmp::Ordering::Less { Ends::Both(v, x) } else { Ends::Both(x, v) }
                }
                Some(Ends::Both(a, b)) => {
                    if cmp(k, &v, &a) == std::cmp::Ordering::Less { Ends::Both(v, b) }
                    else if cmp(k, &v, &b) != std::cmp::Ordering::Less { Ends::Both(a, v) }
                    else { Ends::Both(a, b) }
                }
                None => Ends::First(v),
                Some(Ends::Empty) => unreachable!(),
            })
        })
    }
    pub fn swapped<F>(self, mut cmp: F) -> HashMap<K, Ends<V>, S>
    where F: FnMut(&K, &V, &V) -> std::cmp::Ordering {
        self.accumulate(|old, k, v| {
            Some(match old {
                Some(Ends::First(x)) => {
                    if cmp(k, &v, &x) == std::cmp::Ordering::Less { Ends::Both(v, x) } else { Ends::Both(x, v) }
                }
                Some(Ends::Both(a, b)) => {
                    if cmp(k, &v, &a) == std::cmp::Ordering::Less { Ends::Both(v, b) }
                    else if cmp(k, &b, &v) != std::cmp::Ordering::Less { Ends::Both(a, v) }
                    else { Ends::Both(a, b) }
                }
                None => Ends::First(v),
                Some(Ends::Empty) => unreachable!(),
            })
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
#[derive(Debug, PartialEq)]
pub enum Ends<T> { Empty, First(T), Both(T,T) }
pub fn bounds_call(b: Input, cmp: Compare) -> HashMap<i32,Ends<i32>> { b.bounds(cmp) }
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
    let records = || Batch {
        data: vec![(1,15),(2,35),(3,12),(1,25),(1,13),(2,22),(1,14),(1,45),(1,33),(2,42),(4,7),(4,9)].into_iter(),
        seed: RandomState::new(),
    };
    let mut trace = vec![];
    let order: Compare = |_,a,b| (a%10).cmp(&(b%10));
    let ends = records().bounds(|k,a,b| {trace.push((*k,*a,*b)); order(k,a,b)});
    assert_eq!(trace, [(1,25,15),(1,13,15),(2,22,35),(1,14,13),(1,14,25),(1,45,13),
                       (1,45,25),(1,33,13),(1,33,45),(2,42,22),(2,42,35),(4,9,7)]);
    assert_eq!(ends, bounds_call(records(),order));
    assert_eq!(ends, HashMap::from([(1,Ends::Both(13,45)),(2,Ends::Both(22,35)),
                                    (3,Ends::First(12)),(4,Ends::Both(7,9))]));
    trace.clear();
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        records().bounds(|k,a,b| {
            trace.push((*k,*a,*b));
            assert!(!(*a==14 && *b==25));
            order(k,a,b)
        })
    })).is_err());
    assert_eq!(trace.len(),5);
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
pub fn modTen(key: i32, a: i32, b: i32) -> Ext_std__cmp__Ordering {
    if a % 10 < b % 10 { .Less } else if a % 10 == b % 10 { .Equal } else { .Greater }
}
@derive(Copy)
pub struct Trace { n: u64, stop: bool }
impl BaGroupCompare<i32,i32> for Trace {
    fn compare(mut operation: Self, key: i32, left: i32, right: i32) -> Ext_std__cmp__Ordering {
        operation.n = operation.n + 1
        let expected: Vec<(i32,i32,i32)> = [(1,25,15),(1,13,15),(2,22,35),(1,14,13),(1,14,25),(1,45,13),(1,45,25),(1,33,13),(1,33,45),(2,42,22),(2,42,35),(4,9,7)]
        let args = expected[operation.n - 1]
        assert key == args.0 && left == args.1 && right == args.2
        if key == 4 { assert operation.n == 12 }
        if operation.stop && operation.n == 5 { upperTrap(left, right) }
        modTen(key,left,right)
    }
}
pub fn upperTrap(left: i32, right: i32) {
    assert !(left == 14 && right == 25)
}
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

BOUNDS = """
    let xs: Vec<(i32,i32)> = [(1,15),(2,35),(3,12),(1,25),(1,13),(2,22),(1,14),(1,45),(1,33),(2,42),(4,7),(4,9)]
    let b = Batch<Vec<(i32,i32)>,Ext_std__hash__RandomState> { data: move xs, seed: Ext_std__hash__RandomState { k0: 7, k1: 8 } }
"""

EXTREMA = """
    assert m.len() == 4
    match move m.remove(1i32) {
        .Some(.Both { field0: a, field1: b1 }) => { assert a == 13 && b1 == 45 },
        _ => { assert false }
    }
    match move m.remove(2i32) {
        .Some(.Both { field0: a, field1: b1 }) => { assert a == 22 && b1 == 35 },
        _ => { assert false }
    }
    match move m.remove(3i32) {
        .Some(.First { field0: a }) => { assert a == 12 },
        _ => { assert false }
    }
    match move m.remove(4i32) {
        .Some(.Both { field0: a, field1: b1 }) => { assert a == 7 && b1 == 9 },
        _ => { assert false }
    }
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
            self.assertIn("// TODO Batch::<I, S>::swapped at", text)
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
            instance = re.search(r"pub fn bounds_call\(.*\n    (Batch_I__S__bounds__\w+)\(", text)
            self.assertIsNotNone(instance)
            for label, fun, callback in [
                ("generic", "Batch_I__S__bounds<i32,i32,Trace>", "Trace { n: 0, stop: false }"),
                ("panic", "Batch_I__S__bounds<i32,i32,Trace>", "Trace { n: 0, stop: true }"),
                ("instance", instance[1], "modTen"),
                ("caller", "bounds_call", "modTen"),
            ]:
                text += f'test "bounds {label}" {{' + BOUNDS
                text += f"    let m = {fun}(move b, {callback})\n" + EXTREMA
            port.write_text(text)
            subprocess.run(["blood", "check", "--json", "--all-errors"], cwd=out, check=True)
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "port.blood"], cwd=out,
                env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), text=True,
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            )
            self.assertIn("executed=30 passed=27 failed=3 skipped=0 refused=0", run.stdout)
            self.assertIn("blood trap: assertion_failed in baport:baport.upperTrap at", run.stdout)
            self.assertEqual(run.stdout.count("blood trap: assertion_failed in baport:baport.stopHere at"), 2, run.stdout)
