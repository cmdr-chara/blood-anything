import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = "nightly-2026-10-01"
BLOOD = shutil.which("blood")
CHECKOUT = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", ROOT.parent / "clones/itertools"))

ORACLE = r'''
use itertools::PeekingNext;
use std::collections::{VecDeque, LinkedList, BinaryHeap, BTreeSet, BTreeMap, HashSet, HashMap};
fn main() {
    let mut calls = 0;
    let mut hit = vec![1u64, 2, 3].into_iter();
    let hit_out = hit.peeking_next(|x| { calls += 1; *x == 1 });
    let hit_next = hit.next();
    println!("hit:{hit_out:?}:{hit_next:?}:{calls}");

    let mut miss = vec![4u64, 5].into_iter();
    let miss_out = miss.peeking_next(|x| { calls += 1; *x == 9 });
    let miss_next = miss.next();
    println!("miss:{miss_out:?}:{miss_next:?}:{calls}");

    let mut empty = Vec::<u64>::new().into_iter();
    let empty_out = empty.peeking_next(|x| { calls += 1; *x == 0 });
    println!("empty:{empty_out:?}:{calls}");

    let data = [9u64, 4, 7, 4, 8];
    check("slice", data.iter());
    let mut deque = VecDeque::with_capacity(5);
    deque.extend([0, 0, 9, 4, 7]);
    deque.pop_front();
    deque.pop_front();
    deque.extend([4, 8]);
    assert!(!deque.as_slices().1.is_empty());
    check("collections__vec_deque", deque.iter());
    check("collections__linked_list", LinkedList::from(data).iter());
    check("collections__binary_heap", BinaryHeap::from(data).iter());
    check("collections__btree_set", BTreeSet::from([9, 4, 7, 6, 8, 4]).iter());
    let map = BTreeMap::from([(8, 2), (1, 5), (7, 6), (4, 5)]);
    check_map("btree_map__Iter", map.iter(), |(k, v)| (k, v));
    check_map("btree_map__Keys", map.keys(), |k| (k, &0));
    check_map("btree_map__Values", map.values(), |v| (v, &0));
    let hash = HashMap::from([(8, 2), (1, 5), (7, 6), (4, 5)]);
    check_suffixes("hash_map__Iter", hash.iter(), |(k, v)| (k, v));
    check_suffixes("hash_map__Keys", hash.keys(), |k| (k, &0));
    check_suffixes("hash_map__Values", hash.values(), |v| (v, &0));
    check_suffixes("hash_set__Iter", HashSet::from([8, 1, 7, 4]).iter(), |v| (v, &0));
    check_contiguous([]);
    check_contiguous([3]);
    check_contiguous([8, 3, 8, 2]);
    for text in ["", "À", "aé中𐍈", "𐍈é"] {
        for start in 0..=text.chars().count() {
            let mut owner = format!("<{text}>");
            let mut it = owner.drain(1..1 + text.len());
            for _ in 0..start { it.next(); }
            let initial = text.len() - it.as_str().len();
            let mut trace = 0u64;
            for enabled in [false, true, false, true, true, true, true] {
                let value = it.peeking_next(|c| {
                    trace = trace * 13 + *c as u64;
                    enabled
                }).map(u32::from);
                let position = text.len() - it.as_str().len();
                println!("text|{text}|{initial}|{enabled}|{value:?}|{trace}|{position}");
            }
            drop(it);
            assert_eq!(owner, "<>");
        }
    }
}

fn check_contiguous<const N: usize>(data: [u64; N]) {
    for front in 0..=N {
        for end in front..=N {
            check_window("array", N, front, end, data.into_iter(), |it| it.as_slice());
            let mut owner = vec![97];
            owner.extend(data);
            owner.push(99);
            check_window("drain", N, front, end, owner.drain(1..=N), |it| it.as_slice());
            assert_eq!(owner, [97, 99]);
        }
    }
}

fn check_window<I>(kind: &str, n: usize, front: usize, end: usize, mut it: I, remaining: fn(&I) -> &[u64])
where I: PeekingNext<Item=u64> + DoubleEndedIterator
{
    for _ in 0..front { it.next(); }
    for _ in end..n { it.next_back(); }
    let original = remaining(&it).to_vec();
    let mut trace = 0u64;
    for want in [0, 8, 3, 8, 2, 3] {
        let result = it.peeking_next(|x| {
            trace = trace * 10 + x;
            *x == want
        });
        println!("{kind}|{n}|{front}|{end}|{original:?}|{want}|{result:?}|{trace}|{:?}", remaining(&it));
    }
}

fn check_map<'a, I, F>(kind: &str, original: I, parts: F)
where
    I: PeekingNext + Clone + ExactSizeIterator + DoubleEndedIterator,
    I::Item: Copy + std::fmt::Debug,
    F: Fn(I::Item) -> (&'a u64, &'a u64) + Copy,
{
    for end in 0..=original.len() {
        let mut it = original.clone();
        for _ in end..original.len() { it.next_back(); }
        check_suffixes(kind, it, parts);
    }
}

fn check_suffixes<'a, I, F>(kind: &str, original: I, parts: F)
where
    I: PeekingNext + Clone + ExactSizeIterator,
    I::Item: Copy + std::fmt::Debug,
    F: Fn(I::Item) -> (&'a u64, &'a u64),
{
    let end = original.len();
    for start in 0..=original.len() {
        let mut it = original.clone();
        for _ in 0..start { it.next(); }
        let data: Vec<_> = it.clone().collect();
        let mut trace = 0;
        for accept in [false, true, false, true, true, true, false] {
            let value = it.peeking_next(|x| {
                let (a, b) = parts(*x);
                trace = trace * 100 + *a * 10 + *b;
                accept
            });
            println!("map|{kind}|{start}|{end}|{accept}|{value:?}|{}|{trace}|{data:?}", it.len());
        }
    }
}

fn check<'a, I>(kind: &str, original: I)
where
    I: PeekingNext<Item = &'a u64> + Clone + ExactSizeIterator + DoubleEndedIterator,
{
    let data: Vec<_> = original.clone().copied().collect();
    for start in 0..=data.len() {
        for end in start..=data.len() {
            let mut it = original.clone();
            for _ in 0..start { it.next(); }
            for _ in end..data.len() { it.next_back(); }
            let mut trace = 0u64;
            for want in [0, 4, 7, 9, 4, 6, 7, 8, 9] {
                let value = it.peeking_next(|x| {
                    trace = trace * 10 + **x;
                    **x == want
                });
                println!("{kind} {start} {end} {want} {value:?} {} {trace} {data:?}", end - it.len());
            }
        }
    }
}
'''

