"""Replay Rust deletion sequences, preserving the allocation IDs of surviving nodes."""

import ast
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native, translate_and_run
from test_recursive_branch_argument import CHECKOUT
from test_tree_lookup import graph, source
from test_typed import CLI, installed


WRAPPERS = """
type Tree = RBTree<i32, u32>;
pub fn remove(tree: &mut Tree, key: &i32) { tree.delete(key) }
pub fn forward(tree: &mut Tree, key: &i32) { remove(tree, key) }
"""

NEGATIVE = """
pub fn alias(tree: &mut Tree, key: &i32) { let other = tree; other.delete(key) }
pub fn local(key: &i32) { Tree::new().delete(key) }
pub fn computed(tree: &mut Tree, key: &i32) { tree.delete(&(key + 1)) }
pub fn twice(tree: &mut Tree, key: &i32) { tree.delete(key); tree.delete(key) }
pub fn effect(tree: &mut Tree, key: &i32) { tree.delete({println!("key"); key}) }
pub fn affine(tree: &mut RBTree<i32, String>, key: &i32) { tree.delete(key) }
pub fn escape(tree: &mut Tree, key: &i32) -> *mut RBNode<i32, u32> {
    tree.delete(key); tree.root
}
pub fn borrow<'a>(tree: &'a mut Tree, key: &i32) -> Option<&'a u32> {
    tree.delete(key); tree.find(key)
}
#[derive(Copy, Clone, Eq, PartialEq, PartialOrd)]
pub struct Loud(i32);
impl Ord for Loud {
    fn cmp(&self, rhs: &Self) -> Ordering { println!("cmp"); self.0.cmp(&rhs.0) }
}
pub fn custom(tree: &mut RBTree<Loud, u32>, key: &Loud) { tree.delete(key) }
"""

DRIVER = """
fn run(keys: &[i32], deletions: &[i32]) {
    let mut tree = Tree::new();
    for (i, &key) in keys.iter().enumerate() {
        tree.insert(key, u32::MAX - i as u32);
    }
    let mut ids: Vec<_> = tree.iter().map(|n| std::ptr::from_ref(n).addr()).collect();
    ids.reverse();
    let id = |p: *mut RBNode<i32, u32>| if p.is_null() { 0 }
        else { 1 + ids.iter().position(|&q| p.addr() == q).unwrap() };
    let mut live = keys.to_vec();
    for (i, key) in std::iter::once(0).chain(deletions.iter().copied()).enumerate() {
        if i != 0 {
            forward(&mut tree, &key);
            live.retain(|&v| v != key);
        }
        let mut nodes = vec![];
        for n in tree.iter() {
            assert!(live.contains(&n.key));
            nodes.push((id(std::ptr::from_ref(n).cast_mut()), n.key, n.value,
                        matches!(n.color, Color::Red) as u8, id(n.parent), id(n.left), id(n.right)));
        }
        assert_eq!(nodes.len(), live.len());
        nodes.sort_by_key(|n| n.0);
        println!("({i}, {key}, {}, {nodes:?})", id(tree.root));
    }
    let mut remaining = vec![tree.root];
    while let Some(p) = remaining.pop() {
        if !p.is_null() {
            let node = unsafe { Box::from_raw(p) };
            remaining.extend([node.left, node.right]);
        }
    }
}
fn main() {
    run(&[], &[0, -1]);
    run(&[i32::MIN], &[0, i32::MIN, i32::MIN]);
    run(&[3, 4], &[3, 4]);
    run(&[3, 2], &[3, 2]);
    run(&[3, 2, 4, 5], &[3, 4, 5, 2]);
    run(&[5, 3, 8, 1, 4, 6, i32::MAX, 7], &[5, 5, 8, 1, 3, 4, 6, 7, i32::MAX]);
    run(&[4, 2, 5, 0, 3, -1, 1, -2, 6, 7, 8], &[1, 3, -1]);
    run(&(0..13).collect::<Vec<_>>(), &[1, 3, 5, 7, 11]);
}
"""


def snapshot(root, nodes):
    tree = graph(root, [node[1:] for node in nodes])
    return [tree, "let alive: Vec<bool> = [" + ", ".join(["true"] * len(nodes)) + "]",
            "let state = (tree, alive)"]


