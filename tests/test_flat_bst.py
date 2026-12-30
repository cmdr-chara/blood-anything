"""Compare the pinned Rust BST, including its prior seven methods, to the native flat port."""

import ast
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native
from test_initial_records import pinned
from test_recursive_branch_argument import CHECKOUT
from test_typed import CLI, TOOLCHAIN, installed


WRAPPERS = """
type Tree = BinarySearchTree<u32>;
fn fresh() -> Tree { Tree::default() }
fn seed(t: &mut Tree, x: u32) { t.insert(x); }
fn contains(t: &Tree, x: u32) -> bool { t.search(&x) }
fn low(t: &Tree) -> Option<&u32> { t.minimum() }
fn high(t: &Tree) -> Option<&u32> { t.maximum() }
fn below(t: &Tree, x: u32) -> Option<&u32> { t.floor(&x) }
fn above(t: &Tree, x: u32) -> Option<&u32> { t.ceil(&x) }
fn begin(t: &Tree) -> BinarySearchTreeIter<'_, u32> { BinarySearchTreeIter::new(t) }
fn step<'a>(it: &mut BinarySearchTreeIter<'a, u32>) -> Option<&'a u32> { it.next() }
fn start(t: &Tree) -> impl Iterator<Item=&u32> { t.iter() }
fn tick(trace: &mut u32, value: u32) -> u32 { *trace = *trace * 10 + value; *trace }
fn change(t: &mut Tree, left: bool, trace: &mut u32) {
    let slot = if tick(trace, 1) == 1 && left { &mut t.left } else { &mut t.right };
    match slot {
        Some(child) => { child.insert(tick(trace, 2)); }
        None => {
            let mut fresh = Tree::new();
            fresh.value = Some(tick(trace, 3));
            *slot = Some(Box::new(fresh));
        }
    }
}
fn escape(t: &Tree) -> Option<&Tree> {
    match &t.left { Some(child) => Some(child), None => None }
}
fn store(t: &mut Tree, left: bool) -> &mut Option<Box<Tree>> {
    let slot = if left { &mut t.left } else { &mut t.right };
    slot
}
fn overlap(t: &mut Tree, left: bool) {
    let slot = if left { &mut t.left } else { &mut t.right };
    match slot { Some(child) => child.insert(1), None => t.value = Some(3) }
}
fn computed(t: &mut [Tree], left: bool) {
    let slot = if left { &mut t[0].left } else { &mut t[0].right };
    match slot { Some(child) => child.insert(3), None => *slot = None }
}
fn duplicate_use(t: &mut Tree, left: bool) {
    let slot = if left { &mut t.left } else { &mut t.right };
    match slot { Some(child) => child.insert(3), None => *slot = slot.take() }
}
fn alias(t: &mut Tree, left: bool) {
    let slot = if left { &mut t.left } else { &mut t.right };
    match slot { Some(child) => { let x = child; x.insert(3); }, None => () }
}
fn stash<'a>(it: &mut BinarySearchTreeIter<'a, u32>) -> Option<&'a Tree> {
    let node = it.stack.pop().unwrap();
    Some(node)
}
fn captured<'a>(it: &mut BinarySearchTreeIter<'a, u32>) {
    if let Some(child) = &it.stack.last().unwrap().left {
        let use_child = || child.value;
        let _ = use_child();
    }
}
fn return_child<'a>(it: &mut BinarySearchTreeIter<'a, u32>) -> Option<&'a Tree> {
    if let Some(child) = &it.stack.last().unwrap().left { return Some(child) }
    None
}
"""

DRIVER = """
fn flatten(tree: &Tree, out: &mut Vec<(u32,usize)>) {
    let root = out.len();
    out.push((tree.value.unwrap(), 0));
    if let Some(node) = &tree.left { flatten(node, out); }
    out[root].1 = out.len() - root - 1;
    if let Some(node) = &tree.right { flatten(node, out); }
}
fn rows(tree: &Tree) -> Vec<(u32,usize)> {
    let mut out = vec![];
    if tree.value.is_some() { flatten(tree, &mut out) }
    out
}
fn main() {
    for keys in [vec![], vec![0], vec![5,2,8,4,7,9,5,5,0,u32::MAX],
                 vec![1,2,3,4,5,6], vec![6,5,4,3,2,1], vec![42,42,42]] {
        let mut tree = fresh();
        for &x in &keys { seed(&mut tree, x) }
        println!("{:?}", keys);
        println!("{:?}", rows(&tree));
        println!("{:?}", start(&tree).copied().collect::<Vec<_>>());
        for q in [0, 3, 5, 6, 10, 42, u32::MAX] {
            let number = |x: Option<&u32>| x.map_or(-1, |n| *n as i64);
            println!("{} {} {} {} {} {}", q, contains(&tree,q), number(low(&tree)),
                     number(high(&tree)),number(below(&tree,q)),number(above(&tree,q)));
        }
    }
    for left in [true, false] {
        for filled in [false, true] {
            let mut tree = fresh();
            seed(&mut tree, 20);
            if filled { seed(&mut tree, if left { 10 } else { 30 }); }
            println!("{} {} {:?}", left, filled, rows(&tree));
            let mut trace = 0;
            change(&mut tree, left, &mut trace);
            println!("{} {:?}", trace, rows(&tree));
        }
    }
}
"""


