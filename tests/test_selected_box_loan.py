import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]
NIGHTLY = "nightly-2026-10-01"

SOURCE = """
#[derive(Clone, Copy)]
pub enum Turn { A, B }
pub struct Branch {
    pub key: i32,
    pub a: Option<Box<Branch>>,
    pub b: Option<Box<Branch>>,
}
fn mark(trace: &mut i32, step: i32, side: Turn) -> Turn {
    *trace = *trace * 10 + step;
    side
}
impl Branch {
    fn edge(&mut self, side: Turn) -> &mut Option<Box<Self>> {
        match side { Turn::B => &mut self.b, Turn::A => &mut self.a }
    }
    fn read(&self) -> i32 { self.key }
    pub fn pivot<T: Copy>(&mut self, out: Turn, back: Turn, trace: &mut i32, token: T) -> T {
        let mut next = self.edge(mark(trace, 1, out)).take().unwrap();
        *self.edge(mark(trace, 3, out)) = next.edge(mark(trace, 2, back)).take();
        std::mem::swap(self, next.as_mut());
        *self.edge(mark(trace, 4, back)) = Some(next);
        token
    }
    fn twist(&mut self, out: Turn, back: Turn) {
        let mut log = 0;
        self.pivot(out, back, &mut log, 6);
    }
    pub fn adjust(&mut self, out: Turn, back: Turn, trace: &mut i32) {
        let child = self.edge(mark(trace, 5, out)).as_mut().unwrap();
        if child.read() > 0 {
            child.twist(back, out);
        }
        self.pivot(out, back, trace, 7);
    }
    fn noisy(&mut self, side: Turn) -> &mut Option<Box<Self>> {
        self.key += 1;
        match side { Turn::B => &mut self.b, Turn::A => &mut self.a }
    }
    fn conditional(&mut self, side: Turn) -> &mut Option<Box<Self>> {
        match side { Turn::B if self.key > 0 => &mut self.b, _ => &mut self.a }
    }
    pub fn effect(&mut self, side: Turn) -> Option<Box<Self>> { self.noisy(side).take() }
    pub fn guard(&mut self, side: Turn) -> Option<Box<Self>> { self.conditional(side).take() }
    pub fn escape(&mut self, side: Turn) -> &mut Box<Self> {
        let child = self.edge(side).as_mut().unwrap();
        child
    }
    pub fn capture(&mut self, side: Turn) {
        let child = self.edge(side).as_mut().unwrap();
        let f = || child.read();
        self.key = f();
    }
}
pub fn turn(root: &mut Branch, out: Turn, back: Turn, trace: &mut i32) -> i32 {
    root.pivot(out, back, trace, 11)
}
pub fn repair(root: &mut Branch, out: Turn, back: Turn, trace: &mut i32) {
    root.adjust(out, back, trace);
}

pub struct Leaf<T> { pub key: T }
pub struct Pair<T> { pub x: Option<Box<Leaf<T>>>, pub y: Option<Box<Leaf<T>>> }
impl<T> Pair<T> {
    fn port(&mut self, side: Turn) -> &mut Option<Box<Leaf<T>>> {
        match side { Turn::B => &mut self.x, Turn::A => &mut self.y }
    }
    pub fn relay(&mut self, side: Turn, other: Turn) {
        *self.port(side) = self.port(other).take();
    }
}
pub fn forward(p: &mut Pair<i32>) {
    p.relay(Turn::B, Turn::A);
}
pub struct Watch(pub i32);
impl Drop for Watch {
    fn drop(&mut self) { panic!("drop") }
}
pub fn drop_payload(p: &mut Pair<Watch>) {
    *p.port(Turn::A) = p.port(Turn::B).take();
}
"""

ORACLE = """
fn shape(n: &Option<Box<Branch>>) -> String {
    match n {
        Some(v) => format!("{}{}{}", v.key, shape(&v.a), shape(&v.b)),
        None => "_".into(),
    }
}
fn main() {
    let trap = std::panic::catch_unwind(|| {
        let mut empty = Branch { key: 0, a: None, b: None };
        empty.adjust(Turn::A, Turn::B, &mut 0);
    });
    assert!(trap.is_err());
    let mut pair = Pair { x: None, y: Some(Box::new(Leaf { key: 17 })) };
    forward(&mut pair);
    assert!(pair.y.is_none());
    println!("{}", pair.x.unwrap().key);
    for (out, back) in [(Turn::A, Turn::B), (Turn::B, Turn::A)] {
        for op in ["pivot", "turn", "adjust", "repair"] {
            let mut root = Branch { key: 1, a: None, b: None };
            let mut child = Branch { key: 2, a: None, b: None };
            *child.edge(back) = Some(Box::new(Branch { key: 3, a: None, b: None }));
            *root.edge(out) = Some(Box::new(child));
            let mut trace = 0;
            let value = match op {
                "pivot" => root.pivot::<i32>(out, back, &mut trace, 11),
                "turn" => turn(&mut root, out, back, &mut trace),
                "adjust" => { root.adjust(out, back, &mut trace); 0 }
                _ => { repair(&mut root, out, back, &mut trace); 0 }
            };
            let side = match out { Turn::A => "A", Turn::B => "B" };
            println!("{op} {side} {trace} {value} {}", shape(&Some(Box::new(root))));
        }
    }
}
"""


