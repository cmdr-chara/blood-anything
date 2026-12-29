"""Differential tests for in-place updates on a numbered node table."""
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
from test_typed import installed


WRAPPERS = """
type Tree = RBTree<i32, u32>;
type Node = RBNode<i32, u32>;
pub unsafe fn turn_left(tree: &mut Tree, x: *mut Node) { left_rotate(tree, x) }
pub unsafe fn turn_right(tree: &mut Tree, x: *mut Node) { right_rotate(tree, x) }
pub unsafe fn forward(tree: &mut Tree, x: *mut Node) { turn_left(tree, x) }
pub unsafe fn post_insert(tree: &mut Tree, x: *mut Node) { insert_fixup(tree, x) }
pub unsafe fn post_delete(tree: &mut Tree, x: *mut Node) { delete_fixup(tree, x) }
pub unsafe fn rebalance(tree: &mut Tree, x: *mut Node) { post_delete(tree, x) }
pub unsafe fn change(tree: &mut Tree, p: *mut Node, old: *mut Node, new: *mut Node) {
    replace_node(tree, p, old, new)
}
"""

NEGATIVE = """
pub unsafe fn computed_tag(tree: &mut Tree, x: *mut Node) {
    (*x).color = { println!("effect"); Color::Red };
}
pub unsafe fn guarded(tree: &mut Tree, x: *mut Node) {
    if matches!((*x).color, Color::Red if (*x).left.is_null()) { tree.root = x; }
}
pub unsafe fn mut_borrow(tree: &mut Tree, x: *mut Node) {
    let color = &mut (*x).color;
    insert_fixup(tree, x);
    *color = Color::Black;
}
pub unsafe fn different_owner(tree: &mut Tree, x: *mut Node) {
    loop { left_rotate(&mut Tree::new(), x); break; }
}
pub unsafe fn calculated(tree: &mut Tree, x: *mut Node) {
    loop { left_rotate(tree, x.add(2)); break; }
}
pub unsafe fn indirect(tree: &mut Tree, x: *mut Node) {
    let call = insert_fixup;
    loop { call(tree, x); break; }
}
pub unsafe fn alias(tree: &mut Tree, x: *mut Node) { let other = tree; left_rotate(other,x) }
pub unsafe fn address(tree: &mut Tree, x: *mut Node) { left_rotate(tree, x.add(1)) }
pub unsafe fn side_effect(tree: &mut Tree, x: *mut Node) { println!("rotate"); left_rotate(tree, x) }
pub unsafe fn escape(tree: &mut Tree, x: *mut Node) -> *mut Node { left_rotate(tree, x); x }
pub unsafe fn free_node(tree: &mut Tree, x: *mut Node) { drop(Box::from_raw(x)); }
pub unsafe fn destroy(tree: &mut Tree, x: *mut Node) { (*x).value = 0; }
pub unsafe fn forged(tree: &mut Tree, x: *mut Node) { tree.root = 1usize as *mut Node; }
pub unsafe fn overlap(tree: &mut Tree, x: *mut Node) { let p = &mut (*x).left; *p = x; }
pub unsafe fn clone_tree(tree: &mut Tree, x: *mut Node) { left_rotate(&mut Tree::new(), x); }
pub unsafe fn other(tree: &mut Tree, x: *mut Node, y: *mut Node) { left_rotate(tree, y); }
"""

DRIVER_PREFIX = """
fn observe(kind: usize, links: Vec<(usize, usize, usize)>, root: usize, args: Vec<usize>) {
    let red = (2..=links.len()).step_by(2).collect::<Vec<_>>();
    run(kind, links, root, args, &red);
}
fn run(kind: usize, links: Vec<(usize, usize, usize)>, root: usize, args: Vec<usize>, red: &[usize]) {
    let mut storage = (0..links.len()).map(|i| Box::new(Node::new(i as i32 % 3 - 1, 42)))
        .collect::<Vec<_>>();
    let ids = storage.iter_mut().map(|n| &mut **n as *mut Node).collect::<Vec<_>>();
    let ptr = |id: usize| if id == 0 { null_mut() } else { ids[id - 1] };
    let id = |p: *mut Node| if p.is_null() { 0 } else { 1 + ids.iter().position(|&q| p == q).unwrap() };
    let mut tree = Tree { root: ptr(root) };
    for (i, &(parent, left, right)) in links.iter().enumerate() {
        let node = ids[i];
        unsafe {
            (*node).color = if red.contains(&(i + 1)) { Color::Red } else { Color::Black };
            (*node).parent = ptr(parent);
            (*node).left = ptr(left);
            (*node).right = ptr(right);
        }
    }
    let dump = || ids.iter().map(|&p| {
        let n = unsafe { &*p };
        (n.key, n.value, matches!(n.color, Color::Red) as u8, id(n.parent), id(n.left), id(n.right))
    }).collect::<Vec<_>>();
    let before = dump();
    unsafe {
        match kind {
            0 => forward(&mut tree, ptr(args[0])),
            1 => turn_right(&mut tree, ptr(args[0])),
            3 => post_insert(&mut tree, ptr(args[0])),
            4 => rebalance(&mut tree, ptr(args[0])),
            _ => change(&mut tree, ptr(args[0]), ptr(args[1]), ptr(args[2])),
        }
    }
    println!("({kind}, {root}, {before:?}, {args:?}, {}, {:?})", id(tree.root), dump());
}
"""

