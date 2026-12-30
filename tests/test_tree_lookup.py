"""Replay point queries on the actual node topology produced by Rust."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native, translate_and_run
from test_initial_records import pinned
from test_recursive_branch_argument import CHECKOUT
from test_typed import CLI, installed


LINK_UPDATES = {"left_rotate", "right_rotate", "replace_node", "insert_fixup", "delete_fixup"}

WRAPPERS = """
type Tree = RBTree<i32, u32>;
pub fn read<'a>(tree: &'a Tree, key: &i32) -> Option<&'a u32> { tree.find(key) }
pub fn forward<'a>(tree: &'a Tree, key: &i32) -> Option<&'a u32> { read(tree, key) }
"""

DRIVER = """
fn emit(tree: &Tree) {
    let mut nodes = tree.iter().collect::<Vec<_>>();
    nodes.reverse();
    let id = |p: *mut RBNode<i32,u32>| {
        if p.is_null() { return 0; }
        1 + nodes.iter().position(|&v| std::ptr::eq(v,p)).unwrap()
    };
    let data = nodes.iter().map(|node| (node.key, node.value,
        matches!(node.color, Color::Red) as u8, id(node.parent), id(node.left), id(node.right)))
        .collect::<Vec<_>>();
    for key in [i32::MIN, -4, -1, 0, 2, 3, 5, 7, 8, i32::MAX] {
        let value = forward(tree, &key).map(|&x| i64::from(x)).unwrap_or(-1);
        println!("{} {key} {value} {data:?}", id(tree.root));
    }
}
fn main() {
    let mut tree = Tree::new();
    emit(&tree);
    for (i,k) in [5, 3, 2, 0, -4, i32::MAX, 7, 8, i32::MIN, 5].into_iter().enumerate() {
        tree.insert(k, if i == 9 { u32::MAX } else { i as u32 });
        emit(&tree);
    }
}
"""

NEGATIVE = """
pub fn local(k: &i32) -> bool { Tree::new().find(k).is_none() }
pub fn mutation<'a>(tree: &'a mut Tree, k: &i32) -> Option<&'a u32> {
    tree.insert(*k, 1); tree.find(k)
}
pub fn alias<'a>(tree: &'a Tree, k: &i32) -> Option<&'a u32> {
    let alias = tree; alias.find(k)
}
pub fn computed<'a>(tree: &'a Tree, k: &i32) -> Option<&'a u32> { tree.find(&(k + 1)) }
pub fn callback<'a>(tree: &'a Tree, k: &i32) -> Option<&'a u32> {
    tree.find(k).map(|v| { println!("read"); v })
}
pub fn raw(tree: &Tree) -> *mut RBNode<i32,u32> { tree.root }
pub fn overlap<'a>(tree: &'a Tree, k: &i32) -> (Option<&'a u32>, Option<&'a u32>) {
    (tree.find(k), tree.find(k))
}
pub fn affine<'a>(tree: &'a RBTree<i32,String>, k: &i32) -> Option<&'a String> { tree.find(k) }
#[derive(Eq, PartialEq, PartialOrd)]
pub struct Other(i32);
impl Ord for Other {
    fn cmp(&self, rhs: &Self) -> Ordering { println!("cmp"); self.0.cmp(&rhs.0) }
}
pub fn custom<'a>(tree: &'a RBTree<Other,u32>, k: &Other) -> Option<&'a u32> { tree.find(k) }
"""


def graph(root, rows):
    nodes = []
    for key, value, red, parent, left, right in rows:
        color = "Red" if red else "Black"
        nodes.append(f"""RBNode<i32, u32> {{ key: {key}i32, value: {value}u32, color: Color.{color},
            parent: {parent}u64, left: {left}u64, right: {right}u64 }}""")
    return f"""let header = RBTree<i32, u32> {{ root: {root}u64 }}
    let nodes: Vec<RBNode<i32, u32>> = [{', '.join(nodes)}]
    let tree = (header, nodes)"""


def cases(rows, prefix=""):
    name = prefix + "RBTree_K__V__find"
    calls = [name + "<i32, u32>"]
    if not prefix:
        calls.extend([name + "__i32_u32", "read", "forward"])
    tests = []
    for line in rows:
        root, key, value, data = line.split(" ", 3)
        nodes = json.loads(data.replace("(", "[").replace(")", "]"))
        want = "Option<u32>.None" if value == "-1" else f"Option<u32>.Some({value}u32)"
        for call in calls:
            tests.append(f"""test "point query {len(tests)}" {{
    {graph(root, nodes)}
    assert {call}(tree, {key}i32) == {want}
}}""")
    return tests


def source():
    return "#![allow(unsafe_op_in_unsafe_fn)]\n" + pinned("rb_tree")


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned Rust")
class TreeLookup(unittest.TestCase):
    def test_queries(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, source() + WRAPPERS + NEGATIVE, DRIVER)
            self.assertEqual(len(rows), 110)
            meta = json.loads((port / "translation.json").read_text())
            free = {f["rust"]: f["todo"] for f in meta["functions"] if "::" not in f["rust"]}
            self.assertEqual({f for f in free if not free[f]}, LINK_UPDATES | {"read", "forward"})
            for name in ("local", "mutation", "alias", "computed", "callback", "raw", "overlap", "affine", "custom"):
                self.assertTrue(free[name])
            native(root, port, cases(rows))
            with (port / "port.blood").open("a") as module:
                for i, nodes in enumerate([[], [(5, 1, 0, 2, 0, 0)]]):
                    module.write(f"""
test "bad link {i}" {{
    {graph(1, nodes)}
    let _ = read(tree, 5i32)
}}
""")
            for i in range(2):
                result = subprocess.run(
                    ["blood", "test", f"baport.bad link {i}", "--engine", "native",
                     "--db", root / f"trap{i}"], cwd=port, capture_output=True, text=True,
                    env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                )
                output = result.stdout + result.stderr
                self.assertIn("executed=1 passed=0 failed=1 skipped=0 refused=0", output)
                self.assertIn("blood trap:", output)

    def test_unproved_step(self):
        for change in ("{ println!(\"visit\"); (*node).right }", "(*node.add(1)).right",
                       "{ (*node).color = Color::Black; (*node).right }"):
            with self.subTest(change=change), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                path = root / "input.rs"
                path.write_text(source().replace("=> (*node).right,", "=> " + change + ",", 1) + WRAPPERS)
                subprocess.run([*CLI, path, root / "port"], check=True, stdout=subprocess.DEVNULL)
                meta = json.loads((root / "port/translation.json").read_text())
                rows = [r for r in meta["functions"] if r["rust"].split("::")[-1] in ("find", "read", "forward")]
                self.assertEqual(len(rows), 3)
                self.assertTrue(all(r["todo"] for r in rows), rows)


if __name__ == "__main__":
    unittest.main()
