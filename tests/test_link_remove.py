"""Replay indexed splices, validating every live node and vacant row."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native, translate_and_run
from test_initial_records import pinned
from test_link_pop import DRIVER as POP_DRIVER, check_state, initial, payload
from test_recursive_branch_argument import CHECKOUT
from test_typed import CLI, installed


WRAPPERS = """
pub fn remove(list: &mut LinkedList<u32>, index: u32) -> Option<u32> { list.delete_ith(index) }
pub fn forward(list: &mut LinkedList<u32>, index: u32) -> Option<u32> { remove(list, index) }
"""
NEGATIVE = """
pub fn alias(list: &mut LinkedList<u32>, i: u32) -> Option<u32> {
    let x = list;
    x.delete_ith(i)
}
pub fn computed(list: &mut LinkedList<u32>, i: u32) -> Option<u32> { list.delete_ith(i + 1) }
pub fn local(_list: &mut LinkedList<u32>, i: u32) -> Option<u32> { LinkedList::new().delete_ith(i) }
pub fn escaped(list: &mut LinkedList<u32>, i: u32) -> Option<NonNull<Node<u32>>> {
    let ptr = list.tail;
    list.delete_ith(i);
    ptr
}
pub fn borrowed(list: &mut LinkedList<u32>, i: u32) -> Option<&u32> { list.delete_ith(i); list.get(0) }
pub fn affine(list: &mut LinkedList<String>, i: u32) -> Option<String> { list.delete_ith(i) }
pub fn callback(list: &mut LinkedList<u32>, i: u32) -> Option<u32> {
    list.delete_ith({ println!("index"); i })
}
"""

DRIVER = POP_DRIVER.split("fn main()")[0] + """
fn main() {
    for start in 0..8 {
        let mut list = LinkedList::new();
        let mut ids = vec![];
        for (i, value) in [0, 1, 1, u32::MAX, 0, 5, 5, 5].into_iter().enumerate() {
            if i % 2 == 0 {
                list.insert_at_head(value);
                ids.push(list.head);
            } else {
                list.insert_at_tail(value);
                ids.push(list.tail);
            }
        }
        dump(&list, &ids, -1, None);
        while list.length != 0 {
            let index = start % list.length;
            let mut ptr = list.head.unwrap();
            for _ in 0..index { ptr = unsafe { ptr.as_ref().next.unwrap() }; }
            let row = ids.iter().position(|&p| p == Some(ptr)).unwrap();
            ids[row] = None;
            let result = forward(&mut list, index);
            dump(&list, &ids, index as i32, result);
        }
    }
}
"""

PANICS = """
fn main() {
    for (n, index) in [(0, 0), (1, 1), (1, u32::MAX)] {
        let mut list = LinkedList::new();
        if n != 0 { list.insert_at_tail(7u32); }
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| forward(&mut list, index)));
        assert!(panic.is_err());
        assert_eq!(list.length, n);
        println!("{n} {index}");
    }
}
"""


def cases(rows, prefix="", swapped=False):
    name = prefix + "LinkedList_T__delete_ith"
    calls = [name + "<u32>"]
    if not prefix:
        calls.extend([name + "__u32", "remove", "forward"])
    tests = []
    for call in calls:
        for line in rows:
            index, out, n, head, tail, forward, backward, values = json.loads(line)
            if swapped:
                forward, backward = backward, forward
            if index == -1:
                body = [initial(n, head, tail, forward, backward, values)]
                continue
            body.append(f"assert {call}(mut list, {index}u32) == {payload(out)}")
            body.extend(check_state(n, head, tail, forward, backward, values))
            if n == 0:
                tests.append('test "indexed removal %d" {\n    %s\n}' % (len(tests), "\n    ".join(body)))
    assert len(tests) == 8 * len(calls)
    return tests


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned Rust")
class LinkRemove(unittest.TestCase):
    def test_remove(self):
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
                self.assertEqual(len(rows), 72)
                meta = json.loads((port / "translation.json").read_text())
                free = {f["rust"]: f["todo"] for f in meta["functions"] if "::" not in f["rust"]}
                self.assertEqual(len(free), 9)
                self.assertEqual({f for f in free if not free[f]}, {"remove", "forward"})
                native(root, port, cases(rows, swapped=swapped))

    def test_oob(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, rows = translate_and_run(root, pinned("linked_list") + WRAPPERS, PANICS)
            self.assertEqual(len(rows), 3)
            for i, row in enumerate(rows):
                n, index = map(int, row.split())
                with (port / "port.blood").open("a") as module:
                    module.write(f"""
test "outside {i}" {{
    {initial(n, n - 1, n - 1, [-1] * n, [-1] * n, [7] * n)}
    let result = forward(mut list, {index}u32)
}}
""")
                result = subprocess.run(
                    ["blood", "test", f"baport.outside {i}", "--engine", "native",
                     "--db", root / f"trap{i}"], cwd=port, capture_output=True, text=True,
                    env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                )
                output = result.stdout + result.stderr
                self.assertIn("executed=1 passed=0 failed=1 skipped=0 refused=0", output)
                self.assertIn("blood trap:", output)

    def test_unproved_remove(self):
        for old, new in [
            ("self.length <= index", "self.length < index"),
            ('panic!("Index out of bounds")', '{ println!("effect"); panic!("outside") }'),
            ("self.length - 1", "self.length - 2"),
            ("0..index", "1..index"),
            ("(*ith_node.as_ptr()).next", "(*ith_node.as_ptr().add(1)).next"),
            ("Box::from_raw(ith_node.as_ptr())", "Box::from_raw(ith_node.as_ptr().add(1))"),
            ("prev.as_mut().next", "prev.as_mut().prev"),
            ("next.as_mut().prev = old_ith.prev", "next.as_mut().prev = old_ith.next"),
            ("self.length -= 1", "self.length -= 2"),
            ("Some(old_ith.val)", '{ println!("val"); Some(old_ith.val) }'),
            ("delete_tail()", "delete_tail().map(|x| x)"),
        ]:
            with self.subTest(change=new), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                path = root / "input.rs"
                before, body = pinned("linked_list").split("pub fn delete_ith")
                self.assertIn(old, body)
                path.write_text(before + "pub fn delete_ith" + body.replace(old, new, 1) + WRAPPERS)
                subprocess.run([*CLI, path, root / "port"], check=True, stdout=subprocess.DEVNULL)
                meta = json.loads((root / "port/translation.json").read_text())
                blocked = [f for f in meta["functions"] if f["rust"].split("::")[-1]
                           in ("delete_ith", "remove", "forward")]
                self.assertEqual(len(blocked), 3)
                self.assertTrue(all(f["todo"] for f in blocked), blocked)


if __name__ == "__main__":
    unittest.main()