DRIVER = DRIVER_PREFIX + """
fn main() {
    // Pivot 2, promoted child 1, optional parent 3 and inner subtree 4.
    for kind in [0, 1] {
        for side in [0, 1, 2] {
            for inner in [0, 4] {
                let parent = if side == 0 { 0 } else { 3 };
                let root = if side == 0 { 2 } else { 3 };
                let mut links = vec![(2, inner, 0), (parent, 0, 1), (0, 0, 0), (1, 0, 0)];
                if kind == 1 {
                    links[0] = (2, 0, inner);
                    links[1] = (parent, 1, 0);
                }
                if side == 1 { links[2].1 = 2; }
                if side == 2 { links[2].2 = 2; }
                observe(kind, links, root, vec![2]);
            }
        }
    }
    for new in [0, 1, 2] {
        observe(2, vec![(0,0,0),(0,0,0)], 2, vec![0,2,new]);
        observe(2, vec![(0,0,0),(3,0,0),(0,2,0)], 3, vec![3,2,new]);
        observe(2, vec![(0,0,0),(3,0,0),(0,0,2)], 3, vec![3,2,new]);
    }
}
"""


FIXUPS = DRIVER_PREFIX + """
fn main() {
    run(3, vec![(0,0,0)], 1, vec![1], &[1]);
    run(4, vec![], 0, vec![0], &[]);
    for mirror in [false, true] {
        let check = |kind, at, mut links: Vec<(usize,usize,usize)>, red: &[usize]| {
            if mirror {
                for (_, left, right) in &mut links { std::mem::swap(left, right); }
            }
            run(kind, links, 1, vec![at], red);
        };
        // Black parent, outer/inner grandchild, red uncle and propagation.
        check(3, 2, vec![(0,2,0),(1,0,0)], &[2]);
        check(3, 3, vec![(0,2,0),(1,3,0),(2,0,0)], &[2,3]);
        check(3, 3, vec![(0,2,0),(1,0,3),(2,0,0)], &[2,3]);
        check(3, 3, vec![(0,2,4),(1,3,0),(2,0,0),(1,0,0)], &[2,3,4]);
        check(3, 5, vec![(0,2,7),(1,3,8),(2,4,6),(3,5,0),(4,0,0),(3,0,0),(1,0,0),(2,0,0)],
              &[2,4,5,6]);
        // Missing child, black sibling with no red child, near, far or both.
        check(4, 1, vec![(0,0,2),(1,0,0)], &[]);
        check(4, 1, vec![(0,0,2),(1,3,0),(2,0,0)], &[3]);
        check(4, 1, vec![(0,0,2),(1,0,3),(2,0,0)], &[3]);
        check(4, 1, vec![(0,0,2),(1,3,4),(2,0,0),(2,0,0)], &[3,4]);
        check(4, 2, vec![(0,2,3),(1,0,4),(1,0,0),(2,0,0)], &[2]);
        check(4, 2, vec![(0,2,3),(1,0,4),(1,5,6),(2,0,0),(3,0,0),(3,0,0)], &[]);
    }
    // Red sibling on either side. The pinned right-child branch reloads
    // parent.right after rotating. Reach it after propagating to a live node.
    run(4, vec![(0,0,2),(1,3,4),(2,0,0),(2,0,0)], 1, vec![1], &[2]);
    run(4, vec![(0,2,3),(1,5,6),(1,0,4),(3,0,0),(2,0,0),(2,0,0)], 1, vec![3], &[2]);
}
"""