def cases(rows, prefix=""):
    name = prefix + "RBTree_K__V__delete"
    entries = [name + "<i32, u32>"]
    if not prefix:
        entries.extend([name + "__i32_u32", "remove", "forward"])
    tests = []
    for entry in entries:
        sequences = []
        for line in rows:
            i, key, root, nodes = ast.literal_eval(line)
            if i == 0:
                count = len(nodes)
                body = snapshot(root, nodes)
                sequences.append(body)
                continue
            body.extend([f"{entry}(mut state, {key}i32)",
                         f"assert state.0.0.root == {root}u64",
                         f"assert state.0.1.len() == {count}u64",
                         f"assert state.1.len() == {count}u64"])
            live = {n[0]: n[1:] for n in nodes}
            for index in range(count):
                at = f"state.0.1[{index}]"
                if index + 1 in live:
                    key, value, red, parent, left, right = live[index + 1]
                    body.extend([f"assert state.1[{index}]", f"assert {at}.key == {key}i32",
                                 f"assert {at}.value == {value}u32",
                                 f"assert {at}.color is .{'Red' if red else 'Black'}"])
                else:
                    parent = left = right = 0
                    body.append(f"assert state.1[{index}] == false")
                body.extend([f"assert {at}.parent == {parent}u64",
                             f"assert {at}.left == {left}u64", f"assert {at}.right == {right}u64"])
        for body in sequences:
            tests.append('test "reclaim %d" {\n    %s\n}' % (len(tests), "\n    ".join(body)))
    assert len(tests) == 8 * len(entries)
    return tests


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned Rust")
class TreeDelete(unittest.TestCase):
    def test_delete(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, source() + WRAPPERS + NEGATIVE, DRIVER)
            self.assertEqual(len(rows), 38)
            meta = json.loads((port / "translation.json").read_text())
            free = {f["rust"]: f["todo"] for f in meta["functions"] if "::" not in f["rust"]}
            for name in ("alias", "local", "computed", "twice", "effect", "affine", "escape", "borrow", "custom"):
                self.assertTrue(free[name])
            native(root, port, cases(rows))

    def test_invalid_rows(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, _ = translate_and_run(root, source() + WRAPPERS, "fn main() {}")
            for i, (entry, link, flags) in enumerate([
                (1, 0, []), (1, 0, [False]), (2, 0, [True]), (1, 2, [True]),
                (0, 1, [False]), (1, 2, [True, False]),
            ]):
                nodes = [(3, 1, 0, 0, link, 0)] + [(1, 0, 0, 0, 0, 0)] * (len(flags) == 2)
                with (port / "port.blood").open("a") as module:
                    module.write(f"""
test "invalid row {i}" {{
    {graph(entry, nodes)}
    let live: Vec<bool> = {json.dumps(flags)}
    let state = (tree, live)
    forward(mut state, 3i32)
}}
""")
                result = subprocess.run(
                    ["blood", "test", f"baport.invalid row {i}", "--engine", "native",
                     "--db", root / f"trap{i}"], cwd=port, capture_output=True, text=True,
                    env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                )
                output = result.stdout + result.stderr
                self.assertIn("executed=1 passed=0 failed=1 skipped=0 refused=0", output)
                self.assertIn("blood trap:", output)

    def test_unproved_delete(self):
        for old, new in [
            ("use std::boxed::Box;", "use std::boxed::Box;\n#[global_allocator] static A: std::alloc::System = std::alloc::System;"),
            ("drop(Box::from_raw(node))", "std::mem::forget(Box::from_raw(node))"),
            ("Box::from_raw(node)", "Box::from_raw(node.add(1))"),
            ("Box::from_raw(node)", "Box::from_raw(parent)"),
            ("Box::from_raw(node)", "{ let f = Box::from_raw; f(node) }"),
            ("let cl = (*node).left;", 'let cl = { println!("cl"); (*node).left };'),
            ("replace_node(self, parent, node, cr)", "replace_node(self, parent.add(1), node, cr)"),
            ("delete_fixup(self, parent)", "delete_fixup(self, parent.add(1))"),
            ("delete_fixup(self, parent)", "delete_fixup(self, node)"),
            ("delete_fixup(self, parent)", 'println!("fixup"); delete_fixup(self, parent)'),
            ("(*(*victim).right).color", "(*(*victim).right.add(1)).color"),
        ]:
            with self.subTest(change=new), tempfile.TemporaryDirectory() as directory:
                path = Path(directory) / "input.rs"
                self.assertIn(old, source())
                path.write_text(source().replace(old, new, 1) + WRAPPERS)
                port = path.parent / "port"
                subprocess.run([*CLI, path, port], stdout=subprocess.DEVNULL, check=True)
                meta = json.loads((port / "translation.json").read_text())
                blocked = [f for f in meta["functions"] if f["rust"].split("::")[-1]
                           in ("remove", "forward", "delete")]
                self.assertEqual(len(blocked), 3)
                self.assertTrue(all(f["todo"] for f in blocked), blocked)


if __name__ == "__main__":
    unittest.main()
