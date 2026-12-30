"""Replay indexed reads of shared, densely numbered Rust allocations."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native, translate_and_run
from test_initial_records import pinned
from test_link_view import option, snapshot
from test_recursive_branch_argument import CHECKOUT
from test_typed import CLI, installed

WRAPPERS = """
pub fn read(list: &LinkedList<u32>, i: i32) -> Option<&u32> { list.get(i) }
pub fn forward(list: &LinkedList<u32>, i: i32) -> Option<&u32> { read(list, i) }
"""

DRIVER = """
fn main() {
    for n in [0, 1, 4, 9] {
        let mut list = LinkedList::new();
        let mut nodes = Vec::new();
        for i in 0..n {
            list.insert_at_tail([u32::MAX, 0, 11, 11][i % 4]);
            nodes.push(list.tail.unwrap());
        }
        nodes.reverse();
        let id = |p: Option<NonNull<Node<u32>>>| {
            p.map(|q| nodes.iter().position(|&v| v == q).unwrap() as i32).unwrap_or(-1)
        };
        let values: Vec<_> = nodes.iter().map(|p| unsafe { p.as_ref().val }).collect();
        for end in [None, nodes.get(n / 2).copied()].into_iter().take(if n == 0 { 1 } else { 2 }) {
            if let Some(tail) = list.tail { unsafe { (*tail.as_ptr()).next = end; } }
            let next: Vec<_> = nodes.iter().map(|p| id(unsafe { p.as_ref().next })).collect();
            let prev: Vec<_> = nodes.iter().map(|p| id(unsafe { p.as_ref().prev })).collect();
            let mut indices = vec![0, 1, 3, 8, 12, 33];
            if end.is_none() {
                indices.extend([-1, -5, i32::MAX]);
                if n == 0 { indices.push(i32::MIN); }
            }
            for i in indices {
                let p = LinkedList::get_ith_node(list.head, i);
                let v = forward(&list, i).map(|&x| i64::from(x)).unwrap_or(-1);
                println!("[{},{},{},{next:?},{prev:?},{values:?},{i},{},{v}]",
                    list.length, id(list.head), id(list.tail), id(p));
            }
        }
        if let Some(tail) = list.tail {
            unsafe { (*tail.as_ptr()).next = None; }
            assert!(std::panic::catch_unwind(|| read(&list, i32::MIN)).is_err());
        }
    }
}
"""

NEGATIVE = """
pub fn alias(list: &LinkedList<u32>, i: i32) -> Option<&u32> {
    let other = list; other.get(i)
}
pub fn calculated(list: &LinkedList<u32>, i: i32) -> Option<&u32> { list.get(i + 1) }
pub fn callback(list: &LinkedList<u32>, i: i32) -> Option<&u32> {
    list.get(i).map(|x| { println!("read"); x })
}
pub fn effects(list: &LinkedList<u32>, i: i32) -> Option<&u32> {
    LinkedList::get_ith_node(list.head, i).map(|p| unsafe { println!("read"); &(*p.as_ptr()).val })
}
pub fn write(list: &mut LinkedList<u32>, i: i32) -> Option<&u32> {
    list.length = 0; list.get(i)
}
pub fn address(list: &LinkedList<u32>, i: i32) -> Option<NonNull<Node<u32>>> {
    LinkedList::get_ith_node(list.head, i)
}
pub fn local(i: i32) -> bool { LinkedList::<u32>::new().get(i).is_some() }
pub fn escaped(list: &LinkedList<u32>, i: i32) -> Option<&Node<u32>> {
    LinkedList::get_ith_node(list.head, i).map(|p| unsafe { p.as_ref() })
}
pub fn overlap(list: &LinkedList<u32>, i: i32) -> (Option<&u32>, Option<&u32>) {
    (list.get(i), list.get(i))
}
pub fn affine(list: &LinkedList<String>, i: i32) -> Option<&String> { list.get(i) }
"""


def cases(rows, prefix=""):
    name = prefix + "LinkedList_T__get"
    calls = [(name + "_ith_node<u32>", name + "<u32>")]
    if not prefix:
        calls.extend([(name + "_ith_node__u32", name + "__u32"), (None, "read"), (None, "forward")])
    tests = []
    for line in rows:
        n, head, tail, links, prev, values, index, row, value = json.loads(line)
        payloads = ", ".join(f"{v}u32" for v in values)
        want = "Option<u32>.None" if value < 0 else f"Option<u32>.Some({value}u32)"
        for walk, read in calls:
            extra = ""
            if walk:
                extra = f"assert {walk}(start, {index}i32) == {option(row)}"
            tests.append(f"""test "indexed link {len(tests)}" {{
    {snapshot(n, head, tail, links, prev)}
    let values: Vec<u32> = [{payloads}]
    let start = (graph.0.head, graph.1.clone(), graph.2.clone())
    let list = (graph.0.clone(), graph.1.clone(), graph.2.clone(), values)
    {extra}
    assert {read}(list, {index}i32) == {want}
}}""")
    return tests


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned Rust")
class LinkIndex(unittest.TestCase):
    def test_index(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, pinned("linked_list") + WRAPPERS + NEGATIVE, DRIVER)
            self.assertEqual(len(rows), 55)
            meta = json.loads((port / "translation.json").read_text())
            free = {f["rust"]: f["todo"] for f in meta["functions"] if "::" not in f["rust"]}
            self.assertEqual({f for f in free if not free[f]}, {"read", "forward"})
            self.assertEqual(len(free), 12)
            native(root, port, cases(rows))
            with (port / "port.blood").open("a") as module:
                for i, (values, index) in enumerate([("[]", 0), ("[7u32]", -2147483648)]):
                    module.write(f"""
test "bad index {i}" {{
    {snapshot(1, 0, 0, [-1], [-1])}
    let values: Vec<u32> = {values}
    let _ = forward((graph.0, graph.1, graph.2, values), {index}i32)
}}
""")
            for i in range(2):
                result = subprocess.run(
                    ["blood", "test", f"baport.bad index {i}", "--engine", "native",
                     "--db", root / f"trap{i}"], cwd=port, capture_output=True, text=True,
                    env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                )
                output = result.stdout + result.stderr
                self.assertIn("executed=1 passed=0 failed=1 skipped=0 refused=0", output)
                self.assertIn("blood trap:", output)

    def test_unproven_walk(self):
        for change in ("index - 2", "{ println!(\"read\"); index - 1 }"):
            with self.subTest(change=change), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                path = root / "input.rs"
                path.write_text(pinned("linked_list").replace(".next }, index - 1)", ".next }, " + change + ")")
                                + WRAPPERS)
                subprocess.run([*CLI, path, root / "port"], check=True, stdout=subprocess.DEVNULL)
                meta = json.loads((root / "port/translation.json").read_text())
                rows = [r for r in meta["functions"] if r["rust"].split("::")[-1]
                        in ("get_ith_node", "get", "read", "forward")]
                self.assertEqual(len(rows), 4)
                self.assertTrue(all(r["todo"] for r in rows), rows)


if __name__ == "__main__":
    unittest.main()