def check_tree(root, expected):
    body = [f"assert tree.0.root == {root}u64", f"assert tree.1.len() == {len(expected)}u64"]
    for i, (key, value, red, parent, left, right) in enumerate(expected):
        at = f"tree.1[{i}]"
        body.extend([f"assert {at}.key == {key}i32", f"assert {at}.value == {value}u32",
                     f"assert {at}.color is .{'Red' if red else 'Black'}",
                     f"assert {at}.parent == {parent}u64", f"assert {at}.left == {left}u64",
                     f"assert {at}.right == {right}u64"])
    return body


def cases(rows, full_port=False):
    tests = []
    for line in rows:
        kind, root, nodes, args, new_root, expected = ast.literal_eval(line)
        function = ("left_rotate", "right_rotate", "replace_node", "insert_fixup", "delete_fixup")[kind]
        entries = [function + "<i32, u32>"]
        if not full_port:
            wrapper = ("turn_left", "turn_right", "change", "post_insert", "post_delete")[kind]
            entries.extend([function + "__i32_u32", wrapper])
            if kind == 0:
                entries.append("forward")
            if kind == 4:
                entries.append("rebalance")
        arguments = ", ".join(f"{n}u64" for n in args)
        for entry in entries:
            body = [graph(root, nodes), f"{entry}(mut tree, {arguments})"]
            body.extend(check_tree(new_root, expected))
            tests.append('test "tree write %d %d" {\n    %s\n}' % (kind, len(tests), "\n    ".join(body)))
    return tests


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned Rust")
class TreeWrite(unittest.TestCase):
    def test_sequential_writes(self):
        # Use identical indices as well as distinct ones. The second read
        # must see the first write if the two pointers denote the same row.
        api = """
type Tree = RBTree<i32, u32>;
type Node = RBNode<i32, u32>;
pub unsafe fn rewire(tree: &mut Tree, a: *mut Node, b: *mut Node) {
    let old = (*a).right;
    (*a).right = a;
    let now = (*b).right;
    tree.root = now;
    (*a).right = old;
}
"""
        driver = """
fn main() {
    let mut a = Node::new(1, 2);
    let mut b = Node::new(3, 4);
    let x = &mut a as *mut Node;
    let y = &mut b as *mut Node;
    let mut tree = Tree::new();
    for other in [x, y] {
        unsafe { rewire(&mut tree, x, other); }
        println!("{}", (tree.root == x) as u8);
    }
}
"""
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, source() + api, driver)
            self.assertEqual(rows, ["1", "0"])
            tests = []
            for i, expected in enumerate(rows, 1):
                tests.append(f"""
test "alias {i}" {{
    {graph(0, [(1, 2, 1, 0, 0, 0), (3, 4, 1, 0, 0, 0)])}
    rewire(mut tree, 1u64, {i}u64)
    assert tree.0.root == {expected}u64
    assert tree.1[0].right == 0u64
}}
""")
            native(root, port, tests)

    def test_fixups(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, source() + WRAPPERS, FIXUPS)
            self.assertEqual(len(rows), 26)
            native(root, port, cases(rows))

    def test_updates(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, source() + WRAPPERS + NEGATIVE, DRIVER)
            self.assertEqual(len(rows), 21)
            meta = json.loads((port / "translation.json").read_text())
            free = {f["rust"]: f["todo"] for f in meta["functions"] if "::" not in f["rust"]}
            self.assertEqual({f for f in free if not free[f]},
                             LINK_UPDATES | {"turn_left", "turn_right", "change", "forward",
                                             "post_insert", "post_delete", "rebalance"})
            for name in ("alias", "address", "side_effect", "escape", "free_node", "destroy", "forged",
                         "overlap", "clone_tree", "other", "computed_tag", "guarded", "mut_borrow",
                         "different_owner", "calculated", "indirect"):
                self.assertTrue(free[name])
            native(root, port, cases(rows))
            with (port / "port.blood").open("a") as module:
                for i, (header, link, x) in enumerate([(2, 1, 1), (1, 2, 1), (1, 1, 2), (1, 1, 0), (1, 0, 1)]):
                    module.write(f"""
test "bad rotation {i}" {{
    {graph(header, [(5, 1, 0, 0, 0, link)])}
    forward(mut tree, {x}u64)
}}
""")
            for i in range(5):
                result = subprocess.run(
                    ["blood", "test", f"baport.bad rotation {i}", "--engine", "native",
                     "--db", root / f"trap{i}"], cwd=port, capture_output=True, text=True,
                    env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                )
                output = result.stdout + result.stderr
                self.assertIn("executed=1 passed=0 failed=1 skipped=0 refused=0", output)
                self.assertIn("blood trap:", output)


if __name__ == "__main__":
    unittest.main()
