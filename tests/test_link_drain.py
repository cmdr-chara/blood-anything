"""Replay the list destructor and an equivalent drain from the other end."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native
from test_initial_records import pinned
from test_link_pop import DRIVER as POP_DRIVER, initial
from test_recursive_branch_argument import CHECKOUT
from test_typed import CLI, TOOLCHAIN, installed

WRAPPERS = """
impl<T> LinkedList<T> {
    pub fn drain(&mut self) { while self.delete_tail().is_some() {} }
}
pub fn empty(list: &mut LinkedList<u32>) { list.drain() }
pub fn clear(list: &mut LinkedList<u32>) { empty(list) }
"""
NEGATIVE = """
pub fn effects(list: &mut LinkedList<u32>) { while list.delete_head().is_some() { println!("pop"); } }
pub fn stop(list: &mut LinkedList<u32>) { while list.delete_head().is_some() { break; } }
pub fn extra(list: &mut LinkedList<u32>) { while list.delete_head().is_some() {} list.length = 1; }
pub fn alias(list: &mut LinkedList<u32>) { let q = list; q.drain() }
pub fn local(_list: &mut LinkedList<u32>) { LinkedList::new().insert_at_tail(0u32); }
pub fn affine(list: &mut LinkedList<String>) { list.drain() }
pub fn changed(list: &mut LinkedList<u32>) { while list.delete_tail().is_none() {} }
pub fn recursive(list: &mut LinkedList<u32>) { while list.delete_tail().is_some() { list.drain(); } }
"""
DRIVER = POP_DRIVER.split("fn main()")[0] + """
fn main() {
    for n in [0, 1, 2, 3, 7, 13] {
        for backwards in [false, true] {
            let mut list = LinkedList::new();
            let mut ids = vec![];
            for i in 0..n {
                if i % 2 == 0 {
                    list.insert_at_head(i / 2);
                    ids.push(list.head);
                } else {
                    list.insert_at_tail(i / 2);
                    ids.push(list.tail);
                }
            }
            if n > 2 {
                let row = ids.iter().position(|&v| v == list.head).unwrap();
                ids[row] = None;
                list.delete_head();
            }
            dump(&list, &ids, backwards as i32, None);
            if backwards {
                clear(&mut list);
                assert!(list.length == 0 && list.head.is_none() && list.tail.is_none());
            }
            drop(list);
        }
    }
}
"""


def oracle(exe):
    source = pinned("linked_list")
    # Only Rust's oracle observes the postcondition, just before Drop
    # returns. No read of the owner or of any freed node after destruction.
    drain = "while self.delete_head().is_some() {}"
    assert source.count(drain) == 1
    source = source.replace(drain, drain + """
        assert!(self.length == 0 && self.head.is_none() && self.tail.is_none());
    """)
    subprocess.run(
        ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", "-Awarnings", "-", "-o", exe],
        text=True, input=source + WRAPPERS + DRIVER, check=True,
    )
    rows = subprocess.check_output([exe], text=True, timeout=15).splitlines()
    assert len(rows) == 12
    return rows


def cases(rows, prefix=""):
    tests = []
    for line in rows:
        backwards, _, n, head, tail, forward, backward, payload = json.loads(line)
        calls = [prefix + "LinkedList_T__drop<u32>"]
        if backwards:
            calls = [] if prefix else ["LinkedList_T__drain<u32>", "LinkedList_T__drain__u32", "empty", "clear"]
        for call in calls:
            tests.append(f"""test "drain list {len(tests)}" {{
    {initial(n, head, tail, forward, backward, payload)}
    {call}(mut list)
    assert list.0.length == 0u32
    assert list.0.head.is_none() && list.0.tail.is_none()
    assert list.1.len() == {len(payload)}u64
    assert list.2.len() == {len(payload)}u64
    assert list.3.len() == {len(payload)}u64
    for i in 0u64..list.3.len() {{
        assert list.1[i].is_none() && list.2[i].is_none() && list.3[i].is_none()
    }}
}}""")
    return tests


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned Rust")
class LinkDrain(unittest.TestCase):
    def translate(self, root, source):
        path = root / "input.rs"
        path.write_text(source)
        port = root / "port"
        subprocess.run([*CLI, path, port], check=True, stdout=subprocess.DEVNULL)
        meta = json.loads((port / "translation.json").read_text())
        return port, {f["name"]: f["todo"] for f in meta["functions"]}

    def test_drain(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, todos = self.translate(root, pinned("linked_list") + WRAPPERS + NEGATIVE)
            for name in ("effects", "stop", "extra", "alias", "local", "affine", "changed", "recursive"):
                self.assertTrue(todos[name], name)
            native(root, port, cases(oracle(root / "oracle")))

    def test_unproved_destructor(self):
        for old, new in [
            ("while self.delete_head().is_some() {}", 'while self.delete_head().is_some() { println!("pop"); }'),
            ("while self.delete_head().is_some() {}", "while self.delete_head().is_some() { break; }"),
            ("Box::from_raw(head_ptr.as_ptr())", "Box::from_raw(head_ptr.as_ptr().add(1))"),
            ("use std::ptr::NonNull;", "use std::ptr::NonNull;\n#[global_allocator] static A: std::alloc::System = std::alloc::System;"),
        ]:
            with self.subTest(change=new), tempfile.TemporaryDirectory() as directory:
                source = pinned("linked_list")
                self.assertIn(old, source)
                _, todos = self.translate(Path(directory), source.replace(old, new, 1))
                self.assertTrue(todos["LinkedList_T__drop"])


if __name__ == "__main__":
    unittest.main()
