import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from tests.fold_witness import streamed

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
CHECKOUT = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", ROOT.parent / "clones" / "itertools"))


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


STANDALONE = r"""
pub struct FilterOk<I, F> { pub iter: I, pub f: F }
impl<I, F, T, E> Iterator for FilterOk<I, F>
where
    I: Iterator<Item = Result<T, E>>,
    F: FnMut(&T) -> bool,
{
    type Item = Result<T, E>;
    fn next(&mut self) -> Option<Self::Item> {
        let f = &mut self.f;
        self.iter.find(|res| match res {
            Ok(t) => f(t),
            _ => true,
        })
    }
}

impl<I, F, T, E> DoubleEndedIterator for FilterOk<I, F>
where
    I: DoubleEndedIterator<Item = Result<T, E>>,
    F: FnMut(&T) -> bool,
{
    fn next_back(&mut self) -> Option<Self::Item> {
        let f = &mut self.f;
        self.iter.rfind(|res| match res {
            Ok(t) => f(t),
            _ => true,
        })
    }
}

pub struct FilterMapOk<I, F> { pub iter: I, pub f: F }
impl<I, F, T, U, E> Iterator for FilterMapOk<I, F>
where
    I: Iterator<Item = Result<T, E>>,
    F: FnMut(T) -> Option<U>,
{
    type Item = Result<U, E>;
    fn next(&mut self) -> Option<Self::Item> {
        let f = &mut self.f;
        self.iter.find_map(|res| match res {
            Ok(t) => f(t).map(Ok),
            Err(e) => Some(Err(e)),
        })
    }
}

impl<I, F, T, U, E> DoubleEndedIterator for FilterMapOk<I, F>
where
    I: DoubleEndedIterator<Item = Result<T, E>>,
    F: FnMut(T) -> Option<U>,
{
    fn next_back(&mut self) -> Option<Self::Item> {
        let f = &mut self.f;
        self.iter.by_ref().rev().find_map(|res| match res {
            Ok(t) => f(t).map(Ok),
            Err(e) => Some(Err(e)),
        })
    }
}

#[derive(Clone, Copy)]
pub struct ScalarStream { pub index: u32 }
impl Iterator for ScalarStream {
    type Item = Result<u32, u32>;
    fn next(&mut self) -> Option<Self::Item> {
        let out = match self.index {
            0 => Some(Err(9)),
            1 => Some(Ok(1)),
            2 => Some(Ok(2)),
            3 => Some(Ok(4)),
            _ => None,
        };
        if out.is_some() { self.index += 1 }
        out
    }
}

#[derive(Clone, Copy)]
pub struct BackStream { pub index: u32 }
impl Iterator for BackStream {
    type Item = Result<u32, u32>;
    fn next(&mut self) -> Option<Self::Item> { None }
}
impl DoubleEndedIterator for BackStream {
    fn next_back(&mut self) -> Option<Self::Item> {
        let out = match self.index {
            0 => Some(Err(8)),
            1 => Some(Ok(5)),
            2 => Some(Ok(3)),
            3 => Some(Ok(1)),
            _ => None,
        };
        if out.is_some() { self.index += 1 }
        out
    }
}

pub struct VecStream { pub index: u32 }
impl Iterator for VecStream {
    type Item = Result<Vec<u8>, u32>;
    fn next(&mut self) -> Option<Self::Item> {
        let out = match self.index {
            0 => Some(Err(9)),
            1 => Some(Ok(vec![1])),
            2 => Some(Ok(vec![2, 2])),
            3 => Some(Ok(vec![3, 3, 3])),
            _ => None,
        };
        if out.is_some() { self.index += 1 }
        out
    }
}

impl DoubleEndedIterator for VecStream {
    fn next_back(&mut self) -> Option<Self::Item> {
        let out = match self.index {
            0 => Some(Ok(vec![3, 3, 3])),
            1 => Some(Ok(vec![2, 2])),
            2 => Some(Ok(vec![1])),
            3 => Some(Err(9)),
            _ => None,
        };
        if out.is_some() { self.index += 1 }
        out
    }
}

pub fn vec_next_back<I, F, T, U, E>(this: &mut FilterMapOk<I, F>) -> Option<Result<U, E>>
where
    I: DoubleEndedIterator<Item = Result<T, E>>,
    F: FnMut(T) -> Option<U>,
{
    this.next_back()
}

pub fn scalar_next<I, F, T, E>(this: &mut FilterOk<I, F>) -> Option<Result<T, E>>
where
    I: Iterator<Item = Result<T, E>>,
    F: FnMut(&T) -> bool,
{
    this.next()
}
pub fn scalar_next_back<I, F, T, E>(this: &mut FilterOk<I, F>) -> Option<Result<T, E>>
where
    I: DoubleEndedIterator<Item = Result<T, E>>,
    F: FnMut(&T) -> bool,
{
    this.next_back()
}
pub fn vec_next<I, F, T, U, E>(this: &mut FilterMapOk<I, F>) -> Option<Result<U, E>>
where
    I: Iterator<Item = Result<T, E>>,
    F: FnMut(T) -> Option<U>,
{
    this.next()
}
"""

