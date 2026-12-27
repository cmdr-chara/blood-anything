import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

SOURCE = r'''
struct TreeNode {
    value: u8,
    left: Option<Box<TreeNode>>,
    right: Option<Box<TreeNode>>,
}

impl TreeNode {
    fn new(value: u8) -> Self {
        TreeNode { value, left: None, right: None }
    }
}

struct BinarySearchTree {
    root: Option<Box<TreeNode>>,
}

impl BinarySearchTree {
    fn new() -> Self {
        BinarySearchTree { root: None }
    }

    fn insert(&mut self, value: u8) {
        self.root = Some(Self::insert_recursive(self.root.take(), value));
    }

    fn insert_recursive(root: Option<Box<TreeNode>>, value: u8) -> Box<TreeNode> {
        match root {
            None => Box::new(TreeNode::new(value)),
            Some(mut node) => {
                if value <= node.value {
                    node.left = Some(Self::insert_recursive(node.left.take(), value));
                } else {
                    node.right = Some(Self::insert_recursive(node.right.take(), value));
                }
                node
            }
        }
    }

    fn in_order_traversal(&self, result: &mut Vec<u8>) {
        Self::in_order_recursive(&self.root, result);
    }

    fn in_order_recursive(root: &Option<Box<TreeNode>>, result: &mut Vec<u8>) {
        if let Some(node) = root {
            Self::in_order_recursive(&node.left, result);
            result.push(node.value);
            Self::in_order_recursive(&node.right, result);
        }
    }
}


pub fn make_leaf(value: u8) -> Box<TreeNode> {
    Box::new(TreeNode::new(value))
}

pub fn effect_assignment(mut node: Box<TreeNode>, value: u8, counter: &mut u8) -> (Box<TreeNode>, u8) {
    node.value = {
        *counter += 1;
        value
    };
    (node, *counter)
}

pub fn tree_sort(arr: &mut Vec<u8>) {
    let mut tree = BinarySearchTree::new();
    for elem in arr.iter().cloned() {
        tree.insert(elem);
    }
    let mut result = Vec::new();
    tree.in_order_traversal(&mut result);
    *arr = result;
}
'''

ORACLE_MAIN = r'''
fn show(v: &[u8]) -> String {
    if v.is_empty() { "-".into() } else { v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",") }
}
fn main() {
    let cases: Vec<Vec<u8>> = vec![
        vec![],
        vec![8],
        vec![1, 2, 3, 4, 5],
        vec![5, 4, 3, 2, 1],
        vec![9, 6, 10, 11, 2, 19],
        vec![3, 1, 3, 2, 1, 0, 255, 7],
        vec![2, 2, 2],
    ];
    for mut arr in cases {
        let input = show(&arr);
        tree_sort(&mut arr);
        println!("{} {}", input, show(&arr));
    }
    for (base, value, initial) in [(0u8, 7u8, 0u8), (20, 200, 4), (255, 3, 8)] {
        let mut counter = initial;
        let (out, seen) = effect_assignment(make_leaf(base), value, &mut counter);
        println!("effect {} {} {} {} {} {}", base, value, initial, out.value, seen, counter);
    }
}
'''


GENERIC_RECURSIVE_SOURCE = r"""
struct TreeNode<T> {
    value: T,
    left: Option<Box<TreeNode<T>>>,
    right: Option<Box<TreeNode<T>>>,
}
impl<T> TreeNode<T> {
    fn new(value: T) -> Self { TreeNode { value, left: None, right: None } }
}
struct BinarySearchTree<T> { root: Option<Box<TreeNode<T>>> }
impl<T: Ord + Clone> BinarySearchTree<T> {
    fn new() -> Self { BinarySearchTree { root: None } }
    fn insert(&mut self, value: T) { self.root = Some(Self::insert_recursive(self.root.take(), value)); }
    fn insert_recursive(root: Option<Box<TreeNode<T>>>, value: T) -> Box<TreeNode<T>> {
        match root {
            None => Box::new(TreeNode::new(value)),
            Some(mut node) => {
                if value <= node.value { node.left = Some(Self::insert_recursive(node.left.take(), value)); }
                else { node.right = Some(Self::insert_recursive(node.right.take(), value)); }
                node
            }
        }
    }
    fn in_order_traversal(&self, result: &mut Vec<T>) { Self::in_order_recursive(&self.root, result); }
    fn in_order_recursive(root: &Option<Box<TreeNode<T>>>, result: &mut Vec<T>) {
        if let Some(node) = root {
            Self::in_order_recursive(&node.left, result);
            result.push(node.value.clone());
            Self::in_order_recursive(&node.right, result);
        }
    }
}
pub fn tree_sort<T: Ord + Clone>(arr: &mut Vec<T>) {
    let mut tree = BinarySearchTree::new();
    for elem in arr.iter().cloned() { tree.insert(elem); }
    let mut result = Vec::new();
    tree.in_order_traversal(&mut result);
    *arr = result;
}

pub fn concrete_tree_sort(arr: &mut Vec<u8>) { tree_sort(arr); }
"""

