"""Private, iteratively drained chains and owned iterator forwarding."""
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
NIGHTLY = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

SOURCE = r"""
#![allow(dead_code, unused_mut)]
pub struct Pile<A> { first: Option<Box<Link<A>>> }
struct Link<A> { rest: Option<Box<Link<A>>>, item: A }
impl<A> Drop for Pile<A> {
    fn drop(&mut self) {
        let mut slot = self.first.take();
        while let Some(mut old) = slot { slot = old.rest.take(); }
    }
}
impl<A> Pile<A> {
    pub fn empty() -> Self { Self { first: None } }
    pub fn any(&self) -> bool { self.first.is_some() }
    pub fn put(&mut self, item: A) {
        let cell = Box::new(Link { rest: self.first.take(), item });
        self.first = Some(cell);
    }
    pub fn pull(&mut self) -> Result<A, &str> {
        match self.first.take() {
            Some(cell) => { self.first = cell.rest; Ok(cell.item) }
            None => Err("vacant"),
        }
    }
    pub fn consume(self) -> Readout<A> { Readout(self) }
}
pub struct Readout<A>(Pile<A>);
impl<A> Iterator for Readout<A> {
    type Item = A;
    fn next(&mut self) -> Option<A> { self.0.pull().ok() }
}
pub fn mix<A: Copy + std::ops::BitXor<Output=A>>(x: A, y: A) -> A {
    let mut p = Pile::empty();
    p.put(x);
    p.put(y);
    let mut it = p.consume();
    it.next().unwrap() ^ it.next().unwrap()
}
pub fn caller(x: u32) -> u32 { mix(x, 43) }
pub fn text(s: String) -> String {
    let mut p = Pile::empty();
    p.put(s);
    p.pull().unwrap()
}
pub fn observe(log: &mut u32, v: u32) -> u32 {
    *log = *log * 10 + v;
    v
}
pub fn ordered() -> u32 {
    let mut p = Pile::empty();
    let mut log = 0;
    p.put(observe(&mut log, 3));
    p.put(observe(&mut log, 7));
    let mut it = p.consume();
    log * 100 + it.next().unwrap() * 10 + it.next().unwrap()
}
pub fn inline(p: &mut Pile<u32>, item: u32) {
    p.first = Some(Box::new(Link { item, rest: p.first.take() }));
}
pub fn pull_or_log(p: &mut Pile<u32>, log: &mut u32) -> u32 {
    match p.first.take() {
        None => observe(log, 6),
        Some(link) => { p.first = link.rest; link.item }
    }
}

fn mismatch(x: &mut Pile<u32>, y: &mut Pile<u32>, item: u32) {
    let cell = Box::new(Link { rest: y.first.take(), item });
    x.first = Some(cell);
}
fn misplaced(x: &mut Pile<u32>, y: &mut Pile<u32>) -> u32 {
    match x.first.take() {
        Some(cell) => { y.first = cell.rest; cell.item }
        None => 0,
    }
}
fn interrupted(p: &mut Pile<u32>, n: u32) {
    let cell = Box::new(Link { rest: p.first.take(), item: 20 / n });
    p.first = Some(cell);
}
fn bypass(p: &mut Pile<u32>) { p.first = None; }
fn escaped(p: &mut Pile<u32>) -> Option<Box<Link<u32>>> { p.first.take() }
fn indirect(p: &Box<Pile<u32>>) -> bool { p.first.is_some() }
fn captured(p: &mut Pile<u32>) -> bool { (0..3).any(|_| p.first.take().is_some()) }
fn borrowed(p: &Pile<u32>) -> Option<&u32> {
    match p.first.as_ref() { Some(link) => Some(&link.item), None => None }
}
fn destructured(p: &Pile<u32>) -> bool { let Pile { first } = p; first.is_some() }
fn conditional(p: &mut Pile<u32>) -> u32 {
    match p.first.take() {
        Some(cell) if cell.item > 0 => { p.first = cell.rest; cell.item }
        _ => 0,
    }
}
struct Loud;
impl Drop for Loud { fn drop(&mut self) { panic!("observed") } }
fn observe_drop() { let mut p = Pile::empty(); p.put(Loud); }
struct Flush<T> { one: Option<Box<Link<T>>> }
impl<T> Drop for Flush<T> {
    fn drop(&mut self) {
        let mut saved = self.one.take();
        while let Some(mut prev) = saved { saved = prev.rest.take(); println!("observed"); }
    }
}
fn noisy() -> Flush<u32> { Flush { one: None } }
struct Trace<T> { again: Option<Box<Trace<T>>>, payload: T }
impl<T> Drop for Trace<T> { fn drop(&mut self) { panic!("observed"); } }
struct Watch<T> { first: Option<Box<Trace<T>>> }
impl<T> Drop for Watch<T> {
    fn drop(&mut self) {
        let mut saved = self.first.take();
        while let Some(mut prev) = saved { saved = prev.again.take(); }
    }
}
fn tracked() -> Watch<u32> { Watch { first: None } }
mod shadowed {
    use super::Link;
    trait Replace<T> { fn take(&self) -> Option<T>; }
    impl<T> Replace<T> for Option<T> { fn take(&self) -> Option<T> { panic!("shadow") } }
    pub struct Trap<T> { first: Option<Box<Link<T>>> }
    impl<T> Drop for Trap<T> {
        fn drop(&mut self) {
            let mut saved = self.first.take();
            while let Some(mut prev) = saved { saved = prev.rest.take(); }
        }
    }
    fn shadow() -> Trap<u32> { Trap { first: None } }
}
"""