ORACLE_TAIL = r"""
fn encode_scalar(value: Option<Result<u32, u32>>) -> u32 {
    match value {
        None => 99,
        Some(Err(e)) => 50 + e,
        Some(Ok(v)) => v,
    }
}
fn encode_vec(value: Option<Result<u32, u32>>) -> u32 {
    match value {
        None => 99,
        Some(Err(e)) => 50 + e,
        Some(Ok(v)) => v,
    }
}
fn main() {
    let mut calls = 0;
    let (a, b, c) = {
        let mut it = FilterOk {
            iter: ScalarStream { index: 0 },
            f: |x: &u32| { calls += 1; *x >= 2 },
        };
        (it.next(), it.next(), it.next())
    };
    println!("{}:{}:{}:{}", encode_scalar(a), encode_scalar(b), encode_scalar(c), calls);
    let mut back_calls = 0;
    let (a, b, c) = {
        let mut it = FilterOk {
            iter: BackStream { index: 0 },
            f: |x: &u32| { back_calls += 1; *x >= 2 },
        };
        (it.next_back(), it.next_back(), it.next_back())
    };
    println!("{}:{}:{}:{}", encode_scalar(a), encode_scalar(b), encode_scalar(c), back_calls);
    let mut map_calls = 0;
    let (a, b, c) = {
        let mut it = FilterMapOk {
            iter: VecStream { index: 0 },
            f: |x: Vec<u8>| {
                map_calls += 1;
                if x.len() >= 2 { Some(x.len() as u32 + map_calls) } else { None }
            },
        };
        (it.next(), it.next(), it.next())
    };
    println!("{}:{}:{}:{}", encode_vec(a), encode_vec(b), encode_vec(c), map_calls);
    let mut reverse_calls = 0;
    let mapper = |x: Vec<u8>| {
        reverse_calls += 1;
        if x.len() >= 2 { Some(x[0] as u32 * 10 + reverse_calls) } else { None }
    };
    let mut it = FilterMapOk { iter: VecStream { index: 0 }, f: mapper };
    let (a, b, c, d) = (it.next_back(), it.next_back(), it.next_back(), it.next_back());
    println!("{}:{}:{}:{}:{}", encode_vec(a), encode_vec(b), encode_vec(c), encode_vec(d), reverse_calls);
}
"""

REAL_ORACLE = r"""
use itertools::Itertools;
struct BackStream { index: u32 }
impl Iterator for BackStream {
    type Item = Result<u32, u32>;
    fn next(&mut self) -> Option<Self::Item> { None }
}
impl DoubleEndedIterator for BackStream {
    fn next_back(&mut self) -> Option<Self::Item> {
        let out = match self.index {
            0 => Some(Err(8)),
            1 => Some(Ok(5)),
            2 => Some(Ok(3)),
            3 => Some(Ok(1)),
            _ => None,
        };
        if out.is_some() { self.index += 1 }
        out
    }
}
fn encode(value: Option<Result<u32, u32>>) -> u32 {
    match value {
        None => 99,
        Some(Err(e)) => 50 + e,
        Some(Ok(v)) => v,
    }
}
fn encode_vec(value: Option<Result<u32, u32>>) -> u32 { encode(value) }
fn reduce(acc: u64, item: Result<u32, u32>) -> u64 {
    acc * 100 + u64::from(encode(Some(item)))
}
fn main() {
    let input = vec![Err(9), Ok(1), Ok(2), Ok(4)];
    let mut calls = 0;
    let (a, b, c) = {
        let mut it = input.into_iter().filter_ok(|x| { calls += 1; *x >= 2 });
        (it.next(), it.next(), it.next())
    };
    println!("{}:{}:{}:{}", encode(a), encode(b), encode(c), calls);
    let mut back_calls = 0;
    let (a, b, c) = {
        let mut it = BackStream { index: 0 }.filter_ok(|x| { back_calls += 1; *x >= 2 });
        (it.next_back(), it.next_back(), it.next_back())
    };
    println!("{}:{}:{}:{}", encode(a), encode(b), encode(c), back_calls);
    let input = vec![Err(9), Ok(vec![1u8]), Ok(vec![2, 2]), Ok(vec![3, 3, 3])];
    let mut map_calls = 0;
    let (a, b, c) = {
        let mut it = input.into_iter().filter_map_ok(|x| {
            map_calls += 1;
            if x.len() >= 2 { Some(x.len() as u32 + map_calls) } else { None }
        });
        (it.next(), it.next(), it.next())
    };
    println!("{}:{}:{}:{}", encode_vec(a), encode_vec(b), encode_vec(c), map_calls);
    let mut reverse_calls = 0;
    let mapper = |x: Vec<u8>| {
        reverse_calls += 1;
        if x.len() >= 2 { Some(x[0] as u32 * 10 + reverse_calls) } else { None }
    };
    let input = vec![Err(9), Ok(vec![1u8]), Ok(vec![2, 2]), Ok(vec![3, 3, 3])];
    let mut it = input.into_iter().filter_map_ok(mapper);
    let (a, b, c, d) = (it.next_back(), it.next_back(), it.next_back(), it.next_back());
    println!("{}:{}:{}:{}:{}", encode_vec(a), encode_vec(b), encode_vec(c), encode_vec(d), reverse_calls);
    for index in 0..=4 {
        let values = vec![Err(9), Ok(1), Ok(2), Ok(4)];
        let forward = values.into_iter().skip(index).filter_ok(|x| *x >= 2).fold(7, reduce);
        let reverse = BackStream { index: index as u32 }.filter_ok(|x| *x >= 2).rfold(7, reduce);
        let values = vec![Err(9), Ok(vec![1u8]), Ok(vec![2, 2]), Ok(vec![3, 3, 3])];
        let mut calls = 0;
        let mapped = values.clone().into_iter().skip(index).filter_map_ok(|x| {
            calls += 1;
            (x.len() >= 2).then(|| x.len() as u32 + calls)
        }).fold(7, reduce);
        let mut calls = 0;
        let reversed = values.into_iter().take(4 - index).filter_map_ok(|x| {
            calls += 1;
            (x.len() >= 2).then(|| x[0] as u32 * 10 + calls)
        }).rfold(7, reduce);
        println!("{forward}:{reverse}:{mapped}:{reversed}");
    }
}
"""