def oracle(root):
    exe = root / "bst-oracle"
    source = pinned("binary_search_tree") + WRAPPERS
    subprocess.run(
        ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", "-Awarnings", "-", "-o", exe],
        input=source + DRIVER, text=True, check=True,
    )
    return subprocess.check_output([exe], text=True).splitlines()


def option(x):
    return "Option<u32>.None" if int(x) < 0 else f"Option<u32>.Some({x}u32)"


def packed(rows):
    return "[" + ", ".join(f"({option(x)}, {n}u64)" for x, n in rows) + "]"


def cases(output, module=""):
    prefix = module + "BinarySearchTree_T__"
    cursor = module + "BinarySearchTreeIter_____T__"
    advance = module + "BinarySearchTreeIter__a__T__next"
    for i in range(6):
        keys, rows, order = map(ast.literal_eval, output[i * 10:i * 10 + 3])
        for variant, suffix in enumerate(("<u32>", "__u32", "") if not module else ("<u32>",)):
            def method(op, wrapper):
                return prefix + op + suffix if suffix else wrapper

            make = method("default" if i % 2 else "new", "fresh")
            lines = [f"let t = {make}()"]
            for x in keys:
                lines.append(f"{method('insert', 'seed')}(mut t, {x}u32)")
            for row in output[i * 10 + 3:i * 10 + 10]:
                q, found, low, high, floor, ceil = row.split()
                lines.extend([
                    f"assert {method('search', 'contains')}(t, {q}u32) == {found}",
                    f"assert {method('minimum', 'low')}(t) == {option(low)}",
                    f"assert {method('maximum', 'high')}(t) == {option(high)}",
                    f"assert {method('floor', 'below')}(t, {q}u32) == {option(floor)}",
                    f"assert {method('ceil', 'above')}(t, {q}u32) == {option(ceil)}",
                ])
            ctor = cursor + "new" + suffix if suffix else "begin"
            nxt = advance + suffix if suffix else "step"
            for ident, fn in (("direct", ctor), ("publicIter", method("iter", "start"))):
                lines.append(f"let {ident} = {fn}(t)")
                for value in [*order, -1, -1]:
                    lines.append(f"assert {nxt}(mut {ident}) == {option(value)}")
            if suffix:
                lines.extend([
                    "let stackIter = BinarySearchTreeIter<u32> { stack: [t.clone()] }",
                    f"{cursor}stack_push_left{suffix}(mut stackIter)",
                    f"assert {nxt}(mut stackIter) == {option(order[0] if order else -1)}",
                ])
            lines.append(f"assert baPackOptional<u32>(Option<std.Box<BinarySearchTree<u32>>>.Some(std.Box.new(t))) == {packed(rows) if rows else '[(Option<u32>.None, 0u64)]'}")
            yield f'test "bst {i} {variant}" {{\n' + "\n".join(lines) + "\n}"
    if module:
        return
    for i in range(4):
        left, _, before = output[60 + 2 * i].split(" ", 2)
        trace, after = output[61 + 2 * i].split(" ", 1)
        yield f"""test "branch effects {i}" {{
    let data: Vec<(Option<u32>, u64)> = {packed(ast.literal_eval(before))}
    let t = match baOpenOptional<u32>(mut data) {{ .Some(b) => b.take(), .None => {{ assert false }} }}
    let trace = 0u32
    change(mut t, {left}, mut trace)
    assert trace == {trace}u32
    assert baPackOptional<u32>(Option<std.Box<BinarySearchTree<u32>>>.Some(std.Box.new(t))) == {packed(ast.literal_eval(after))}
}}"""


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned tools and Rust")
class FlatBst(unittest.TestCase):
    def test_flat(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            rust = root / "input.rs"
            rust.write_text(pinned("binary_search_tree") + WRAPPERS)
            port = root / "port"
            subprocess.run([*CLI, rust, port, "--edition", "2021"], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("escape", "store", "overlap", "computed", "duplicate_use", "alias", "stash", "captured", "return_child"):
                self.assertIsNotNone(todos[name], name)
            native(root, port, list(cases(oracle(root))))


if __name__ == "__main__":
    unittest.main()
