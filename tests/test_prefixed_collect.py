"""A prefixed exclusive cursor and mutation through an Option payload."""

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
pub trait Group: Sized {
    type Part;
    fn gather<S: IntoIterator<Item=Self::Part>>(source: S) -> Option<Self>;
    fn insert(&mut self, value: Self::Part);
    fn width() -> usize;
}
pub struct Reader<I, G> { pub source: I, pub state: Option<G> }
impl<I, G> Reader<I, G>
where I: Iterator<Item=G::Part>, G: Group + Clone {
    pub fn read(&mut self) -> Option<G> {
        if G::width() == 1 { return G::gather(&mut self.source); }
        if let Some(value) = self.source.next() {
            if let Some(ref mut old) = self.state {
                old.insert(value);
                Some(old.clone())
            } else {
                let input = std::iter::once(value).chain(&mut self.source);
                self.state = G::gather(input);
                self.state.clone()
            }
        } else { None }
    }

    pub fn early_exit(&mut self, value: G::Part) -> Option<G> {
        if let Some(ref mut old) = self.state {
            old.insert(value);
            return Some(old.clone());
        }
        None
    }

    pub fn intervening(&mut self, value: G::Part) {
        let input = std::iter::once(value).chain(&mut self.source);
        self.state = None;
        self.state = G::gather(input);
    }
}
"""

ORACLE = r"""
struct Stream { pos: i32 }
impl Iterator for Stream {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        self.pos += 1;
        if self.pos == 2 || self.pos == 6 { None } else { Some(self.pos) }
    }
}
struct Pair(i32, i32);
impl Clone for Pair {
    fn clone(&self) -> Self { Pair(self.0 + 100, self.1) }
}
impl Group for Pair {
    type Part = i32;
    fn gather<S: IntoIterator<Item=i32>>(source: S) -> Option<Self> {
        let mut it = source.into_iter();
        Some(Pair(it.next()?, it.next()?))
    }
    fn insert(&mut self, value: i32) { *self = Pair(self.1, value); }
    fn width() -> usize { 2 }
}
fn main() {
    let mut r = Reader::<_, Pair> { source: Stream { pos: 0 }, state: None };
    for _ in 0..7 {
        let Pair(a, b) = r.read().unwrap_or(Pair(-1, -1));
        let Pair(x, y) = *r.state.as_ref().unwrap_or(&Pair(-1, -1));
        println!("{a} {b} {x} {y} {}", r.source.pos);
    }
}
"""

BLOOD = r"""namespace baport

struct Stream { pos: i32 }
struct Pair { x: i32, y: i32 }
impl BaTrait_std_iter_IntoIterator<i32, Stream> for Stream {}
impl BaTrait_std_iter_Iterator<i32> for Stream {
    fn next(mut arg0: Self) -> Option<i32> {
        arg0.pos += 1
        if arg0.pos == 2 || arg0.pos == 6 { .None } else { .Some(arg0.pos) }
    }
}
impl BaTrait_std_clone_Clone for Pair {
    fn clone_op(arg0: Self) -> Self { Pair { x: arg0.x + 100, y: arg0.y } }
}
impl BaTrait_Group<i32> for Pair {
    fn insert(mut arg0: Self, move arg1: i32) { arg0.x = arg0.y; arg0.y = arg1 }
    fn width() -> u64 { 2 }
}
impl BaPrefixedIterMethod_Group_gather<Stream, i32> for Pair {
    fn apply(mut source: Stream, move first: i32) -> Option<Self> {
        match BaTrait_std_iter_Iterator.next(mut source) {
            .Some(y) => .Some(Pair { x: first, y: y }),
            .None => .None
        }
    }
}
impl BaIterMethod_Group_gather<Stream> for Pair {
    fn apply(mut source: Stream) -> Option<Self> {
        match BaTrait_std_iter_Iterator.next(mut source) {
            .Some(x) => BaPrefixedIterMethod_Group_gather.apply<Pair>(mut source, x),
            .None => .None
        }
    }
}

test "first item, partial group, non-fused exhaustion and custom clone" {
    let r = Reader<Stream, Pair> { source: Stream { pos: 0 }, state: .None }
"""


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("rustup")
    and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires Blood and the pinned rustc-dev nightly",
)
class PrefixedCollect(unittest.TestCase):
    def test_poll_and_update(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "probe.rs"
            src.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, src, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            blocked = {f["name"]: f["todo"] for f in report["functions"] if f["todo"]}
            self.assertEqual(set(blocked), {"Reader_I__G__early_exit", "Reader_I__G__intervening"}, blocked)
            src.write_text(SOURCE + ORACLE)
            subprocess.run(
                ["rustc", f"+{TOOLCHAIN}", "--edition=2021", src, "-o", root / "oracle"],
                check=True,
            )
            rows = subprocess.check_output([root / "oracle"], text=True).splitlines()
            self.assertEqual(len(rows), 7)
            lines = [BLOOD]
            for i, row in enumerate(rows):
                a, b, x, y, pos = row.split()
                lines.append(f"""
    let out{i} = Reader_I__G__read<i32, Stream, i32, Pair>(mut r)
    match out{i} {{
        .Some(p) => assert p.x == {a} && p.y == {b},
        .None => assert {a}i32 == -1i32
    }}
    match r.state {{
        .Some(p) => assert p.x == {x} && p.y == {y},
        .None => assert {x}i32 == -1i32
    }}
    assert r.source.pos == {pos}
""")
            (port / "read_test.blood").write_text("\n".join(lines) + "}\n")
            for args in (["check"], ["test", "read_test.blood", "--engine", "native"]):
                run = subprocess.run(
                    ["blood", *args, "--db", root / (args[0] + ".db")],
                    cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                    capture_output=True, text=True,
                )
                self.assertEqual(run.returncode, 0, (run.stdout + run.stderr)[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", run.stdout)