class FilterResultNext(unittest.TestCase):
    def translate(self, root, source):
        src = root / "fixture.rs"
        port = root / "port"
        src.write_text(source)
        translated = subprocess.run(CLI + [src, port], capture_output=True, text=True)
        self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
        return port, json.loads((port / "translation.json").read_text())

    def test_filtered_reductions_preserve_dispatch_through_forwarders(self):
        source = r"""
pub struct Source<I> {
    pub iter: I,
}
pub fn sum<I: Iterator<Item = u32>, G: FnMut(u32, u32) -> u32>(
    s: Source<I>,
    init: u32,
    f: G,
) -> u32 {
    s.iter.filter(|v| *v != 2).fold(init, f)
}
pub fn reverse<I: DoubleEndedIterator<Item = u32>, G: FnMut(u32, u32) -> u32>(
    s: Source<I>,
    init: u32,
    f: G,
) -> u32 {
    s.iter
        .filter_map(|v| if v == 2 { None } else { Some(v) })
        .rfold(init, f)
}
pub struct Basic {
    pub pos: u32,
}
impl Iterator for Basic {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.pos >= 3 {
            return None;
        }
        self.pos += 1;
        Some(self.pos)
    }
}
impl DoubleEndedIterator for Basic {
    fn next_back(&mut self) -> Option<u32> {
        if self.pos >= 3 {
            return None;
        }
        self.pos += 1;
        Some(4 - self.pos)
    }
}
pub struct Special {
    pub pos: u32,
}
impl Iterator for Special {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        None
    }
    fn fold<B, F: FnMut(B, u32) -> B>(self, init: B, mut f: F) -> B {
        f(init, 8)
    }
}
impl DoubleEndedIterator for Special {
    fn next_back(&mut self) -> Option<u32> {
        None
    }
    fn rfold<B, F: FnMut(B, u32) -> B>(self, init: B, mut f: F) -> B {
        f(init, 9)
    }
}
pub struct Fused<I> { iter: std::iter::Fuse<I> }
pub fn fused<I: Iterator<Item = u32>>(s: Fused<I>, init: u32) -> u32 {
    s.iter.fold(init, |a, x| a * 10 + x)
}
pub fn fused_forward<I: Iterator<Item = u32>>(s: Fused<I>) -> u32 {
    fused(s, 7)
}
pub fn fused_call() -> u32 {
    fused_forward(Fused { iter: Basic { pos: 0 }.fuse() })
}
pub fn fused_empty() -> u32 {
    fused_forward(Fused { iter: Empty.fuse() })
}
pub fn fused_override() -> u32 {
    fused_forward(Fused { iter: Special { pos: 0 }.fuse() })
}
pub fn mapped<I: Iterator<Item = u32>, G: FnMut(u32, u32) -> u32>(
    s: Source<I>, init: u32, f: G,
) -> u32 {
    s.iter.map(|v| v + 1).fold(init, f)
}
pub fn reduce_map<I: Iterator<Item = u32>>(s: Source<I>) -> u32 {
    mapped(s, 7, |a, x| a * 10 + x)
}
pub fn forward<I: Iterator<Item = u32>>(s: Source<I>) -> u32 {
    sum(s, 7, |a, x| a * 10 + x)
}
pub fn backward<I: DoubleEndedIterator<Item = u32>>(s: Source<I>) -> u32 {
    reverse(s, 7, |a, x| a * 10 + x)
}
pub struct Empty;
impl Iterator for Empty {
    type Item = u32;
    fn next(&mut self) -> Option<u32> { None }
}
impl DoubleEndedIterator for Empty {
    fn next_back(&mut self) -> Option<u32> { None }
}
pub fn empty() -> u32 { forward(Source { iter: Empty }) }
pub fn empty_back() -> u32 { backward(Source { iter: Empty }) }
pub struct CustomFilter;
impl Iterator for CustomFilter {
    type Item = u32;
    fn next(&mut self) -> Option<u32> { None }
    fn map<B, F: FnMut(u32) -> B>(self, _: F) -> std::iter::Map<Self, F> {
        panic!("custom map")
    }
    fn filter<P: FnMut(&u32) -> bool>(self, _: P) -> std::iter::Filter<Self, P> {
        panic!("custom filter")
    }
}
pub fn call() -> u32 { forward(Source { iter: Basic { pos: 0 } }) }
pub fn back() -> u32 { backward(Source { iter: Basic { pos: 0 } }) }
pub fn custom() -> u32 { forward(Source { iter: Special { pos: 0 } }) }
pub fn overridden() -> u32 { backward(Source { iter: Special { pos: 0 } }) }
pub fn indirect() -> u32 { custom() }
pub fn trap() -> u32 { forward(Source { iter: CustomFilter }) }
pub fn map_trap() -> u32 { reduce_map(Source { iter: CustomFilter }) }
pub fn map_call() -> u32 { reduce_map(Source { iter: Basic { pos: 0 } }) }
pub fn map_empty() -> u32 { reduce_map(Source { iter: Empty }) }
pub fn map_custom() -> u32 { reduce_map(Source { iter: Special { pos: 0 } }) }
"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "dispatch.rs"
            oracle.write_text(source + """