ORACLE = r"""
fn main() {
    let mut p = Pile::<u32>::empty();
    println!("{}", p.pull().unwrap_err());
    p.put(13);
    p.put(29);
    p.put(5);
    println!("{}", p.pull().unwrap());
    let mut it = p.consume();
    for _ in 0..4 { println!("{}", it.next().unwrap_or(99)); }
    println!("{}", mix(3u32, 20));
    println!("{}", caller(21));
    println!("{}", ordered());
    println!("{}", text("a long string with its own allocation".to_string()));
    let mut words = Pile::empty();
    words.put("first".to_string());
    words.put("second".to_string());
    println!("{}", words.consume().next().unwrap());
    let mut log = 0;
    let mut p = Pile::empty();
    inline(&mut p, 91);
    println!("{}", pull_or_log(&mut p, &mut log));
    println!("{}", log);
    println!("{}", pull_or_log(&mut p, &mut log));
    println!("{}", log);
}
"""


@unittest.skipUnless(
    shutil.which("rustup") and shutil.which("blood")
    and NIGHTLY in subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires the pinned rustc-dev nightly and Blood",
)
class OwnedChain(unittest.TestCase):
    def test_iterative_drain_and_transfers(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "chain.rs"
            source.write_text(SOURCE)
            port = root / "port"
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", source, port, "--rustc"],
                check=True, capture_output=True,
            )
            report = json.loads((port / "translation.json").read_text())
            bodies = {f["name"]: f for f in report["functions"]}
            instances = {f["name"]: f for f in report["instances"]}
            for name in ("Pile_A__empty", "Pile_A__put", "Pile_A__pull", "Pile_A__consume",
                         "Readout_A__next", "mix"):
                self.assertIsNone(bodies[name]["todo"], name)
                self.assertIsNone(instances[name + "__u32"]["todo"], name)
            for name in ("Pile_A__drop", "Pile_A__any", "caller", "text", "ordered",
                         "inline", "pull_or_log"):
                self.assertIsNone(bodies[name]["todo"], name)
            self.assertEqual(bodies["Readout_A__next"]["calls"], ["Pile_A__pull"])
            self.assertEqual(instances["Readout_A__next__u32"]["calls"], ["Pile_A__pull__u32"])
            self.assertEqual(bodies["caller"]["calls"], ["mix__u32"])
            for name in ("mismatch", "misplaced", "interrupted", "bypass", "escaped",
                         "indirect", "captured", "borrowed", "destructured", "conditional", "observe_drop",
                         "noisy", "tracked", "shadow"):
                self.assertTrue(bodies[name]["todo"], name)

            source.write_text(SOURCE + ORACLE)
            subprocess.run(
                ["rustc", "+" + NIGHTLY, "--edition=2024", source, "-o", root / "oracle"],
                check=True,
            )
            (error, top, second, first, empty, again, mixed, called, ordered, text, word,
             present, silent, fallback, logged) = (
                subprocess.check_output([root / "oracle"], text=True).splitlines()
            )
            tests = ["namespace baport"]
            for variant, generic in [("", "<u32>"), ("__u32", "")]:
                suffix = variant + generic
                tests.append(f"""
test "transfers {suffix}" {{
    let p = Pile_A__empty{suffix}()
    assert !Pile_A__any<u32>(p)
    match (try Pile_A__pull{suffix}(mut p)) {{
        .Err(e) => {{ assert e.value == "{error}" }},
        .Ok(_) => {{ assert false }},
    }}
    Pile_A__put{suffix}(mut p, 13)
    Pile_A__put{suffix}(mut p, 29)
    Pile_A__put{suffix}(mut p, 5)
    assert Pile_A__any<u32>(p)
    assert (try Pile_A__pull{suffix}(mut p)).ok().unwrap_or(99) == {top}
    let it = Pile_A__consume{suffix}(move p)
    assert Readout_A__next{suffix}(mut it).unwrap_or(99) == {second}
    assert Readout_A__next{suffix}(mut it).unwrap_or(99) == {first}
    assert Readout_A__next{suffix}(mut it).unwrap_or(99) == {empty}
    assert Readout_A__next{suffix}(mut it).unwrap_or(99) == {again}
    assert mix{suffix}(3, 20) == {mixed}
}}
""")
            tests.append(f"""
test "callers and owned strings" {{
    assert caller(21) == {called}
    assert ordered() == {ordered}
    assert text("a long string with its own allocation") == "{text}"
    let words = Pile_A__empty<str>()
    Pile_A__put<str>(mut words, "first")
    Pile_A__put<str>(mut words, "second")
    let it = Pile_A__consume<str>(move words)
    assert Readout_A__next<str>(mut it).unwrap_or("") == "{word}"
}}

test "drain and reuse" {{
    let p = Pile_A__empty<u32>()
    for i in 0..100000 {{ Pile_A__put<u32>(mut p, i.to_u32()) }}
    Pile_A__drop<u32>(mut p)
    assert !Pile_A__any<u32>(p)
    Pile_A__put<u32>(mut p, 7)
    assert (try Pile_A__pull<u32>(mut p)).ok().unwrap_or(0) == 7
}}

test "only the empty arm runs the fallback" {{
    let p = Pile_A__empty<u32>()
    let log: u32 = 0
    inline(mut p, 91)
    assert pull_or_log(mut p, mut log) == {present}
    assert log == {silent}
    assert pull_or_log(mut p, mut log) == {fallback}
    assert log == {logged}
}}
""")
            (port / "chain_test.blood").write_text("\n".join(tests))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            for verb, flags in [("check", ["--all-errors"]), ("test", ["--engine", "native"])]:
                run = subprocess.run(
                    ["blood", "--db", root / verb, verb, "--json", *flags],
                    cwd=port, env=env, capture_output=True, text=True,
                )
                self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
                result = json.loads(run.stdout)
                if verb == "check":
                    self.assertTrue(result["ok"])
                    self.assertEqual(result["diagnostics"], [])
                else:
                    for counter in ("picked", "executed", "passed"):
                        self.assertEqual(result[counter], 5, result)
                    for counter in ("listed", "failed", "skipped", "refused", "omitted", "cached"):
                        self.assertEqual(result[counter], 0, result)