def assert_shape(tree, key, digits):
    """Check every key and empty edge in the Rust preorder traversal."""
    yield f"assert {tree}.key == {key}"
    for side in "ab":
        edge = f"{tree}.{side}"
        key = next(digits)
        if key == "_":
            yield f"assert {edge}.is_none()"
        else:
            child = tree + side
            yield (f"let {child} = match {edge} {{ .Some(v) => v.get().clone(), "
                   ".None => { assert false } }")
            yield from assert_shape(child, key, digits)


def blood_tests(line):
    op, side, trace, token, shape = line.split()
    out, back = ("a", "b") if side == "A" else ("b", "a")
    calls = {"pivot": ["Branch_pivot<i32>", "Branch_pivot__i32"],
             "adjust": ["Branch_adjust"], "turn": ["turn"], "repair": ["repair"]}
    for function in calls[op]:
        args = f"mut root, Turn.{out.upper()}, Turn.{back.upper()}, mut trace"
        if op == "pivot":
            args += ", 11"
        call = f"{function}({args})"
        if op in ("pivot", "turn"):
            call = f"assert {call} == {token}"
        checks = "\n    ".join(assert_shape("root", shape[0], iter(shape[1:])))
        yield f"""
test "success {function} {side}" {{
    let leaf = Branch {{ key: 3, a: .None, b: .None }}
    let child = Branch {{ key: 2, {out}: .None, {back}: .Some(std.Box.new(move leaf)) }}
    let root = Branch {{ key: 1, {out}: .Some(std.Box.new(move child)), {back}: .None }}
    let trace: i32 = 0
    {call}
    assert trace == {trace}
    {checks}
}}
"""


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("rustup") and NIGHTLY in
    subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires native Blood and pinned rustc-dev",
)
class SelectedBoxLoan(unittest.TestCase):
    def test_rotations(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, port = root / "source.rs", root / "port"
            source.write_text(SOURCE)
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.PIPE)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"] + report["instances"]}
            for name in ("Branch_pivot", "Branch_pivot__i32", "turn", "Branch_adjust", "repair",
                         "Pair_T__relay", "Pair_T__relay__i32", "forward"):
                self.assertIsNone(todos[name], name)
            for name in ("Branch_effect", "Branch_guard", "Branch_capture", "Branch_escape",
                         "drop_payload"):
                self.assertTrue(todos[name], name)

            source.write_text(SOURCE + ORACLE)
            oracle = root / "oracle"
            subprocess.run(["rustc", f"+{NIGHTLY}", source, "-o", oracle], check=True)
            key, *cases = subprocess.check_output(
                [oracle], text=True, stderr=subprocess.PIPE,
            ).splitlines()
            tests = [test for case in cases for test in blood_tests(case)]
            for call in ("Pair_T__relay<i32>(mut p, Turn.B, Turn.A)",
                         "Pair_T__relay__i32(mut p, Turn.B, Turn.A)", "forward(mut p)"):
                tests.append(f"""
test "success {call}" {{
    let p = Pair<i32> {{ x: .None, y: .Some(std.Box.new(Leaf<i32> {{ key: 17 }})) }}
    {call}
    assert p.y.is_none()
    assert match p.x {{ .Some(v) => v.get().key == {key}, .None => false }}
}}
""")
            self.assertEqual(len(tests), 13)
            with (port / "port.blood").open("a") as generated:
                generated.writelines(tests)
                generated.write("""
test "missing edge" {
    let empty = Branch { key: 0, a: .None, b: .None }
    let trace: i32 = 0
    Branch_adjust(mut empty, Turn.A, Turn.B, mut trace)
}
""")

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.check_output(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check"],
                cwd=port, env=env, text=True,
            )
            self.assertTrue(json.loads(check)["ok"], check)
            result = subprocess.check_output(
                ["blood", "test", "--engine", "native", "--db", root / "native", "-k", "success"],
                cwd=port, env=env, text=True, stderr=subprocess.STDOUT,
            )
            self.assertIn("listed=0 picked=13 executed=13 passed=13 failed=0 skipped=0 refused=0", result)

            trap = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "trap", "missing edge"],
                cwd=port, env=env, text=True, capture_output=True,
            )
            self.assertNotEqual(trap.returncode, 0)
            self.assertIn("blood trap:", trap.stdout + trap.stderr)