fn main() {
    assert_eq!(empty(), 7);
    assert_eq!(empty_back(), 7);
    assert_eq!(call(), 713);
    assert_eq!(back(), 731);
    assert_eq!(custom(), 78);
    assert_eq!(overridden(), 79);
    assert_eq!(indirect(), 78);
    assert!(std::panic::catch_unwind(trap).is_err());
    assert!(std::panic::catch_unwind(map_trap).is_err());
    assert_eq!(map_call(), 7234);
    assert_eq!(map_empty(), 7);
    assert_eq!(map_custom(), 79);
    assert_eq!(fused_call(), 7123);
    assert_eq!(fused_empty(), 7);
    assert_eq!(fused_override(), 78);
}
""")
            binary = root / "dispatch"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", oracle, "-o", binary], check=True)
            output = subprocess.run([binary], capture_output=True, text=True, check=True)
            self.assertIn("custom filter", output.stderr)
            port, report = self.translate(root, source)
            items = {item["name"]: item for item in report["functions"]}
            for name in ("custom", "indirect", "map_custom"):
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["overridden"]["todo"], "concrete trait witness")
            self.assertEqual(items["fused_override"]["todo"], "concrete trait witness")
            self.assertEqual(items["map_trap"]["todo"], "blocked by reduce_map__CustomFilter")
            self.assertEqual(items["trap"]["todo"], "blocked by forward__CustomFilter")
            self.assertEqual(
                {item["name"]: item["todo"] for item in report["instances"]},
                {"forward__Empty": None, "backward__Empty": None,
                 "fused__Empty": None, "fused_forward__Empty": None,
                 "reduce_map__Empty": None, "reduce_map__CustomFilter": "concrete trait witness",
                 "forward__CustomFilter": "concrete trait witness"},
            )
            test = port / "dispatch_test.blood"
            test.write_text("""namespace baport

priv fn start() -> Source<Basic> { Source<Basic> { iter: Basic { pos: 0 } } }

priv fn no_items() -> Fused<Empty> {
    Fused<Empty> { iter: Ext_std__iter__Fuse<Empty> { iter: .Some(Empty {}) } }
}

test "filtered reductions check both the constructor and the reduction" {
    let cursor = Fused<Basic> { iter: Ext_std__iter__Fuse<Basic> { iter: .Some(Basic { pos: 0 }) } }
    assert fused<Basic>(move cursor, 7) == 7123
    assert fused<Empty>(move no_items(), 7) == 7
    assert fused__Empty(move no_items(), 7) == 7
    assert fused_forward<Empty>(move no_items()) == 7
    assert fused_forward__Empty(move no_items()) == 7
    assert fused_call() == 7123
    assert fused_empty() == 7
    assert sum<Basic>(move start(), 7, { (a: u32, x: u32) -> u32 => a * 10 + x }) == 713
    assert reverse<Basic>(move start(), 7, { (a: u32, x: u32) -> u32 => a * 10 + x }) == 731
    assert forward<Basic>(move start()) == 713
    assert backward<Basic>(move start()) == 731
    assert forward<Empty>(move Source<Empty> { iter: Empty {} }) == 7
    assert backward<Empty>(move Source<Empty> { iter: Empty {} }) == 7
    assert forward__Empty(move Source<Empty> { iter: Empty {} }) == 7
    assert backward__Empty(move Source<Empty> { iter: Empty {} }) == 7
    assert empty() == 7
    assert empty_back() == 7
    assert mapped<Basic>(move start(), 7, { (a: u32, x: u32) -> u32 => a * 10 + x }) == 7234
    assert reduce_map<Basic>(move start()) == 7234
    assert reduce_map__Empty(move Source<Empty> { iter: Empty {} }) == 7
    assert map_call() == 7234
    assert map_empty() == 7
    assert call() == 713
    assert back() == 731
    assert custom() == 78
    assert indirect() == 78
    assert map_custom() == 79
}
""")
            native, check = run_native_and_check(port, test)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertTrue(json.loads(check.stdout)["ok"])
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)

    def test_field_find_checks_the_concrete_override_through_forwarders(self):
        source = r"""
