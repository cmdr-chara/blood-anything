"""Replay insertions at both ends on the same dense identities as Rust."""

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
pub fn front(list: &mut LinkedList<u32>, value: u32) { list.insert_at_head(value) }
pub fn back(list: &mut LinkedList<u32>, value: u32) { list.insert_at_tail(value) }
pub fn prepend(list: &mut LinkedList<u32>, value: u32) { front(list, value) }
pub fn append(list: &mut LinkedList<u32>, value: u32) { back(list, value) }
"""

NEGATIVE = """
pub fn local(value: u32) { LinkedList::new().insert_at_tail(value) }
pub fn other(_list: &mut LinkedList<u32>, value: u32) { LinkedList::new().insert_at_head(value) }
pub fn alias(list: &mut LinkedList<u32>, value: u32) { let r = list; r.insert_at_tail(value) }
pub fn compute(list: &mut LinkedList<u32>, value: u32) { list.insert_at_head(value + 1) }
pub fn effect(list: &mut LinkedList<u32>, value: u32) {
    list.insert_at_tail({ println!("value"); value })
}
pub fn escaped(list: &mut LinkedList<u32>, value: u32) -> Option<NonNull<Node<u32>>> {
    list.insert_at_head(value);
    list.head
}
pub fn borrowed(list: &mut LinkedList<u32>, value: u32) -> Option<&u32> {
    list.insert_at_head(value);
    list.get(0)
}
pub fn affine(list: &mut LinkedList<String>, value: String) { list.insert_at_tail(value) }
"""

DRIVER = """
fn main() {
    for mask in [0, 255, 0x55, 0xca] {
        let mut list = LinkedList::new();
        let mut ids = vec![];
        for (i, value) in [0, 1, 1, u32::MAX, 0, 5, 5, 5].into_iter().enumerate() {
            let end = (mask >> i) & 1;
            let ptr = if end == 0 {
                prepend(&mut list, value);
                list.head.unwrap()
            } else {
                append(&mut list, value);
                list.tail.unwrap()
            };
            assert!(!ids.contains(&ptr));
            ids.push(ptr);
            let id = |p: Option<NonNull<Node<u32>>>| {
                p.map(|q| ids.iter().position(|&v| q == v).unwrap() as i32).unwrap_or(-1)
            };
            let next: Vec<_> = ids.iter().map(|n| id(unsafe { n.as_ref().next })).collect();
            let prev: Vec<_> = ids.iter().map(|n| id(unsafe { n.as_ref().prev })).collect();
            let values: Vec<_> = ids.iter().map(|n| unsafe { n.as_ref().val }).collect();
            println!("[{end},{value},{},{},{},{next:?},{prev:?},{values:?}]",
                     list.length, id(list.head), id(list.tail));
        }
    }
}
"""


def cases(rows, prefix="", swapped=False):
    name = prefix + "LinkedList_T__insert_at_"
    pairs = [(name + "head<u32>", name + "tail<u32>")]
    if not prefix:
        pairs.extend([(name + "head__u32", name + "tail__u32"), ("front", "back"), ("prepend", "append")])
    tests = []
    for pair in pairs:
        for line in rows:
            end, value, n, head, tail, next_links, prev_links, payload = json.loads(line)
            if n == 1:
                body = [snapshot(0, -1, -1, [], []), "let values: Vec<u32> = []",
                        "let list = (graph.0, graph.1, graph.2, values)"]
            body.extend([f"{pair[end]}(mut list, {value}u32)",
                         f"assert list.0.length == {n}u32",
                         f"assert list.0.head == {option(head)}",
                         f"assert list.0.tail == {option(tail)}"])
            for column in (1, 2, 3):
                body.append(f"assert list.{column}.len() == {n}u64")
            if swapped:
                next_links, prev_links = prev_links, next_links
            for i, v in enumerate(payload):
                body.extend([f"assert list.1[{i}] == {option(next_links[i])}",
                             f"assert list.2[{i}] == {option(prev_links[i])}",
                             f"assert list.3[{i}] == {v}u32"])
            if n == 8:
                tests.append('test "list push %d" {\n    %s\n}' % (len(tests), "\n    ".join(body)))
    assert len(tests) == 4 * len(pairs)
    return tests


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned Rust")
class LinkPush(unittest.TestCase):
    def test_push(self):
        for swapped in (False, True):
            with self.subTest(swapped=swapped), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                source = pinned("linked_list")
                if swapped:
                    first = "    pub next: Option<NonNull<Node<T>>>,\n"
                    second = "    prev: Option<NonNull<Node<T>>>,\n"
                    self.assertIn(first + second, source)
                    source = source.replace(first + second, second + first)
                port, rows = translate_and_run(root, source + WRAPPERS + NEGATIVE, DRIVER)
                self.assertEqual(len(rows), 32)
                meta = json.loads((port / "translation.json").read_text())
                free = {f["rust"]: f["todo"] for f in meta["functions"] if "::" not in f["rust"]}
                self.assertEqual(len(free), 12)
                self.assertEqual({f for f in free if not free[f]}, {"front", "back", "append", "prepend"})
                native(root, port, cases(rows, swapped=swapped))
                if not swapped:
                    self.check_guards(root, port)

    def check_guards(self, root, port):
        for i, (head, links, payload) in enumerate([(1, [-1], [1]), (0, [3], [1]), (0, [], [1]), (0, [-1], [])]):
            values = ", ".join(f"{v}u32" for v in payload)
            with (port / "port.blood").open("a") as module:
                module.write(f"""
test "invalid list push {i}" {{
    {snapshot(1, head, 0, links, [-1])}
    let values: Vec<u32> = [{values}]
    let list = (graph.0, graph.1, graph.2, values)
    append(mut list, 4u32)
}}
""")
            result = subprocess.run(
                ["blood", "test", f"baport.invalid list push {i}", "--engine", "native",
                 "--db", root / f"trap{i}"], cwd=port, capture_output=True, text=True,
                env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            )
            output = result.stdout + result.stderr
            self.assertIn("executed=1 passed=0 failed=1 skipped=0 refused=0", output)
            self.assertIn("blood trap:", output)

    def test_unproved_push(self):
        for old, new in [
            ("val: t,", 'val: { println!("create"); t },'),
            ("Node::new(obj)", "{ let make = Node::new; make(obj) }"),
            ("node.next = self.head;", "node.next = self.tail;"),
            ("(*head_ptr.as_ptr()).prev", "(*head_ptr.as_ptr().add(1)).prev"),
            ("(*head_ptr.as_ptr()).prev", "(*head_ptr.as_ptr()).next"),
            ("Box::into_raw(node)", "unsafe { Box::into_raw(node).add(1) }"),
            ("self.length += 1;", "self.length += 2;"),
            ("use std::ptr::NonNull;", "use std::ptr::NonNull;\n#[global_allocator] static A: std::alloc::System = std::alloc::System;"),
        ]:
            with self.subTest(change=new), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                path = root / "input.rs"
                source = pinned("linked_list")
                self.assertIn(old, source)
                path.write_text(source.replace(old, new, 1) + WRAPPERS)
                subprocess.run([*CLI, path, root / "port"], check=True, stdout=subprocess.DEVNULL)
                meta = json.loads((root / "port/translation.json").read_text())
                blocked = [f for f in meta["functions"] if f["rust"].split("::")[-1]
                           in ("insert_at_head", "front", "prepend")]
                self.assertEqual(len(blocked), 3)
                self.assertTrue(all(f["todo"] for f in blocked), blocked)


if __name__ == "__main__":
    unittest.main()
