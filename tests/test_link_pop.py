"""Compare each reclaimed endpoint and all surviving node identities to Rust."""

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
pub fn front(list: &mut LinkedList<u32>) -> Option<u32> { list.delete_head() }
pub fn back(list: &mut LinkedList<u32>) -> Option<u32> { list.delete_tail() }
pub fn first(list: &mut LinkedList<u32>) -> Option<u32> { front(list) }
pub fn last(list: &mut LinkedList<u32>) -> Option<u32> { back(list) }
"""

NEGATIVE = """
pub fn alias(list: &mut LinkedList<u32>) -> Option<u32> { let x = list; x.delete_tail() }
pub fn local(_list: &mut LinkedList<u32>) -> Option<u32> { LinkedList::new().delete_head() }
pub fn transform(list: &mut LinkedList<u32>) -> Option<u32> { list.delete_head().map(|x| x + 1) }
pub fn twice(list: &mut LinkedList<u32>) -> Option<u32> { list.delete_head(); list.delete_tail() }
pub fn escaped(list: &mut LinkedList<u32>) -> Option<NonNull<Node<u32>>> {
    let ptr = list.head;
    list.delete_head();
    ptr
}
pub fn borrowed(list: &mut LinkedList<u32>) -> Option<&u32> { list.delete_head(); list.get(0) }
pub fn affine(list: &mut LinkedList<String>) -> Option<String> { list.delete_tail() }
pub fn callback(list: &mut LinkedList<u32>, f: fn(u32)) { list.delete_head().map(f); }
"""

DRIVER = """
fn dump(list: &LinkedList<u32>, ids: &[Option<NonNull<Node<u32>>>], end: i32, out: Option<u32>) {
    let id = |p: Option<NonNull<Node<u32>>>| {
        p.map(|q| ids.iter().position(|&v| Some(q) == v).unwrap() as i32).unwrap_or(-1)
    };
    let next: Vec<_> = ids.iter().map(|p| id(p.and_then(|n| unsafe { n.as_ref().next }))).collect();
    let prev: Vec<_> = ids.iter().map(|p| id(p.and_then(|n| unsafe { n.as_ref().prev }))).collect();
    let values: Vec<_> = ids.iter().map(|p| p.map(|n| unsafe { n.as_ref().val as i64 }).unwrap_or(-1)).collect();
    println!("[{end},{},{},{},{},{next:?},{prev:?},{values:?}]",
             out.map(i64::from).unwrap_or(-1), list.length, id(list.head), id(list.tail));
}

fn main() {
    for mask in [0, 1023, 0x155, 0xca] {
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
        for i in 0..10 {
            let end = (mask >> i) & 1;
            if let Some(ptr) = if end == 0 { list.head } else { list.tail } {
                let row = ids.iter().position(|&v| v == Some(ptr)).unwrap();
                ids[row] = None;
            }
            let out = if end == 0 { first(&mut list) } else { last(&mut list) };
            dump(&list, &ids, end, out);
        }
    }
}
"""


def payload(v):
    return "Option<u32>.None" if v < 0 else f"Option<u32>.Some({v}u32)"


def initial(n, head, tail, forward, backward, values):
    return f"""{snapshot(n, head, tail, forward, backward)}
    let values: Vec<Option<u32>> = [{', '.join(map(payload, values))}]
    let list = (graph.0, graph.1, graph.2, values)"""


def check_state(n, head, tail, forward, backward, values):
    yield f"assert list.0.length == {n}u32"
    yield f"assert list.0.head == {option(head)}"
    yield f"assert list.0.tail == {option(tail)}"
    for col, entries in enumerate((forward, backward, values), 1):
        yield f"assert list.{col}.len() == {len(entries)}u64"
        render = payload if col == 3 else option
        for row, value in enumerate(entries):
            yield f"assert list.{col}[{row}] == {render(value)}"


def cases(rows, prefix="", swapped=False):
    name = prefix + "LinkedList_T__delete_"
    pairs = [(name + "head<u32>", name + "tail<u32>")]
    if not prefix:
        pairs.extend([(name + "head__u32", name + "tail__u32"), ("front", "back"), ("first", "last")])
    tests = []
    for pair in pairs:
        for i, line in enumerate(rows):
            end, out, n, head, tail, forward, backward, values = json.loads(line)
            if swapped:
                forward, backward = backward, forward
            if end == -1:
                body = [initial(n, head, tail, forward, backward, values)]
                continue
            body.append(f"assert {pair[end]}(mut list) == {payload(out)}")
            body.extend(check_state(n, head, tail, forward, backward, values))
            if i % 11 == 10:
                tests.append('test "list pop %d" {\n    %s\n}' % (len(tests), "\n    ".join(body)))
    assert len(tests) == 4 * len(pairs)
    return tests


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned Rust")
class LinkPop(unittest.TestCase):
    def test_pop(self):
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
                self.assertEqual(len(rows), 44)
                meta = json.loads((port / "translation.json").read_text())
                free = {f["rust"]: f["todo"] for f in meta["functions"] if "::" not in f["rust"]}
                self.assertEqual(len(free), 12)
                self.assertEqual({f for f in free if not free[f]}, {"front", "back", "first", "last"})
                native(root, port, cases(rows, swapped=swapped))
                if not swapped:
                    self.check_guards(root, port)

    def check_guards(self, root, port):
        for i, state in enumerate([
            (1, 0, 0, [0], [-1], [1]),             # cycle
            (2, 0, 1, [1, -1], [-1, -1], [1, 1]),  # missing inverse
            (2, 0, 1, [-1, -1], [-1, -1], [1, 1]), # disconnected
            (1, 0, 0, [-1, -1], [-1, -1], [-1, 1]), # dangling
            (1, 0, 0, [-1, 0], [-1, -1], [1, -1]), # link from dead row
            (0, 0, 0, [-1], [-1], [1]),            # wrong length
            (1, 0, -1, [-1], [-1], [1]),           # wrong opposite end
            (1, 1, 0, [-1], [-1], [1]),            # invalid index
        ]):
            with (port / "port.blood").open("a") as module:
                module.write(f"""
test "invalid list pop {i}" {{
    {initial(*state)}
    let result = first(mut list)
}}
""")
            result = subprocess.run(
                ["blood", "test", f"baport.invalid list pop {i}", "--engine", "native",
                 "--db", root / f"trap{i}"], cwd=port, capture_output=True, text=True,
                env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
            )
            output = result.stdout + result.stderr
            self.assertIn("executed=1 passed=0 failed=1 skipped=0 refused=0", output)
            self.assertIn("blood trap:", output)

    def test_unproved_pop(self):
        for old, new in [
            ("Box::from_raw(head_ptr.as_ptr())", "Box::from_raw(head_ptr.as_ptr().add(1))"),
            ("Box::from_raw(head_ptr.as_ptr())", "{ let f = Box::from_raw; f(head_ptr.as_ptr()) }"),
            ("next_ptr.as_mut().prev", "next_ptr.as_mut().next"),
            ("self.head = old_head.next", "self.head = old_head.prev"),
            ("None => self.tail = None", "None => self.head = None"),
            ("checked_add_signed(-1)", "checked_add_signed(-2)"),
            ("old_head.val", '{ println!("value"); old_head.val }'),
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
                           in ("delete_head", "front", "first")]
                self.assertEqual(len(blocked), 3)
                self.assertTrue(all(f["todo"] for f in blocked), blocked)


if __name__ == "__main__":
    unittest.main()
