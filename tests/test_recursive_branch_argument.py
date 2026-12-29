"""Scoped mutable calls on the children of a locally owned, packed binary tree."""

import ast
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, ROOT, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", ROOT.parent / "clones/Rust"))

# Trigger independent concrete bodies as well as the generic Rust definitions.
WRAPPERS = """
type Tree = Option<Box<AVLNode<u32>>>;
fn drain(tree: &mut Tree) -> Tree { take_min(tree) }
fn join(left: Box<AVLNode<u32>>, right: Box<AVLNode<u32>>) -> Box<AVLNode<u32>> {
    merge(left, right)
}
"""

ORACLE = """
fn dump(root: &Tree) {
    fn visit(tree: &Tree, out: &mut Vec<(u32, usize, usize)>) {
        if let Some(n) = tree {
            let i = out.len();
            out.push((n.value, n.height, 0));
            visit(&n.left, out);
            out[i].2 = out.len() - i - 1;
            visit(&n.right, out);
        }
    }
    let mut rows = Vec::new();
    visit(root, &mut rows);
    println!("{rows:?}");
}

fn build(keys: &[u32]) -> Tree {
    keys.iter().copied().collect::<AVLTree<_>>().root
}

fn main() {
    for keys in [&[][..], &[4], &[2, 3], &[5, 3, 8, 2, 4, 7, 9, 1, 6, 10, 11]] {
        let mut tree = build(keys);
        loop {
            println!("drain");
            dump(&tree);
            let old = drain(&mut tree);
            dump(&old);
            dump(&tree);
            if old.is_none() { break }
        }
    }
    for (a, b) in [(&[1][..], &[2][..]), (&[1, 2], &[5, 4, 6, 3]), (&[2, 1, 3], &[4, 5])] {
        let left = build(a);
        let right = build(b);
        println!("join");
        dump(&left);
        dump(&right);
        dump(&Some(join(left.unwrap(), right.unwrap())));
    }
}
"""


def rows(values):
    return "[" + ", ".join(f"(({v}u32, {h}u64), {n}u64)" for v, h, n in values) + "]"


def unbox(name):
    return f"match move baOpenBranch<u32>(mut {name}) {{ .Some(v) => v, .None => {{ assert false }} }}"


def avl_cases(lines, take, merge):
    cases = []
    for index in range(0, len(lines), 4):
        operation = lines[index]
        before, second, after = map(ast.literal_eval, lines[index + 1:index + 4])
        if operation == "drain":
            name = take
            action = f"""
    let root = baOpenBranch<u32>(mut a)
    let low = {take}(mut root)
    assert baPackBranch<u32>(move low) == {rows(second)}
    assert baPackBranch<u32>(move root) == {rows(after)}"""
        else:
            assert operation == "join"
            name = merge
            action = f"""
    let b: Vec<((u32, u64), u64)> = {rows(second)}
    let left = {unbox("a")}
    let right = {unbox("b")}
    let joined = {merge}(move left, move right)
    assert baPackBranch<u32>(.Some(joined)) == {rows(after)}"""
        cases.append(f"""test "{name} case {index // 4}" {{
    let a: Vec<((u32, u64), u64)> = {rows(before)}{action}
}}""")
    return cases


EFFECTS = """
struct Fork<T> {
    key: T, count: u32, low: Option<Box<Self>>, high: Option<Box<Self>>,
}

fn step(trace: &mut u32, digit: u32) -> u32 {
    *trace = *trace * 10 + digit;
    digit
}

fn edit<T>(branch: &mut Option<Box<Fork<T>>>, a: u32, b: u32, trace: &mut u32) -> bool {
    step(trace, 3);
    let old = branch.take();
    old.is_some() && a < b
}

fn run<T>(mut tree: Box<Fork<T>>, trace: &mut u32) -> (Box<Fork<T>>, bool) {
    let was = edit(&mut tree.high, step(trace, 1), step(trace, 2), trace);
    step(trace, 4);
    (tree, was)
}

fn dispatch(tree: Box<Fork<u32>>, trace: &mut u32) -> (Box<Fork<u32>>, bool) {
    run(tree, trace)
}

fn returned(mut tree: Box<Fork<u32>>, trace: &mut u32) -> (bool, Box<Fork<u32>>) {
    return (edit(&mut tree.high, 1, 2, trace), tree);
}

type Slot = Option<Box<Fork<u32>>>;
fn fallible(branch: &mut Slot, trace: &mut u32, stop: bool) -> Result<u32, u8> {
    let was = branch.take();
    step(trace, 5);
    if stop { Err(17) } else { Ok(was.is_some() as u32) }
}

fn relay(branch: &mut Slot, trace: &mut u32, stop: bool) -> Result<u32, u8> {
    let out = fallible(branch, trace, stop)?;
    step(trace, 6);
    Ok(out)
}

fn probe(mut tree: Box<Fork<u32>>, trace: &mut u32, stop: bool) -> (Box<Fork<u32>>, u32) {
    let out = relay(&mut tree.low, trace, stop).unwrap_or(99);
    (tree, out)
}

fn give(slot: &mut Slot) -> &mut Slot { slot }
fn escape(tree: &mut Box<Fork<u32>>) -> &mut Slot { give(&mut tree.low) }
fn returned_loan(mut tree: Box<Fork<u32>>) -> bool { give(&mut tree.low).is_some() }
fn overlap(mut tree: Box<Fork<u32>>, trace: &mut u32) -> bool {
    edit(&mut tree.high, tree.count, 2, trace)
}
fn by_value<T>(_: T) {}
fn generic_sink(mut tree: Box<Fork<u32>>) { by_value(&mut tree.high) }
fn computed(mut trees: Vec<Box<Fork<u32>>>, trace: &mut u32) -> bool {
    edit(&mut trees[step(trace, 0) as usize].high, 1, 2, trace)
}
"""

