"""Forward an exclusive iterator method through std::iter::Cycle."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from tests.test_prefixed_collect import CLI, SOURCE, TOOLCHAIN


CIRCULAR = r"""
use std::iter::Cycle;

pub struct Limited<I, G> { pub inner: Reader<Cycle<I>, G>, pub left: usize }

impl<I, G> Limited<I, G>
where I: Iterator<Item=G::Part> + Clone, G: Group + Clone {
    pub fn poll(&mut self) -> Option<G> {
        if self.left != 0 {
            self.left -= 1;
            self.inner.read()
        } else { None }
    }
}

pub fn nested<I, G>(state: &mut Reader<Cycle<Cycle<I>>, G>) -> Option<G>
where I: Iterator<Item=G::Part> + Clone, G: Group + Clone {
    state.read()
}

pub fn swapped<G, I>(state: &mut Reader<Cycle<I>, G>) -> Option<G>
where I: Iterator<Item=G::Part> + Clone, G: Group + Clone {
    state.read()
}

pub mod local {
    pub struct Cycle<I>(pub I);
    impl<I: Iterator> Iterator for Cycle<I> {
        type Item = I::Item;
        fn next(&mut self) -> Option<Self::Item> { None }
    }
}

pub fn unrelated<I, G>(state: &mut Reader<local::Cycle<I>, G>) -> Option<G>
where I: Iterator<Item=G::Part> + Clone, G: Group + Clone {
    state.read()
}
"""

ORACLE = r"""
struct Stream { pos: i32, end: i32, depth: i32 }
impl Clone for Stream {
    fn clone(&self) -> Self {
        Self { pos: self.pos, end: self.end, depth: self.depth + 1 }
    }
}
impl Iterator for Stream {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        if self.end < 0 && self.pos == 0 { self.pos += 1; return None; }
        if self.end >= 0 && self.pos >= self.end { return None; }
        self.pos += 1;
        Some(10 * self.depth + self.pos)
    }
}
#[derive(Clone)]
struct Pair(i32, i32);
impl Group for Pair {
    type Part = i32;
    fn gather<S: IntoIterator<Item=i32>>(source: S) -> Option<Self> {
        let mut it = source.into_iter();
        Some(Pair(it.next()?, it.next()?))
    }
    fn insert(&mut self, value: i32) { *self = Self(self.1, value); }
    fn width() -> usize { 2 }
}
fn main() {
    for (end, left) in [(0, 0), (0, 3), (1, 1), (2, 6), (4, 4), (-1, 3)] {
        let source = Stream { pos: 0, end, depth: 0 }.cycle();
        let mut r = Limited::<_, Pair> { inner: Reader { source, state: None }, left };
        for _ in 0..left + 2 {
            let Pair(a, b) = r.poll().unwrap_or(Pair(-1, -1));
            let Pair(x, y) = *r.inner.state.as_ref().unwrap_or(&Pair(-1, -1));
            println!("{end} {left} {a} {b} {x} {y} {}", r.left);
        }
    }
}
"""

BLOOD = r"""namespace baport
struct Stream { pos: i32, end: i32, depth: i32 }
struct Pair { x: i32, y: i32 }
impl BaTrait_std_clone_Clone for Stream {
    fn clone_op(arg0: Self) -> Self {
        Stream { pos: arg0.pos, end: arg0.end, depth: arg0.depth + 1 }
    }
}
impl BaTrait_std_iter_IntoIterator<i32, Stream> for Stream {}
impl BaTrait_std_iter_Iterator<i32> for Stream {
    fn next(mut arg0: Self) -> Option<i32> {
        if arg0.end < 0 && arg0.pos == 0 { arg0.pos += 1; return .None }
        if arg0.end >= 0 && arg0.pos >= arg0.end { return .None }
        arg0.pos += 1
        .Some(10 * arg0.depth + arg0.pos)
    }
}
impl BaTrait_std_clone_Clone for Pair {
    fn clone_op(arg0: Self) -> Self { Pair { x: arg0.x, y: arg0.y } }
}
impl BaTrait_Group<i32> for Pair {
    fn insert(mut arg0: Self, move arg1: i32) { arg0.x = arg0.y; arg0.y = arg1 }
    fn width() -> u64 { 2 }
}
impl BaPrefixedIterMethod_Group_gather<Ext_std__iter__Cycle<Stream>, i32> for Pair {
    fn apply(mut source: Ext_std__iter__Cycle<Stream>, move first: i32) -> Option<Self> {
        match baCycleNext<i32, Stream>(mut source) {
            .Some(y) => .Some(Pair { x: first, y: y }),
            .None => .None
        }
    }
}
impl BaIterMethod_Group_gather<Ext_std__iter__Cycle<Stream>> for Pair {
    fn apply(mut source: Ext_std__iter__Cycle<Stream>) -> Option<Self> {
        match baCycleNext<i32, Stream>(mut source) {
            .Some(x) => BaPrefixedIterMethod_Group_gather.apply<Pair>(mut source, x),
            .None => .None
        }
    }
}
"""


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("rustup")
    and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires Blood and the pinned rustc-dev nightly",
)
class CycleCollect(unittest.TestCase):
    def test_limit_wrap_and_rejections(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "probe.rs"
            src.write_text(SOURCE + CIRCULAR)
            port = root / "port"
            subprocess.run([*CLI, src, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f for f in report["functions"]}
            self.assertIsNone(items["Limited_I__G__poll"]["todo"], report["instances"])
            for name in ("nested", "swapped", "unrelated"):
                self.assertIsNotNone(items[name]["todo"])
            src.write_text(SOURCE + CIRCULAR + ORACLE)
            subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition=2021", src, "-o", root / "oracle"],
                check=True,
            )
            rows = subprocess.check_output([root / "oracle"], text=True).splitlines()
            self.assertEqual(len(rows), 29)
            lines = [BLOOD]
            case = None
            for i, row in enumerate(rows):
                end, left, a, b, x, y, after = row.split()
                if case != (end, left):
                    if case:
                        lines.append("}")
                    case = (end, left)
                    lines.append(f"""
test "end {end} limit {left}" {{
    let initial = Stream {{ pos: 0, end: {end}, depth: 0 }}
    let source = Ext_std__iter__Cycle<Stream> {{
        orig: BaTrait_std_clone_Clone.clone_op(initial), iter: move initial
    }}
    let inner = Reader<Ext_std__iter__Cycle<Stream>, Pair> {{ source: move source, state: .None }}
    let r = Limited<Stream, Pair> {{ inner: move inner, left: {left} }}""")
                lines.append(f"""
    let out{i} = Limited_I__G__poll<i32, Stream, i32, Pair>(mut r)
    match out{i} {{
        .Some(p) => assert p.x == {a} && p.y == {b},
        .None => assert {a}i32 == -1i32
    }}
    match r.inner.state {{
        .Some(p) => assert p.x == {x} && p.y == {y},
        .None => assert {x}i32 == -1i32
    }}
    assert r.left == {after}""")
            (port / "cycle_test.blood").write_text("\n".join(lines) + "\n}\n")
            for args in (["check"], ["test", "cycle_test.blood", "--engine", "native"]):
                run = subprocess.run(
                    ["blood", *args, "--db", root / (args[0] + ".db")],
                    cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                    capture_output=True, text=True,
                )
                self.assertEqual(run.returncode, 0, (run.stdout + run.stderr)[-3000:])
            self.assertIn("executed=6 passed=6 failed=0 skipped=0 refused=0", run.stdout)