NEGATIVE_SOURCE = r'''
use std::cell::Cell;

pub struct Node {
    pub left: Option<Box<Node>>,
    pub value: u8,
}

pub struct Interior {
    pub cell: Cell<u8>,
    pub next: Option<Box<Interior>>,
}

pub fn computed(nodes: &mut Vec<Box<Node>>, replacement: Option<Box<Node>>) {
    nodes[0].left = replacement;
}

pub fn borrowed(node: &mut Box<Node>, replacement: Option<Box<Node>>) {
    node.left = replacement;
}

pub fn interior(mut node: Box<Interior>) -> Box<Interior> {
    node.cell = Cell::new(3);
    node
}

pub fn replace_left(mut node: Box<Node>, replacement: Box<Node>) -> Option<Box<Node>> {
    node.left.replace(replacement)
}
'''


def vec(text, suffix="u8"):
    if text == "-":
        return "[]"
    return "[" + ",".join(f"{part}{suffix}" for part in text.split(",")) + "]"


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class BoxFieldWriteback(unittest.TestCase):
    def translate(self, source: Path, port: Path):
        translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
        self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
        return json.loads((port / "translation.json").read_text())

    def test_tree_insert_box_fields_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "tree.rs"
            source.write_text(SOURCE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertEqual(len(rows), 10)

            port = root / "port"
            report = self.translate(source, port)
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            for name in ["tree_sort"]:
                self.assertIsNone(todos[name], name)

            lines = ["namespace baport", "", 'test "box field writeback tree sort" {']
            for index, row in enumerate(rows):
                parts = row.split()
                if parts[0] == "effect":
                    _, base, value, initial, expected, seen, final = parts
                    lines.append(f"    let counter{index} = {initial}u8")
                    lines.append(f"    let effect{index} = effect_assignment(make_leaf({base}u8), {value}u8, mut counter{index})")
                    lines.append(f"    assert effect{index}.0.get().value == {expected}u8")
                    lines.append(f"    assert effect{index}.1 == {seen}u8")
                    lines.append(f"    assert counter{index} == {final}u8")
                else:
                    input_text, expected = parts
                    lines.append(f"    let input{index}: Vec<u8> = {vec(input_text)}")
                    lines.append(f"    tree_sort(mut input{index})")
                    lines.append(f"    assert input{index} == {vec(expected)}")
            lines.append("}")
            (port / "tree_test.blood").write_text("\n".join(lines) + "\n")

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "box field writeback tree sort"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1", native.stdout + native.stderr)

    def test_unproven_box_write_places_stay_blocked(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "negative.rs"
            source.write_text(NEGATIVE_SOURCE)
            report = self.translate(source, root / "port")
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            for name in ["computed", "borrowed", "replace_left"]:
                self.assertEqual(todos[name], "mutable Box dereference", name)
            self.assertEqual(todos["interior"], "unsupported box std::boxed::Box<Interior>")

    def test_generic_recursive_tree_stays_blocked_even_when_instantiated(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "generic_tree.rs"
            source.write_text(GENERIC_RECURSIVE_SOURCE)
            report = self.translate(source, root / "port")
            todos = {item["name"]: item["todo"] for item in report["functions"]}
            for name in [
                "TreeNode_T__new",
                "BinarySearchTree_T__new",
                "BinarySearchTree_T__insert",
                "BinarySearchTree_T__insert_recursive",
                "BinarySearchTree_T__in_order_traversal",
                "BinarySearchTree_T__in_order_recursive",
                "tree_sort",
            ]:
                self.assertEqual(todos[name], "recursive generic type", name)
            self.assertEqual(todos["concrete_tree_sort"], "blocked by tree_sort__u8")
            instances = {item["name"]: item["todo"] for item in report["instances"]}
            self.assertEqual(instances["tree_sort__u8"], "recursive generic type")
            self.assertEqual(instances["BinarySearchTree_T__new__u8"], "recursive generic type")



if __name__ == "__main__":
    unittest.main()