EFFECT_ORACLE = """
fn leaf(key: u32) -> Box<Fork<u32>> {
    Box::new(Fork { key, count: 1, low: None, high: None })
}
fn root() -> Box<Fork<u32>> {
    Box::new(Fork { key: 2, count: 2, low: Some(leaf(1)), high: Some(leaf(3)) })
}
fn main() {
    let mut trace = 0;
    let (tree, out) = dispatch(root(), &mut trace);
    println!("{trace} {out} {} {:?}", tree.low.unwrap().key, tree.high.is_none());
    trace = 0;
    let (out, tree) = returned(root(), &mut trace);
    println!("{trace} {out} {} {:?}", tree.low.unwrap().key, tree.high.is_none());
    for stop in [false, true] {
        trace = 0;
        let (tree, out) = probe(root(), &mut trace, stop);
        println!("{trace} {out} {} {:?}", tree.high.unwrap().key, tree.low.is_none());
    }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class RecursiveBranchArgument(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"

    def oracle(self, source, driver):
        rust = self.root / "input.rs"
        rust.write_text(source)
        subprocess.run([*CLI, rust, self.port], check=True, stdout=subprocess.DEVNULL)
        binary = self.root / "oracle"
        subprocess.run(
            ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", "-Awarnings", "-", "-o", binary],
            input=source + driver, text=True, check=True,
        )
        return subprocess.check_output([binary], text=True).splitlines()

    def native(self, cases):
        with (self.port / "port.blood").open("a") as module:
            module.write("\n" + "\n\n".join(cases) + "\n")
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        subprocess.run(["blood", "check", "--all-errors"], cwd=self.port, env=env, check=True)
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "port.blood"],
            cwd=self.port, env=env, capture_output=True, text=True,
        )
        output = run.stdout + run.stderr
        self.assertEqual(run.returncode, 0, output)
        count = len(cases)
        self.assertIn(
            f"listed=0 picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0",
            output,
        )

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").exists(), "requires pinned TheAlgorithms/Rust")
    def test_avl(self):
        pin = json.loads((ROOT / "benchmarks/sources.json").read_text())["TheAlgorithms/Rust"]
        source = subprocess.check_output(
            ["git", "show", f"{pin}:src/data_structures/avl_tree.rs"], cwd=CHECKOUT, text=True,
        )
        output = self.oracle(source + WRAPPERS, ORACLE)
        self.assertEqual(len(output), 84)
        cases = []
        for take, merge in [
            ("take_min<u32>", "merge<u32>"),
            ("take_min__u32", "merge__u32"),
            ("drain", "join"),
        ]:
            cases.extend(avl_cases(output, take, merge))
        self.native(cases)

    def test_effects_and_rejections(self):
        output = self.oracle(EFFECTS, EFFECT_ORACLE)
        self.assertEqual(output, [
            "1234 true 1 true", "3 true 1 true", "56 1 3 true", "5 99 3 true",
        ])
        report = json.loads((self.port / "translation.json").read_text())
        items = {f["name"]: f["todo"] for f in report["functions"]}
        for name in ["escape", "returned_loan", "overlap", "generic_sink", "computed"]:
            self.assertEqual(items[name], "recursive vector destructuring or update", name)

        cases = []
        for fn, index, tail in [
            ("run<u32>", 0, ""), ("run__u32", 0, ""), ("dispatch", 0, ""),
            ("returned", 1, ""), ("probe", 2, ", false"), ("probe", 3, ", true"),
        ]:
            trace, result, sibling, _ = output[index].split()
            left = int(index < 2)
            tree_field, result_field = (1, 0) if fn == "returned" else (0, 1)
            cases.append(f"""test "{fn} effects {index}" {{
    let rows: Vec<((u32, u32), u64)> = [((2, 2), 1), ((1, 1), 0), ((3, 1), 0)]
    let root = {unbox("rows")}
    let trace = 0u32
    let out = {fn}(move root, mut trace{tail})
    assert trace == {trace}
    assert out.{result_field} == {result}
    assert baPackBranch<u32>(.Some(out.{tree_field})) == [((2u32, 2u32), {left}u64), (({sibling}u32, 1u32), 0u64)]
}}""")
        self.native(cases)


if __name__ == "__main__":
    unittest.main()
