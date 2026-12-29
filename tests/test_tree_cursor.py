"""Compare pointer identities and the full iterator stack at every step."""

import ast
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native, translate_and_run
from test_recursive_branch_argument import CHECKOUT
from test_tree_lookup import LINK_UPDATES, graph, source
from test_typed import CLI, installed


WRAPPERS = """
type Tree = RBTree<i32, u32>;
type Cursor<'a> = RBTreeIterator<'a, i32, u32>;
type Node = RBNode<i32, u32>;
pub fn start(tree: &Tree) -> Cursor<'_> { tree.iter() }
pub fn begin(tree: &Tree) -> Cursor<'_> { start(tree) }
pub fn step<'a>(iter: &mut Cursor<'a>) -> Option<&'a Node> { iter.next() }
pub fn advance<'a>(iter: &mut Cursor<'a>) -> Option<&'a Node> { step(iter) }
"""

DRIVER = """
fn emit(tree: &Tree) {
    // Number by depth-first traversal, independently of Iterator::next.
    let mut nodes = Vec::new();
    let mut todo = vec![tree.root];
    while let Some(ptr) = todo.pop() {
        if ptr.is_null() { continue; }
        let node = unsafe { &*ptr };
        todo.extend([node.left, node.right]);
        nodes.push(node);
    }
    nodes.reverse();
    let id = |p: *const Node| {
        if p.is_null() { return 0; }
        1 + nodes.iter().position(|&v| std::ptr::eq(v,p)).unwrap()
    };
    let data = nodes.iter().map(|n| (n.key, n.value, matches!(n.color, Color::Red) as u8,
                                   id(n.parent), id(n.left), id(n.right))).collect::<Vec<_>>();
    let mut cursor = begin(tree);
    let stack = |c: &Cursor| c.stack.iter().map(|&p| id(p)).collect::<Vec<_>>();
    let mut trace = vec![(0, stack(&cursor))];
    for _ in 0..nodes.len() + 2 {
        let item = advance(&mut cursor).map(|n| id(n)).unwrap_or(0);
        trace.push((item, stack(&cursor)));
    }
    println!("({}, {data:?}, {trace:?})", id(tree.root));
}
fn main() {
    let mut tree = Tree::new();
    emit(&tree);
    for k in [7, 3, -1, 2, 0, 6, 5, 4, 8, i32::MIN, i32::MAX, 3] {
        tree.insert(k, 42);
        emit(&tree);
    }
}
"""

NEGATIVE = """
pub fn local() -> Cursor<'static> { Tree::new().iter() }
pub fn alias(t: &Tree) -> Cursor<'_> { let a = t; a.iter() }
pub fn changed(t: &mut Tree) -> Cursor<'_> { t.insert(1, 2); t.iter() }
pub fn affine(t: &RBTree<i32, String>) -> RBTreeIterator<'_, i32, String> { t.iter() }
pub fn twice<'a>(it: &mut Cursor<'a>) -> Option<&'a Node> { it.next(); it.next() }
pub fn overlap<'a>(it: &mut Cursor<'a>) -> (Option<&'a Node>, Option<&'a Node>) {
    (it.next(), it.next())
}
pub fn callback<'a>(it: &mut Cursor<'a>) -> Option<&'a Node> {
    it.next().map(|n| { println!("node"); n })
}
pub fn escape<'a>(it: &mut Cursor<'a>) -> Option<&'a i32> { it.next().map(|n| &n.key) }
pub fn pointer<'a>(it: &mut Cursor<'a>) -> *mut Node { it.next().unwrap().left }
pub fn edit<'a>(it: &mut Cursor<'a>) -> Option<&'a Node> { it.stack.clear(); it.next() }
"""


