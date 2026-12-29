"""Check output-only constructors on the pinned trees and list."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native, translate_and_run
from test_recursive_branch_argument import CHECKOUT
from test_typed import CLI, ROOT, installed

RB = """
type Root = RBTree<u32, u32>;
fn make(key: u32, value: u32) -> RBNode<u32, u32> { RBNode::new(key, value) }
fn empty() -> Root { Root::new() }
fn init() -> Root { Root::default() }
fn tick(trace: &mut u32, n: u32) -> u32 { *trace = *trace * 10 + n; *trace }
fn ordered(trace: &mut u32) -> RBNode<u32, u32> {
    RBNode::new(tick(trace, 1), tick(trace, 2))
}
fn computed(trace: &mut u32) -> Root {
    Root { root: ({ *trace += 1; null_mut })() }
}
fn fake() -> *mut RBNode<u32, u32> { null_mut() }
fn spoof() -> Root { Root { root: fake() } }
fn borrow(n: &mut RBNode<u32, u32>) -> Root { Root { root: n } }
fn consume() -> bool { empty().root.is_null() }
"""
RB_DRIVER = """
fn dump(n: RBNode<u32, u32>) {
    println!("{} {} {} {} {} {}", n.key, n.value, matches!(n.color, Color::Red),
        n.parent.is_null(), n.left.is_null(), n.right.is_null());
}
fn main() {
    println!("{} {}", empty().root.is_null(), init().root.is_null());
    for (k, v) in [(0, u32::MAX), (42, 11), (u32::MAX, 0)] { dump(make(k, v)); }
    let mut trace = 0;
    dump(ordered(&mut trace));
    println!("{}", trace);
}
"""
LIST = """
fn empty() -> LinkedList<u32> { LinkedList::new() }
fn init() -> LinkedList<u32> { LinkedList::default() }
fn nonempty() -> LinkedList<u32> {
    LinkedList { length: 1, head: None, tail: None, marker: PhantomData }
}
fn dangling() -> LinkedList<u32> {
    LinkedList { length: 0, head: Some(NonNull::dangling()), tail: None, marker: PhantomData }
}
fn consume() -> u32 { empty().length }
"""
LIST_DRIVER = """
fn main() {
    for list in [empty(), init()] {
        println!("{} {} {}", list.length, list.head.is_none(), list.tail.is_none());
    }
}
"""


def pinned(name):
    pin = json.loads((ROOT / "benchmarks/sources.json").read_text())["TheAlgorithms/Rust"]
    return subprocess.check_output(
        ["git", "show", f"{pin}:src/data_structures/{name}.rs"], cwd=CHECKOUT, text=True,
    )


def factories(owner, generic, concrete):
    for op, wrapper in (("new", "empty"), ("default", "init")):
        yield [f"{owner}__{op}<{generic}>()", f"{owner}__{op}__{concrete}()", f"{wrapper}()"]


def rb_cases(rows):
    roots = factories("RBTree_K__V", "u32, u32", "u32_u32")
    for index, (null, calls) in enumerate(zip(rows[0].split(), roots, strict=True)):
        for variant, call in enumerate(calls):
            yield f"""test "root {index} {variant}" {{
    let tree = {call}
    assert (tree.root == 0u64) == {null}
}}"""
    for index, row in enumerate(rows[1:-1]):
        key, value, red, parent, left, right = row.split()
        setup = effect = ""
        if index == len(rows) - 3:
            setup = "let trace = 0u32"
            calls = ["ordered(mut trace)"]
            effect = f"assert trace == {rows[-1]}u32"
        else:
            calls = [f"{name}({key}u32, {value}u32)" for name in
                     ("RBNode_K__V__new<u32, u32>", "RBNode_K__V__new__u32_u32", "make")]
        for variant, call in enumerate(calls):
            yield f"""test "node {index} {variant}" {{
    {setup}
    let n = {call}
    assert n.key == {key}u32 && n.value == {value}u32
    assert (match n.color {{ .Red => true, .Black => false }}) == {red}
    assert (n.parent == 0u64) == {parent}
    assert (n.left == 0u64) == {left}
    assert (n.right == 0u64) == {right}
    {effect}
}}"""


def list_cases(rows):
    for index, (row, calls) in enumerate(zip(rows, factories("LinkedList_T", "u32", "u32"), strict=True)):
        length, head, tail = row.split()
        for variant, call in enumerate(calls):
            yield f"""test "list {index} {variant}" {{
    let list = {call}
    assert list.length == {length}u32
    assert (list.head == Option<u64>.None) == {head}
    assert (list.tail == Option<u64>.None) == {tail}
}}"""


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned tools and Rust")
class InitialRecords(unittest.TestCase):
    def compare(self, name, probes, driver, cases, refused):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port, rows = translate_and_run(root, pinned(name) + probes, driver)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for func in refused:
                self.assertIsNotNone(todos[func], func)
            native(root, port, list(cases(rows)))

    def test_tree(self):
        self.compare("rb_tree", RB, RB_DRIVER, rb_cases, ("borrow", "computed", "spoof", "consume"))

    def test_list(self):
        self.compare("linked_list", LIST, LIST_DRIVER, list_cases, ("nonempty", "dangling", "consume"))

    def test_observable_drop(self):
        for old, new in (
            ("while self.delete_head()", "println!(\"drop\"); while self.delete_head()"),
            ("if self.length == 0", "println!(\"pop\"); if self.length == 0"),
            ("if self.length == 0", "if self.length != 0"),
        ):
            with self.subTest(new), tempfile.TemporaryDirectory() as tmp:
                rust = Path(tmp) / "input.rs"
                rust.write_text(pinned("linked_list").replace(old, new) + LIST)
                port = Path(tmp) / "port"
                subprocess.run([*CLI, rust, port], check=True, stdout=subprocess.DEVNULL)
                report = json.loads((port / "translation.json").read_text())
                for row in report["functions"]:
                    if row["name"] in ("empty", "init", "LinkedList_T__new", "LinkedList_T__default"):
                        self.assertIsNotNone(row["todo"], row["rust"])


if __name__ == "__main__":
    unittest.main()