pub struct Cursor<I> { pub iter: I }
pub fn first<I: Iterator<Item = u32>>(state: &mut Cursor<I>) -> Option<u32> {
    state.iter.find(|x| *x > 2)
}
pub fn forward<I: Iterator<Item = u32>>(state: &mut Cursor<I>) -> Option<u32> {
    first(state)
}
pub struct Normal { pub pos: u32 }
impl Iterator for Normal {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        self.pos += 1;
        Some(self.pos)
    }
}
pub struct Custom { pub pos: u32, pub calls: u32 }
impl Iterator for Custom {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        self.pos += 1;
        Some(self.pos)
    }
    fn find<P: FnMut(&u32) -> bool>(&mut self, mut f: P) -> Option<u32> {
        self.calls += 1;
        loop {
            let value = self.next()?;
            if f(&value) { return Some(value) }
        }
    }
}
pub fn normal() -> Option<u32> {
    forward(&mut Cursor { iter: Normal { pos: 0 } })
}
pub fn custom() -> u32 {
    let mut cursor = Cursor { iter: Custom { pos: 0, calls: 0 } };
    let _ = forward(&mut cursor);
    cursor.iter.calls
}
pub fn indirect() -> u32 { custom() }
"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "dispatch.rs"
            oracle.write_text(source + """
fn main() {
    assert_eq!(normal(), Some(3));
    assert_eq!(custom(), 1);
    assert_eq!(indirect(), 1);
}
""")
            binary = root / "dispatch"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", oracle, "-o", binary], check=True)
            subprocess.run([binary], check=True)
            port, report = self.translate(root, source)
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["custom"]["todo"], "concrete trait witness")
            self.assertEqual(items["indirect"]["todo"], "blocked by custom")
            test = port / "dispatch_test.blood"
            test.write_text("""namespace baport

test "default find polls the same field through a forwarder" {
    let cursor = Cursor { iter: Normal { pos: 0u32 } }
    assert first<Normal>(mut cursor) == Option<u32>.Some(3)
    assert cursor.iter.pos == 3
    assert forward<Normal>(mut cursor) == Option<u32>.Some(4)
    assert cursor.iter.pos == 4
    assert normal() == Option<u32>.Some(3)
}
""")
            native, check = run_native_and_check(port, test)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)

    def test_standalone_direct_generic_state_and_affine_items(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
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
            self.assertEqual(oracle.stdout.strip().splitlines(), ["59:2:4:3", "58:5:3:2", "59:4:6:3", "31:22:59:99:3"])

            port, report = self.translate(root, STANDALONE)
            items = {item["name"]: item for item in report["functions"]}
            for name in ("FilterOk_I__F__next", "FilterMapOk_I__F__next", "scalar_next", "scalar_next_back", "vec_next", "vec_next_back", "FilterMapOk_I__F__next_back"):
                self.assertIsNone(items[name]["todo"], name)
            generated = (port / "port.blood").read_text()
            self.assertIn("F: Copy + BaFnMutR<T, bool>", generated)
            self.assertIn("F: BaFnMutV<T, Option<U>>", generated)
            self.assertIn("mut this: FilterOk<I, F>", generated)
            self.assertIn("mut this: FilterMapOk<I, F>", generated)

            test = port / "filter_result_test.blood"
            test.write_text(r"""namespace baport

@derive(Copy)
pub struct Pred { calls: u32 }
impl BaFnMutR<u32, bool> for Pred {
    fn invoke(mut this: Self, x: u32) -> bool {
        this.calls += 1
        x >= 2
    }
}
pub struct ReverseMapper { calls: u32 }
impl BaFnMutV<Vec<u8>, Option<u32>> for ReverseMapper {
    fn invoke(mut this: Self, move xs: Vec<u8>) -> Option<u32> {
        this.calls += 1
        if xs.len() >= 2u64 {
            Option<u32>.Some(xs[0].to_u32() * 10 + this.calls)
        } else {
            Option<u32>.None
        }
    }
}
pub struct Mapper { calls: u32 }
impl BaFnMutV<Vec<u8>, Option<u32>> for Mapper {
    fn invoke(mut this: Self, move xs: Vec<u8>) -> Option<u32> {
        this.calls += 1
        if xs.len() >= 2u64 {
            Option<u32>.Some(xs.len().to_u32() + this.calls)
        } else {
            Option<u32>.None
        }
    }
}
priv fn encode_scalar(value: Option<std.Result<u32, u32>>) -> u32 {
    match value { .None => 99, .Some(.Err(e)) => 50 + e, .Some(.Ok(v)) => v }
}

test "filter result next keeps mutable callback state and owned payloads" {
    let scalar = FilterOk { iter: ScalarStream { index: 0 }, f: Pred { calls: 0 } }
    assert encode_scalar(FilterOk_I__F__next<ScalarStream, Pred, u32, u32>(mut scalar)) == 59
    assert scalar.f.calls == 0
    assert encode_scalar(scalar_next<ScalarStream, Pred, u32, u32>(mut scalar)) == 2
    assert scalar.f.calls == 2
    assert encode_scalar(FilterOk_I__F__next<ScalarStream, Pred, u32, u32>(mut scalar)) == 4
    assert scalar.f.calls == 3

    let back = FilterOk { iter: BackStream { index: 0 }, f: Pred { calls: 0 } }
    assert encode_scalar(FilterOk_I__F__next_back<BackStream, Pred, u32, u32>(mut back)) == 58
    assert back.f.calls == 0
    assert encode_scalar(scalar_next_back<BackStream, Pred, u32, u32>(mut back)) == 5
    assert back.f.calls == 1
    assert encode_scalar(FilterOk_I__F__next_back<BackStream, Pred, u32, u32>(mut back)) == 3
    assert back.f.calls == 2

    let vec_it = FilterMapOk { iter: VecStream { index: 0 }, f: Mapper { calls: 0 } }
    assert encode_scalar(FilterMapOk_I__F__next<VecStream, Mapper, Vec<u8>, u32, u32>(mut vec_it)) == 59
    assert vec_it.f.calls == 0
    assert encode_scalar(vec_next<VecStream, Mapper, Vec<u8>, u32, u32>(mut vec_it)) == 4
    assert vec_it.f.calls == 2
    assert encode_scalar(FilterMapOk_I__F__next<VecStream, Mapper, Vec<u8>, u32, u32>(mut vec_it)) == 6
    assert vec_it.f.calls == 3

    let reverse = FilterMapOk { iter: VecStream { index: 0 }, f: ReverseMapper { calls: 0 } }
    assert encode_scalar(FilterMapOk_I__F__next_back<VecStream, ReverseMapper, Vec<u8>, u32, u32>(mut reverse)) == 31
    assert reverse.f.calls == 1
    assert encode_scalar(vec_next_back<VecStream, ReverseMapper, Vec<u8>, u32, u32>(mut reverse)) == 22
    assert reverse.f.calls == 2
    assert encode_scalar(FilterMapOk_I__F__next_back<VecStream, ReverseMapper, Vec<u8>, u32, u32>(mut reverse)) == 59
    assert reverse.f.calls == 3
    assert encode_scalar(FilterMapOk_I__F__next_back<VecStream, ReverseMapper, Vec<u8>, u32, u32>(mut reverse)) == 99
    assert reverse.f.calls == 3
}
""")
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_filter_result_next_direct_generic(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="oracle"\nversion="0.1.0"\nedition="2024"\n[dependencies]\n'
                f'itertools={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            (root / "oracle/src/main.rs").write_text(REAL_ORACLE)
            oracle_build = subprocess.run(["cargo", "run", "--quiet", "--manifest-path", root / "oracle/Cargo.toml"], capture_output=True, text=True)
            self.assertEqual(oracle_build.returncode, 0, oracle_build.stdout + oracle_build.stderr)
            results = oracle_build.stdout.strip().splitlines()
            self.assertEqual(len(results), 9)
            self.assertEqual(results[:4], ["59:2:4:3", "58:5:3:2", "59:4:6:3", "31:22:59:99:3"])

            port = root / "port"
            translated = subprocess.run(
                CLI + [CHECKOUT / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["adaptors__FilterOk_I__F__next"]["todo"])
            self.assertIsNone(items["adaptors__FilterOk_I__F__next_back"]["todo"])
            self.assertIsNone(items["adaptors__FilterMapOk_I__F__next"]["todo"])
            self.assertIsNone(items["adaptors__FilterMapOk_I__F__next_back"]["todo"])

            folds = [
                ("FilterOk", "fold", "ScalarStream", "Pred", "u32, u32"),
                ("FilterOk", "rfold", "ScalarStream", "Pred", "u32, u32"),
                ("FilterMapOk", "fold", "VecStream", "Mapper", "Vec<u8>, u32, u32"),
                ("FilterMapOk", "rfold", "VecStream", "ReverseMapper", "Vec<u8>, u32, u32"),
            ]
            cases = []
            for index, line in enumerate(results[4:]):
                for (owner, method, stream, mapper, types), expected in zip(
                    folds, line.split(":"), strict=True
                ):
                    symbol = f"adaptors__{owner}_I__F__{method}"
                    self.assertIsNone(items[symbol]["todo"])
                    params = f"{stream}, {mapper}, {types}"
                    constructor = "filter_ok" if owner == "FilterOk" else "filter_map_ok"
                    cases.append(
                        f'test "{owner} {method} from {index}" {{\n'
                        f"    let cursor = {constructor}<{params}>(move {stream} {{ index: {index} }}, "
                        f"move {mapper} {{ calls: 0 }})\n"
                        f"    assert {symbol}<{params}, u64>(move cursor, 7u64, "
                        "{ (move acc: u64, move item: std.Result<u32, u32>) -> u64 => "
                        "acc * 100u64 + encode(Option<std.Result<u32, u32>>.Some(item)).to_u64() }"
                        f") == {int(expected)}u64\n}}"
                    )

            test = port / "itertools_filter_result_test.blood"
            test.write_text(r'''namespace baport

@derive(Copy)
pub struct ScalarStream { index: u32 }
impl BaTrait_std_iter_Iterator<std.Result<u32, u32>> for ScalarStream {
    fn all_G(mut arg0: Self, arg1: (move std.Result<u32, u32>) -> bool) -> bool { loop { match BaTrait_std_iter_Iterator.next(mut arg0) { .Some(v) => { if !arg1(move v) { return false } }, .None => return true } } }

    fn next(mut this: ScalarStream) -> Option<std.Result<u32, u32>> {
        let out: Option<std.Result<u32, u32>> = match this.index {
            0 => Option<std.Result<u32, u32>>.Some(std.Result<u32, u32>.Err(9)),
            1 => Option<std.Result<u32, u32>>.Some(std.Result<u32, u32>.Ok(1)),
            2 => Option<std.Result<u32, u32>>.Some(std.Result<u32, u32>.Ok(2)),
            3 => Option<std.Result<u32, u32>>.Some(std.Result<u32, u32>.Ok(4)),
            _ => Option<std.Result<u32, u32>>.None,
        }
        if out.is_some() { this.index += 1 }
        out
    }
    fn count(move this: ScalarStream) -> u64 { assert false }
    fn item_clone(arg0: std.Result<u32, u32>) -> std.Result<u32, u32> { arg0 }
    fn item_cmp(arg0: std.Result<u32, u32>, arg1: std.Result<u32, u32>) -> Ext_std__cmp__Ordering { assert false }
    fn item_collect_Vec_Self_Item_(move this: ScalarStream) -> Vec<std.Result<u32, u32>> { assert false }
    fn item_eq(arg0: std.Result<u32, u32>, arg1: std.Result<u32, u32>) -> bool { assert false }
    fn item_lt(arg0: std.Result<u32, u32>, arg1: std.Result<u32, u32>) -> bool { assert false }
    fn item_ne(arg0: std.Result<u32, u32>, arg1: std.Result<u32, u32>) -> bool { assert false }
    fn last(move this: ScalarStream) -> Option<std.Result<u32, u32>> { assert false }
    fn nth(mut this: ScalarStream, move at: u64) -> Option<std.Result<u32, u32>> { assert false }
    fn size_hint(this: ScalarStream) -> (u64, Option<u64>) { (0u64, Option<u64>.None) }
}
pub struct VecStream { index: u32 }
impl BaTrait_std_iter_Iterator<std.Result<Vec<u8>, u32>> for VecStream {
    fn all_G(mut arg0: Self, arg1: (move std.Result<Vec<u8>, u32>) -> bool) -> bool { loop { match BaTrait_std_iter_Iterator.next(mut arg0) { .Some(v) => { if !arg1(move v) { return false } }, .None => return true } } }

    fn next(mut this: VecStream) -> Option<std.Result<Vec<u8>, u32>> {
        let out: Option<std.Result<Vec<u8>, u32>> = match this.index {
            0 => Option<std.Result<Vec<u8>, u32>>.Some(std.Result<Vec<u8>, u32>.Err(9)),
            1 => Option<std.Result<Vec<u8>, u32>>.Some(std.Result<Vec<u8>, u32>.Ok([1u8].to_vec())),
            2 => Option<std.Result<Vec<u8>, u32>>.Some(std.Result<Vec<u8>, u32>.Ok([2u8, 2u8].to_vec())),
            3 => Option<std.Result<Vec<u8>, u32>>.Some(std.Result<Vec<u8>, u32>.Ok([3u8, 3u8, 3u8].to_vec())),
            _ => Option<std.Result<Vec<u8>, u32>>.None,
        }
        if out.is_some() { this.index += 1 }
        out
    }
    fn count(move this: VecStream) -> u64 { assert false }
    fn item_clone(arg0: std.Result<Vec<u8>, u32>) -> std.Result<Vec<u8>, u32> { arg0.clone() }
    fn item_cmp(arg0: std.Result<Vec<u8>, u32>, arg1: std.Result<Vec<u8>, u32>) -> Ext_std__cmp__Ordering { assert false }
    fn item_collect_Vec_Self_Item_(move this: VecStream) -> Vec<std.Result<Vec<u8>, u32>> { assert false }
    fn item_eq(arg0: std.Result<Vec<u8>, u32>, arg1: std.Result<Vec<u8>, u32>) -> bool { assert false }
    fn item_lt(arg0: std.Result<Vec<u8>, u32>, arg1: std.Result<Vec<u8>, u32>) -> bool { assert false }
    fn item_ne(arg0: std.Result<Vec<u8>, u32>, arg1: std.Result<Vec<u8>, u32>) -> bool { assert false }
    fn last(move this: VecStream) -> Option<std.Result<Vec<u8>, u32>> { assert false }
    fn nth(mut this: VecStream, move at: u64) -> Option<std.Result<Vec<u8>, u32>> { assert false }
    fn size_hint(this: VecStream) -> (u64, Option<u64>) { (0u64, Option<u64>.None) }
}
''' + streamed("ScalarStream", "std.Result<u32, u32>") + streamed("VecStream", "std.Result<Vec<u8>, u32>") + r'''
impl BaTrait_std_iter_DoubleEndedIterator<std.Result<Vec<u8>, u32>> for VecStream {
    fn next_back(mut this: VecStream) -> Option<std.Result<Vec<u8>, u32>> {
        let out: Option<std.Result<Vec<u8>, u32>> = match this.index {
            0 => Option<std.Result<Vec<u8>, u32>>.Some(std.Result<Vec<u8>, u32>.Ok([3u8, 3u8, 3u8].to_vec())),
            1 => Option<std.Result<Vec<u8>, u32>>.Some(std.Result<Vec<u8>, u32>.Ok([2u8, 2u8].to_vec())),
            2 => Option<std.Result<Vec<u8>, u32>>.Some(std.Result<Vec<u8>, u32>.Ok([1u8].to_vec())),
            3 => Option<std.Result<Vec<u8>, u32>>.Some(std.Result<Vec<u8>, u32>.Err(9)),
            _ => Option<std.Result<Vec<u8>, u32>>.None,
        }
        if out.is_some() { this.index += 1 }
        out
    }
    fn nth_back(mut this: VecStream, move at: u64) -> Option<std.Result<Vec<u8>, u32>> { assert false }
}
impl BaTrait_std_iter_DoubleEndedIterator<std.Result<u32, u32>> for ScalarStream {
    fn next_back(mut this: ScalarStream) -> Option<std.Result<u32, u32>> {
        let out: Option<std.Result<u32, u32>> = match this.index {
            0 => Option<std.Result<u32, u32>>.Some(std.Result<u32, u32>.Err(8)),
            1 => Option<std.Result<u32, u32>>.Some(std.Result<u32, u32>.Ok(5)),
            2 => Option<std.Result<u32, u32>>.Some(std.Result<u32, u32>.Ok(3)),
            3 => Option<std.Result<u32, u32>>.Some(std.Result<u32, u32>.Ok(1)),
            _ => Option<std.Result<u32, u32>>.None,
        }
        if out.is_some() { this.index += 1 }
        out
    }
    fn nth_back(mut this: ScalarStream, move at: u64) -> Option<std.Result<u32, u32>> { assert false }
}
@derive(Copy)
pub struct Pred { calls: u32 }
impl BaFnMutR<u32, bool> for Pred {
    fn invoke(mut this: Self, x: u32) -> bool {
        this.calls += 1
        x >= 2
    }
}
pub struct ReverseMapper { calls: u32 }
impl BaFnMutV<Vec<u8>, Option<u32>> for ReverseMapper {
    fn invoke(mut this: Self, move xs: Vec<u8>) -> Option<u32> {
        this.calls += 1
        if xs.len() >= 2u64 {
            Option<u32>.Some(xs[0].to_u32() * 10 + this.calls)
        } else {
            Option<u32>.None
        }
    }
}
pub struct Mapper { calls: u32 }
impl BaFnMutV<Vec<u8>, Option<u32>> for Mapper {
    fn invoke(mut this: Self, move xs: Vec<u8>) -> Option<u32> {
        this.calls += 1
        if xs.len() >= 2u64 {
            Option<u32>.Some(xs.len().to_u32() + this.calls)
        } else {
            Option<u32>.None
        }
    }
}
priv fn encode(value: Option<std.Result<u32, u32>>) -> u32 {
    match value { .None => 99, .Some(.Err(e)) => 50 + e, .Some(.Ok(v)) => v }
}

test "real itertools filter_ok and filter_map_ok next" {
    let scalar = filter_ok<ScalarStream, Pred, u32, u32>(move ScalarStream { index: 0 }, move Pred { calls: 0 })
    assert encode(adaptors__FilterOk_I__F__next<ScalarStream, Pred, u32, u32>(mut scalar)) == 59
    assert scalar.f.calls == 0
    assert encode(adaptors__FilterOk_I__F__next<ScalarStream, Pred, u32, u32>(mut scalar)) == 2
    assert scalar.f.calls == 2
    assert encode(adaptors__FilterOk_I__F__next<ScalarStream, Pred, u32, u32>(mut scalar)) == 4
    assert scalar.f.calls == 3

    let back = filter_ok<ScalarStream, Pred, u32, u32>(move ScalarStream { index: 0 }, move Pred { calls: 0 })
    assert encode(adaptors__FilterOk_I__F__next_back<ScalarStream, Pred, u32, u32>(mut back)) == 58
    assert back.f.calls == 0
    assert encode(adaptors__FilterOk_I__F__next_back<ScalarStream, Pred, u32, u32>(mut back)) == 5
    assert back.f.calls == 1
    assert encode(adaptors__FilterOk_I__F__next_back<ScalarStream, Pred, u32, u32>(mut back)) == 3
    assert back.f.calls == 2

    let vec_it = filter_map_ok<VecStream, Mapper, Vec<u8>, u32, u32>(move VecStream { index: 0 }, move Mapper { calls: 0 })
    assert encode(adaptors__FilterMapOk_I__F__next<VecStream, Mapper, Vec<u8>, u32, u32>(mut vec_it)) == 59
    assert vec_it.f.calls == 0
    assert encode(adaptors__FilterMapOk_I__F__next<VecStream, Mapper, Vec<u8>, u32, u32>(mut vec_it)) == 4
    assert vec_it.f.calls == 2
    assert encode(adaptors__FilterMapOk_I__F__next<VecStream, Mapper, Vec<u8>, u32, u32>(mut vec_it)) == 6
    assert vec_it.f.calls == 3

    let reverse = filter_map_ok<VecStream, ReverseMapper, Vec<u8>, u32, u32>(move VecStream { index: 0 }, move ReverseMapper { calls: 0 })
    assert encode(adaptors__FilterMapOk_I__F__next_back<VecStream, ReverseMapper, Vec<u8>, u32, u32>(mut reverse)) == 31
    assert reverse.f.calls == 1
    assert encode(adaptors__FilterMapOk_I__F__next_back<VecStream, ReverseMapper, Vec<u8>, u32, u32>(mut reverse)) == 22
    assert reverse.f.calls == 2
    assert encode(adaptors__FilterMapOk_I__F__next_back<VecStream, ReverseMapper, Vec<u8>, u32, u32>(mut reverse)) == 59
    assert reverse.f.calls == 3
    assert encode(adaptors__FilterMapOk_I__F__next_back<VecStream, ReverseMapper, Vec<u8>, u32, u32>(mut reverse)) == 99
    assert reverse.f.calls == 3
}
''' + "\n".join(cases))
            native, check = run_native_and_check(port, test)
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=21 executed=21 passed=21 failed=0 skipped=0 refused=0", native.stdout)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertTrue(json.loads(check.stdout)["ok"])
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