def cases(rows, prefix=""):
    start = prefix + "RBTree_K__V__iter"
    step = prefix + "RBTreeIterator__a__K__V__next"
    calls = [(start + "<i32, u32>", step + "<i32, u32>")]
    if not prefix:
        calls.extend([(start + "__i32_u32", step + "__i32_u32"), ("start", "step"), ("begin", "advance")])
    tests = []
    for line in rows:
        root, nodes, trace = ast.literal_eval(line)
        assert len(trace) == len(nodes) + 3
        for begin, advance in calls:
            body = [graph(root, nodes), f"let state = {begin}(tree)", f"assert state.0.len() == {len(nodes)}u64"]
            for i, (item, stack) in enumerate(trace):
                if i:
                    want = f"Option<u64>.Some({item}u64)" if item else "Option<u64>.None"
                    body.append(f"assert {advance}(mut state) == {want}")
                body.append(f"assert state.1.len() == {len(stack)}u64")
                for j, index in enumerate(stack):
                    body.append(f"assert state.1[{j}] == {index}u64")
                if item:
                    key, value = nodes[item - 1][:2]
                    body.append(f"assert state.0[{item-1}].key == {key}i32")
                    body.append(f"assert state.0[{item-1}].value == {value}u32")
            tests.append('test "cursor %d" {\n    %s\n}' % (len(tests), "\n    ".join(body)))
    return tests


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned Rust")
class TreeCursor(unittest.TestCase):
    def test_cursor(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, source() + WRAPPERS + NEGATIVE, DRIVER)
            self.assertEqual(len(rows), 13)
            meta = json.loads((port / "translation.json").read_text())
            free = {f["rust"]: f["todo"] for f in meta["functions"] if "::" not in f["rust"]}
            self.assertEqual({f for f in free if not free[f]},
                             LINK_UPDATES | {"start", "begin", "step", "advance"})
            for name in ("local", "alias", "changed", "affine", "twice", "overlap", "callback", "escape", "pointer", "edit"):
                self.assertTrue(free[name])
            native(root, port, cases(rows))
            with (port / "port.blood").open("a") as module:
                for i, stack in enumerate(("0u64", "2u64, 1u64")):
                    module.write(f"""
test "bad stack {i}" {{
    {graph(1, [(5, 1, 0, 0, 0, 0)])}
    let ids: Vec<u64> = [{stack}]
    let state = (tree.1.clone(), ids)
    let _ = advance(mut state)
}}
""")
            for i in range(2):
                result = subprocess.run(
                    ["blood", "test", f"baport.bad stack {i}", "--engine", "native",
                     "--db", root / f"trap{i}"], cwd=port, capture_output=True, text=True,
                    env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                )
                output = result.stdout + result.stderr
                self.assertIn("executed=1 passed=0 failed=1 skipped=0 refused=0", output)
                self.assertIn("blood trap:", output)

    def test_reversed_links(self):
        mirrored = source().replace("node = (*node).left;", "node = (*node).right;")
        mirrored = mirrored.replace("let mut next = node.right;", "let mut next = node.left;")
        mirrored = mirrored.replace("next = (*next).left;", "next = (*next).right;")
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, mirrored + WRAPPERS, DRIVER)
            self.assertEqual(len(rows), 13)
            native(root, port, cases(rows))

    def test_unproved_stack_operations(self):
        for old, new, blocked in (
            ("iterator.stack.push(&*node);", "iterator.stack.push(&*node.add(0));", ("iter", "start", "begin")),
            ("iterator.stack.push(&*node);", "println!(\"init\"); iterator.stack.push(&*node);", ("iter", "start", "begin")),
            ("next = (*next).left;", "next = { (*next).color = Color::Black; (*next).left };", ("next", "step", "advance")),
            ("self.stack.push(&*next);", "self.stack.push(node);", ("next", "step", "advance")),
        ):
            with self.subTest(new=new), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                path = root / "input.rs"
                path.write_text(source().replace(old, new, 1) + WRAPPERS)
                subprocess.run([*CLI, path, root / "port"], check=True, stdout=subprocess.DEVNULL)
                meta = json.loads((root / "port/translation.json").read_text())
                rows = [r for r in meta["functions"] if r["rust"].split("::")[-1] in blocked]
                self.assertEqual(len(rows), 3)
                self.assertTrue(all(r["todo"] for r in rows), rows)


if __name__ == "__main__":
    unittest.main()