SLICE = r'''
use std::slice::Iter;
pub fn select<'a, T>(it: &mut Iter<'a, T>, enabled: bool) -> Option<&'a T> {
    let save = it.clone();
    if let Some(v) = it.next() {
        if enabled { return Some(v); }
        *it = save;
    }
    None
}
pub fn first<'a>(it: &mut Iter<'a, u8>, enabled: bool) -> Option<&'a u8> {
    select(it, enabled)
}
pub fn cells<'a>(it: &mut Iter<'a, std::cell::Cell<u8>>) {
    if let Some(v) = select(it, true) { v.set(42); }
}
pub fn forward<'a, T>(it: &mut Iter<'a, T>) -> Option<&'a T> { it.next() }
'''


def installed():
    return BLOOD is not None and shutil.which("rustup") is not None


def text_drain_tests(rows):
    tests = ["namespace baport"]
    for offset in range(0, len(rows), 7):
        _, text, initial, *_ = rows[offset].split("|")
        tests.extend([
            f'test "string drain {offset} at byte {initial}" {{',
            f"    let it: (str, u64) = ({json.dumps(text, ensure_ascii=False)}, {initial}u64)",
            "    let trace = 0u64",
        ])
        for row in rows[offset:offset + 7]:
            _, _, _, enabled, value, trace, position = row.split("|")
            tests.extend([
                "    assert std__string__Drain__a__peeking_next(mut it, { (x: u32) -> bool => {",
                "        trace = trace * 13u64 + x.to_u64()",
                f"        {enabled}",
                f"    }} }}) == Option<u32>.{value}",
                f"    assert trace == {trace}u64",
                f"    assert it.1 == {position}u64",
            ])
        tests.append("}")
    return "\n".join(tests)


