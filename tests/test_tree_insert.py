"""Preserve the address-to-index map across insertions, including duplicate updates."""

import ast
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native, translate_and_run
from test_recursive_branch_argument import CHECKOUT
from test_tree_lookup import graph, source
from test_tree_write import check_tree
from test_typed import CLI, installed


WRAPPERS = """
type Tree = RBTree<i32, u32>;
pub fn add(tree: &mut Tree, key: i32, value: u32) { tree.insert(key, value) }
pub fn forward(tree: &mut Tree, key: i32, value: u32) { add(tree, key, value) }
"""

NEGATIVE = """
pub fn other(tree: &mut Tree, key: i32, value: u32) { Tree::new().insert(key, value); }
pub fn twice(tree: &mut Tree, key: i32, value: u32) {
    tree.insert(key, value);
    tree.insert(key, value);
}
pub fn alias(tree: &mut Tree, key: i32, value: u32) { let t = tree; t.insert(key, value) }
pub fn computed(tree: &mut Tree, key: i32, value: u32) { tree.insert(key + 1, value) }
pub fn effect(tree: &mut Tree, key: i32, value: u32) {
    tree.insert(key, { println!("value"); value })
}
pub fn affine(tree: &mut RBTree<i32, String>, key: i32, value: String) { tree.insert(key, value) }
pub fn escape(tree: &mut Tree, key: i32, value: u32) -> *mut RBNode<i32, u32> {
    tree.insert(key, value);
    tree.root
}
#[derive(Copy, Clone, Eq, PartialEq, PartialOrd)]
pub struct Loud(i32);
impl Ord for Loud {
    fn cmp(&self, rhs: &Self) -> Ordering { println!("cmp"); self.0.cmp(&rhs.0) }
}
pub fn custom(tree: &mut RBTree<Loud, u32>, key: Loud, value: u32) { tree.insert(key, value) }
"""

DRIVER = """
fn main() {
    for keys in [
        &[5, 3, 2, 0, -4, i32::MAX, 7, 8, i32::MIN, 5, 8, 2][..],
        &[1, 4, 2, 3, 7, 5, 6, 9, 8, 5, 9, 1],
        &[10, 2, 4, 6, 8, 0, 3, 1, 4, 3, 1, 0],
    ] {
        let mut tree = Tree::new();
        let mut ids = vec![];
        for (i, &key) in keys.iter().enumerate() {
            let value = if i == keys.len() - 1 { u32::MAX } else { i as u32 };
            forward(&mut tree, key, value);
            let mut pending = vec![tree.root];
            let mut seen = vec![];
            while let Some(p) = pending.pop() {
                if p.is_null() { continue; }
                assert!(!seen.contains(&p));
                seen.push(p);
                if !ids.contains(&p) { ids.push(p); }
                unsafe { pending.extend([(*p).left, (*p).right]); }
            }
            assert_eq!(ids.len(), seen.len());
            let id = |p: *mut RBNode<i32, u32>| if p.is_null() { 0 }
                else { 1 + ids.iter().position(|&q| p == q).unwrap() };
            let nodes = ids.iter().map(|&p| {
                let n = unsafe { &*p };
                (n.key, n.value, matches!(n.color, Color::Red) as u8,
                 id(n.parent), id(n.left), id(n.right))
            }).collect::<Vec<_>>();
            println!("({i}, {key}, {value}, {}, {nodes:?})", id(tree.root));
        }
        for node in ids { unsafe { drop(Box::from_raw(node)); } }
    }
}
"""


def cases(rows, prefix=""):
    name = prefix + "RBTree_K__V__insert"
    entries = [name + "<i32, u32>"]
    if not prefix:
        entries.extend([name + "__i32_u32", "add", "forward"])
    tests = []
    for entry in entries:
        for line in rows:
            index, key, value, root, nodes = ast.literal_eval(line)
            if index == 0:
                body = [graph(0, [])]
            body.append(f"{entry}(mut tree, {key}i32, {value}u32)")
            body.extend(check_tree(root, nodes))
            if index == 11:
                tests.append('test "insertion %d" {\n    %s\n}' % (len(tests), "\n    ".join(body)))
    assert len(tests) == 3 * len(entries)
    return tests


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned Rust")
class TreeInsert(unittest.TestCase):
    def test_insert(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, source() + WRAPPERS + NEGATIVE, DRIVER)
            self.assertEqual(len(rows), 36)
            meta = json.loads((port / "translation.json").read_text())
            free = {f["rust"]: f["todo"] for f in meta["functions"] if "::" not in f["rust"]}
            for name in ("other", "twice", "alias", "computed", "effect", "affine", "escape", "custom"):
                self.assertTrue(free[name])
            native(root, port, cases(rows))

    def test_unproved_allocations(self):
        for old, new in [
            ("use std::boxed::Box;", "use std::boxed::Box;\n#[global_allocator] static A: std::alloc::System = std::alloc::System;"),
            ("Box::into_raw(Box::new(RBNode::new(key, value)))", "null_mut()"),
            ("Box::into_raw(Box::new(RBNode::new(key, value)))", "parent"),
            ("RBNode::new(key, value)", "{ let make = RBNode::new; make(key, value) }"),
            ("RBNode::new(key, value)", "RBNode::new(key, { println!(\"v\"); value })"),
            ("Box::into_raw(Box::new(RBNode::new(key, value)))",
             "Box::into_raw(Box::new(RBNode::new(key, value))).add(1)"),
            ("(*node).value = value;", "(*node).value = value; println!(\"overwrite\");"),
            ("insert_fixup(self, node);", "insert_fixup(self, node.add(1));"),
        ]:
            with self.subTest(change=new), tempfile.TemporaryDirectory() as directory:
                path = Path(directory) / "input.rs"
                self.assertIn(old, source())
                path.write_text(source().replace(old, new, 1) + WRAPPERS)
                port = path.parent / "port"
                subprocess.run([*CLI, path, port], stdout=subprocess.DEVNULL, check=True)
                meta = json.loads((port / "translation.json").read_text())
                blocked = [f for f in meta["functions"] if f["rust"] in ("add", "forward")
                           or f["rust"].endswith("::insert")]
                self.assertEqual(len(blocked), 3)
                self.assertTrue(all(f["todo"] for f in blocked), blocked)


if __name__ == "__main__":
    unittest.main()