def contiguous_tests(rows):
    tests = ["namespace baport"]
    for n in [0, 1, 4]:
        tests.append(f"struct ArrayCapacity{n} {{}}")
        tests.append(f"impl BaConst_usize for ArrayCapacity{n} {{ fn value() -> u64 {{ {n} }} }}")
    for offset in range(0, len(rows), 6):
        kind, n, front, end, original, *_ = rows[offset].split("|")
        peek = f"std__array__IntoIter_T__N__peeking_next<u64, ArrayCapacity{n}>"
        if kind == "drain":
            peek = "std__vec__Drain__a__T__peeking_next<u64>"
        tests.extend([
            f'test "{kind} length {n} from {front} to {end}" {{',
            f"    let it: Vec<u64> = {original}",
            "    let trace = 0u64",
        ])
        for index, row in enumerate(rows[offset:offset + 6]):
            _, _, _, _, _, want, value, trace, remaining = row.split("|")
            tests.extend([
                f"    assert {peek}(mut it, {{ (x: u64) -> bool => {{",
                "        trace = trace * 10u64 + x",
                f"        x == {want}u64",
                f"    }} }}) == Option<u64>.{value}",
                f"    assert trace == {trace}u64",
                f"    let expected{index}: Vec<u64> = {remaining}",
                f"    assert it == expected{index}",
            ])
        tests.append("}")
    return "\n".join(tests)


def map_tests(rows):
    tests = ["namespace baport"]
    for offset in range(0, len(rows), 7):
        _, kind, start, end, *_, data = rows[offset].split("|")
        set_cursor = kind == "hash_set__Iter"
        params, args = ("T", "u64") if set_cursor else ("K__V", "u64, u64")
        peek = f"std__collections__{kind}__a__{params}__peeking_next<{args}>"
        pair = kind.endswith("map__Iter")
        item = "(u64, u64)" if pair else "u64"
        code = "x.0 * 10u64 + x.1" if pair else "x * 10u64"
        tests.extend([
            f'test "map {kind} cursor {start} to {end}" {{',
            f"    let it = BaSeqCursor<{item}> {{ items: {data} }}",
            "    let trace = 0u64",
        ])
        for row in rows[offset:offset + 7]:
            _, _, _, _, accept, value, remaining, trace, _ = row.split("|")
            tests.extend([
                f"    assert {peek}(mut it, {{ (x: {item}) -> bool => {{",
                f"        trace = trace * 100u64 + {code}",
                f"        {accept}",
                f"    }} }}) == Option<{item}>.{value}",
                f"    assert trace == {trace}u64",
                f"    assert it.items.len() == {remaining}u64",
            ])
        tests.append("}")
    return "\n".join(tests)


def run_native_and_check(port: Path):
    env = os.environ.copy()
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    for db in (port / "test-db", port / "check-db"):
        shutil.rmtree(db, ignore_errors=True)
    native = subprocess.run(
        ["blood", "--db", port / "test-db", "test", "--engine", "native"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    check = subprocess.run(
        ["blood", "--db", port / "check-db", "check", "--json", "--all-errors"],
        cwd=port,
        capture_output=True,
        text=True,
        env=env,
    )
    return native, check


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class VecIntoIterPeekingNext(unittest.TestCase):
    def test_text_drain_callback_specialization(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rust = root / "text.rs"
            source = r'''
use std::string::Drain;
pub fn probe<F: FnOnce(u32) -> bool>(it: &mut Drain<'_>, yes: F) -> Option<char> {
    if yes(it.as_str().chars().next()? as u32) { it.next() } else { None }
}
pub fn nonascii(c: u32) -> bool { c > 127 }
pub fn selected(it: &mut Drain<'_>) -> Option<char> { probe(it, nonascii) }
pub fn capture(it: &mut Drain<'_>) -> Option<char> { (|| it.next())() }
pub fn own(mut it: Drain<'_>) -> Option<char> { it.next() }
pub fn swap<'a>(a: &mut Drain<'a>, b: &mut Drain<'a>) { std::mem::swap(a, b); }
'''
            rust.write_text(source)
            port = root / "port"
            subprocess.run([*CLI, rust, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            blocked = {f["rust"] for f in report["functions"] if f["todo"]}
            self.assertEqual(blocked, {"capture", "own", "swap"})
            instance, = [f for f in report["instances"] if f["rust"] == "probe"]
            self.assertIsNone(instance["todo"])
            rust.write_text(source + r'''
fn main() {
    let mut data = String::from("é中𐍈a");
    let len = data.len();
    let mut it = data.drain(..);
    for _ in 0..5 {
        println!("{:?}|{}", selected(&mut it).map(u32::from), len - it.as_str().len());
    }
}
''')
            subprocess.run(["rustc", "+" + TOOLCHAIN, rust, "-o", root / "oracle"], check=True)
            rows = subprocess.check_output([root / "oracle"], text=True).splitlines()
            self.assertEqual(len(rows), 5)
            tests = ["namespace baport"]
            for name in ["probe", instance["name"], "selected"]:
                callback = "" if name == "selected" else ", nonascii"
                tests.extend([
                    f'test "read unicode {name}" {{',
                    '    let it: (str, u64) = ("é中𐍈a", 0u64)',
                ])
                for row in rows:
                    value, position = row.split("|")
                    tests.append(f"    assert {name}(mut it{callback}) == Option<u32>.{value}")
                    tests.append(f"    assert it.1 == {position}u64")
                tests.append("}")
            (port / "text_test.blood").write_text("\n".join(tests))
            native, check = run_native_and_check(port)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=3 passed=3 failed=0 skipped=0 refused=0", native.stdout)

    def test_borrowed_drain_selection(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rust = root / "drain.rs"
            source = r'''
use std::vec::Drain;
pub fn choose<T: Copy>(it: &mut Drain<'_, T>, enabled: bool) -> Option<T> {
    let _head = it.as_slice().first()?;
    if enabled { it.next() } else { None }
}
pub fn first(it: &mut Drain<'_, u8>, enabled: bool) -> Option<u8> { choose(it, enabled) }
pub fn back(it: &mut Drain<'_, u8>) -> Option<u8> { it.next_back() }
pub fn own(mut it: Drain<'_, u8>) -> Option<u8> { it.next() }
pub fn cells(it: &mut Drain<'_, std::cell::Cell<u8>>) -> Option<std::cell::Cell<u8>> {
    it.next()
}
pub fn swap<'a>(a: &mut Drain<'a, u8>, b: &mut Drain<'a, u8>) { std::mem::swap(a, b); }
pub fn make(v: &mut Vec<u8>) -> Drain<'_, u8> { v.drain(1..) }
pub fn escape<'a,'b>(a: &'a mut Drain<'b, u8>) -> &'a mut Drain<'b, u8> { a }
'''
            rust.write_text(source)
            port = root / "port"
            subprocess.run([*CLI, rust, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            blocked = {f["rust"] for f in report["functions"] if f["todo"]}
            self.assertEqual(blocked, {"own", "cells", "swap", "make", "escape"})
            rust.write_text(source + r'''
fn main() {
    let mut data = vec![9, 4, 2, 3, 8];
    let mut it = data.drain(1..4);
    println!("{:?}", it.as_slice());
    println!("{:?}", back(&mut it));
    for enabled in [false, true, false, true, true] {
        println!("{enabled}|{:?}|{}", first(&mut it, enabled), it.len());
    }
    drop(it);
    assert_eq!(data, [9, 8]);
}
''')
            subprocess.run(["rustc", "+" + TOOLCHAIN, rust, "-o", root / "oracle"], check=True)
            data, last, *rows = subprocess.check_output([root / "oracle"], text=True).splitlines()
            self.assertEqual(len(rows), 5)
            tests = ["namespace baport"]
            for name in ["choose<u8>", "choose__u8", "first"]:
                tests.extend([
                    f'test "borrowed drain {name}" {{',
                    f"    let it: Vec<u8> = {data}",
                    f"    assert back(mut it) == Option<u8>.{last}",
                ])
                for row in rows:
                    enabled, value, remaining = row.split("|")
                    tests.append(f"    assert {name}(mut it, {enabled}) == Option<u8>.{value}")
                    tests.append(f"    assert it.len() == {remaining}u64")
                tests.append("}")
            (port / "drain_test.blood").write_text("\n".join(tests))
            native, check = run_native_and_check(port)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=3 passed=3 failed=0 skipped=0 refused=0", native.stdout)

    def test_array_selection_specialization(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rust = root / "array.rs"
            source = r'''
use std::array::IntoIter;
pub fn choose<T: Copy, const N: usize>(it: &mut IntoIter<T, N>, enabled: bool) -> Option<T> {
    let _head = it.as_slice().first()?;
    if enabled { it.next() } else { None }
}
pub fn first(it: &mut IntoIter<u8, 3>, enabled: bool) -> Option<u8> { choose(it, enabled) }
pub fn back(it: &mut IntoIter<u8, 3>) -> Option<u8> { it.next_back() }
pub fn cells(it: &mut IntoIter<std::cell::Cell<u8>, 3>) -> Option<std::cell::Cell<u8>> {
    it.next()
}
pub fn cursor(data: [u8; 3]) -> IntoIter<u8, 3> { data.into_iter() }
pub fn empty() -> IntoIter<u8, 0> { [].into_iter() }
pub fn create<const N: usize>(data: [u8; N]) -> IntoIter<u8, N> { data.into_iter() }
pub fn counted(calls: &mut u8) -> [u8; 3] { *calls += 1; [4, 2, 3] }
pub fn effect(calls: &mut u8) -> IntoIter<u8, 3> { counted(calls).into_iter() }
'''
            rust.write_text(source)
            port = root / "port"
            subprocess.run([*CLI, rust, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual({f["rust"] for f in report["functions"] if f["todo"]}, {"cells"})
            rust.write_text(source + r'''
fn main() {
    let mut count = 0;
    let mut it = effect(&mut count);
    assert_eq!(empty().len(), 0);
    assert_eq!(it.as_slice(), create([4, 2, 3]).as_slice());
    assert_eq!(it.as_slice(), cursor([4, 2, 3]).as_slice());
    println!("{count}|{:?}", back(&mut it));
    for enabled in [false, true, false, true, true] {
        println!("{enabled}|{:?}|{}", first(&mut it, enabled), it.len());
    }
}
''')
            subprocess.run(["rustc", "+" + TOOLCHAIN, "--edition=2024", rust, "-o", root / "oracle"], check=True)
            header, *rows = subprocess.check_output([root / "oracle"], text=True).splitlines()
            self.assertEqual(len(rows), 5)
            count, last = header.split("|")
            tests = ["namespace baport", "struct Three {}", "impl BaConst_usize for Three { fn value() -> u64 { 3 } }"]
            for name in ["choose<u8, Three>", "choose__u8_3", "first"]:
                tests.extend([
                    f'test "array read and restore {name}" {{',
                    "    let count = 0u8",
                    "    let it = effect(mut count)",
                    f"    assert count == {count}u8",
                    "    assert empty().len() == 0",
                    "    assert it == cursor([4u8, 2u8, 3u8])",
                    "    assert it == create<Three>([4u8, 2u8, 3u8])",
                    f"    assert back(mut it) == Option<u8>.{last}",
                ])
                for row in rows:
                    enabled, value, remaining = row.split("|")
                    tests.append(f"    assert {name}(mut it, {enabled}) == Option<u8>.{value}")
                    tests.append(f"    assert it.len() == {remaining}u64")
                tests.append("}")
            (port / "array_test.blood").write_text("\n".join(tests))
            native, check = run_native_and_check(port)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=3 passed=3 failed=0 skipped=0 refused=0", native.stdout)

    def test_map_selection_specialization(self):
        for module, kind, method, output, blood in [
            ("btree_map", "Iter", "iter", "(&'a K, &'a V)", "(u8, u8)"),
            ("btree_map", "Keys", "keys", "&'a K", "u8"),
            ("btree_map", "Values", "values", "&'a V", "u8"),
            ("hash_map", "Iter", "iter", "(&'a K, &'a V)", "(u8, u8)"),
            ("hash_map", "Keys", "keys", "&'a K", "u8"),
            ("hash_map", "Values", "values", "&'a V", "u8"),
            ("hash_set", "Iter", "iter", "&'a T", "u8"),
        ]:
            with self.subTest(module=module, kind=kind), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                rust = root / "map.rs"
                owner = "BTreeMap" if module == "btree_map" else "HashMap"
                source = f"""
use std::collections::{{{module}::{kind}, {owner}}};
pub fn select<'a, K, V>(it: &mut {kind}<'a, K, V>, enabled: bool) -> Option<{output}> {{
    let save = it.clone();
    if let Some(v) = it.next() {{
        if enabled {{ return Some(v); }}
        *it = save;
    }}
    None
}}
pub fn first<'a>(it: &mut {kind}<'a, u8, u8>, enabled: bool)
    -> Option<{output.replace("K", "u8").replace("V", "u8")}>
{{
    select(it, enabled)
}}
pub fn cursor(map: &{owner}<u8, u8>) -> {kind}<'_, u8, u8> {{ map.{method}() }}
pub fn cells(it: &mut {kind}<'_, u8, std::cell::Cell<u8>>) {{ let _ = select(it, false); }}
pub fn generic<K: Ord, V>(map: &{owner}<K, V>) -> {kind}<'_, K, V> {{ map.{method}() }}
"""
                setup = f"{owner}::from([(9, 2), (4, 3)])"
                names = ["select<u8, u8>", "select__u8_u8", "first"]
                expected = {"cells", "generic"}
                if module == "hash_map":
                    expected.add("cursor")
                if module == "hash_set":
                    setup = "std::collections::HashSet::from([9, 4])"
                    source = SLICE.replace("std::slice", "std::collections::hash_set") + """
pub fn cursor(data: &std::collections::HashSet<u8>) -> Iter<'_, u8> { data.iter() }
"""
                    names = ["select<u8>", "select__u8", "first"]
                    expected = {"cells", "cursor"}
                rust.write_text(source)
                port = root / "port"
                subprocess.run([*CLI, rust, port], check=True, stdout=subprocess.DEVNULL)
                report = json.loads((port / "translation.json").read_text())
                blocked = {f["rust"] for f in report["functions"] if f["todo"]}
                self.assertEqual(blocked, expected)
                rust.write_text(source + f"fn main() {{ let map = {setup};" + r'''
    let mut it = cursor(&map);
    println!("{:?}", it.clone().collect::<Vec<_>>());
    for enabled in [false, true, false, true, true] {
        println!("{enabled}|{:?}|{}", first(&mut it, enabled), it.len());
    }
}
''')
                subprocess.run(["rustc", "+" + TOOLCHAIN, rust, "-o", root / "oracle"], check=True)
                snapshot, *rows = subprocess.check_output([root / "oracle"], text=True).splitlines()
                self.assertEqual(len(rows), 5)
                tests = ["namespace baport"]
                cursor = f"BaSeqCursor<{blood}> {{ items: {snapshot} }}"
                if module == "btree_map":
                    cursor = "cursor([(4u8, 3u8), (9u8, 2u8)])"
                for name in names:
                    tests.append(f'test "map {kind} read and restore {name}" {{')
                    tests.append(f"    let it = {cursor}")
                    for row in rows:
                        enabled, value, remaining = row.split("|")
                        tests.append(f"    assert {name}(mut it, {enabled}) == Option<{blood}>.{value}")
                        tests.append(f"    assert it.items.len() == {remaining}u64")
                    tests.append("}")
                (port / "map_test.blood").write_text("\n".join(tests))
                native, check = run_native_and_check(port)
                self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
                self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
                self.assertIn("executed=3 passed=3 failed=0 skipped=0 refused=0", native.stdout)

    def test_sequence_selection_specialization(self):
        for module, owner in [
            ("slice", "[u8]"),
            ("collections::linked_list", "std::collections::LinkedList<u8>"),
            ("collections::vec_deque", "std::collections::VecDeque<u8>"),
            ("collections::binary_heap", "std::collections::BinaryHeap<u8>"),
            ("collections::btree_set", "std::collections::BTreeSet<u8>"),
        ]:
            with self.subTest(module=module):
                self.check_selection(module, owner)

    def check_selection(self, module, owner):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rust = root / "select.rs"
            source = SLICE.replace("std::slice::Iter", f"std::{module}::Iter")
            source += f"pub fn cursor(data: &{owner}) -> Iter<'_, u8> {{ data.iter() }}\n"
            rust.write_text(source)
            port = root / "port"
            subprocess.run([*CLI, rust, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual({f["rust"] for f in report["functions"] if f["todo"]}, {"cells", "forward"})
            data = "[5u8, 2]" if module == "slice" else f"<{owner}>::from([5u8, 2])"
            rust.write_text(source + f"\nfn main() {{\n    let data = {data};" + r'''
    let mut it = cursor(&data);
    for enabled in [false, true, false, true, true] {
        println!("{:?} {}", first(&mut it, enabled), it.len());
    }
}
''')
            subprocess.run(["rustc", "+" + TOOLCHAIN, rust, "-o", root / "oracle"], check=True)
            rows = subprocess.check_output([root / "oracle"], text=True).splitlines()
            self.assertEqual(len(rows), 5)
            tests = ["namespace baport"]
            argument = "data"
            if module == "slice":
                argument = "data[..]"
            elif module == "collections::binary_heap":
                argument = "Ext_std__collections__BinaryHeap<u8, Ext_std__alloc__Global> { data: move data }"
            for name in ["select<u8>", "select__u8", "first"]:
                tests.append(f'test "read and restore {name}" {{')
                values = "[2u8, 5u8]" if module == "collections::btree_set" else "[5u8, 2u8]"
                tests.append(f"    let data: Vec<u8> = {values}")
                tests.append(f"    let it = cursor({argument})")
                for row, enabled in zip(rows, ["false", "true", "false", "true", "true"]):
                    value, remaining = row.split()
                    tests.append(f"    assert {name}(mut it, {enabled}) == Option<u8>.{value}")
                    tests.append(f"    assert it.1.1 - it.1.0 == {remaining}u64")
                tests.append("}")
            (port / "selection_test.blood").write_text("\n".join(tests))
            native, check = run_native_and_check(port)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=3 passed=3 failed=0 skipped=0 refused=0", native.stdout)

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_vec_into_iter_peeking_next_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="vec-peek-oracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            (root / "oracle/src/main.rs").write_text(ORACLE)
            oracle_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root / "oracle",
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            hit, miss, empty, *rows = oracle_run.stdout.splitlines()
            self.assertEqual([hit, miss, empty], ["hit:Some(1):Some(2):1", "miss:None:Some(4):2", "empty:None:2"])
            map_rows = [row for row in rows if row.startswith("map|")]
            contiguous_rows = [row for row in rows if row.startswith(("array|", "drain|"))]
            text_rows = [row for row in rows if row.startswith("text|")]
            self.assertEqual(len(text_rows), (1 + 2 + 5 + 4) * 7)
            rows = [row for row in rows if "|" not in row]
            self.assertEqual(len(contiguous_rows), 2 * (1 + 3 + 15) * 6)
            self.assertEqual(len(map_rows), (3 * 15 + 4 * 5) * 7)
            self.assertEqual(len(rows), 5 * 21 * 9)

            port = root / "port"
            translated = subprocess.run([*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["<std::vec::IntoIter<T> as peeking_take_while::PeekingNext>::peeking_next"]["todo"])
            text = (port / "port.blood").read_text()
            self.assertIn("pub fn std__vec__IntoIter_T__peeking_next<T: Copy + std.Storable>", text)
            tests = ["namespace baport"]
            for offset in range(0, len(rows), 9):
                kind, start, end, _, _, _, _, data = rows[offset].split(maxsplit=7)
                peek = f"std__{kind}__Iter__a__T__peeking_next"
                self.assertIn(f"pub fn {peek}<T: Copy + BaTrait_std_marker_Copy + std.Storable>", text)
                tests.extend([
                    f'test "{kind} cursor {start} to {end}" {{',
                    f"    let it: (Vec<u64>, (u64, u64)) = ({data}, ({start}u64, {end}u64))",
                    "    let trace = 0u64",
                ])
                for row in rows[offset:offset + 9]:
                    _, _, _, want, value, front, trace, _ = row.split(maxsplit=7)
                    tests.extend([
                        f"    assert {peek}<u64>(mut it, {{ (x: u64) -> bool => {{",
                        "        trace = trace * 10u64 + x",
                        f"        x == {want}u64",
                        f"    }} }}) == Option<u64>.{value}",
                        f"    assert trace == {trace}u64",
                        f"    assert it.1.0 == {front}u64 && it.1.1 == {end}u64",
                    ])
                tests.append("}")
            (port / "slice_test.blood").write_text("\n".join(tests))
            (port / "map_test.blood").write_text(map_tests(map_rows))
            (port / "contiguous_test.blood").write_text(contiguous_tests(contiguous_rows))
            (port / "text_test.blood").write_text(text_drain_tests(text_rows))

            test = port / "vec_peeking_next_test.blood"
            test.write_text(
                "namespace baport\n"
                + r'''
test "vec into_iter peeking_next direct generic" {
    let hit: Vec<u64> = [1, 2, 3]
    assert std__vec__IntoIter_T__peeking_next<u64>(mut hit, { (x: u64) -> bool => x == 1 }) == Option<u64>.Some(1)
    assert hit.len() == 2
    assert hit[0] == 2

    let miss: Vec<u64> = [4, 5]
    assert std__vec__IntoIter_T__peeking_next<u64>(mut miss, { (x: u64) -> bool => x == 9 }) == Option<u64>.None
    assert miss.len() == 2
    assert miss[0] == 4

    let calls: u64 = 0
    let empty: Vec<u64> = []
    assert std__vec__IntoIter_T__peeking_next<u64>(mut empty, { (x: u64) -> bool => {
        calls += 1
        x == 0
    } }) == Option<u64>.None
    assert calls == 0
}
'''
            )
            native, check = run_native_and_check(port)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=221 executed=221 passed=221 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

            negative_port = root / "negative-port"
            shutil.copytree(port, negative_port, ignore=shutil.ignore_patterns("test-db", "check-db"))
            negative = negative_port / "vec_peeking_next_negative.blood"
            negative.write_text(
                "namespace baport\n"
                + r'''
test "affine vec items stay conservative" {
    let it: Vec<Vec<u8>> = [[1u8]]
    assert std__vec__IntoIter_T__peeking_next<Vec<u8>>(mut it, { (x: Vec<u8>) -> bool => true }) == Option<Vec<u8>>.None
}
'''
            )
            env = os.environ.copy()
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            bad = subprocess.run(
                ["blood", "--db", negative_port / "negative-db", "check", "--json", "--all-errors"],
                cwd=negative_port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertNotEqual(bad.returncode, 0, bad.stdout + bad.stderr)
            self.assertNotEqual(json.loads(bad.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
