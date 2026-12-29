"""Removing the matched Box supersedes deferred restoration only after the store."""

import ast
from pathlib import Path
import json
import tempfile
import unittest

from test_branch_insert import TREES, native, source_for, translate_and_run
from test_recursive_branch_argument import CHECKOUT, rows
from test_typed import installed

WRAPPERS = """
type Slot = Option<Box<NODE<u32>>>;
pub fn discard(tree: &mut TREE<u32>, key: u32) -> bool { tree.remove(&key) }

fn alter(edge: &mut Slot, stop: bool, trace: &mut u32) -> Result<Slot, u8> {
    let old = edge.take();
    *trace = *trace * 10 + 1;
    if stop { Err(7) } else { Ok(old) }
}

fn update(root: &mut Slot, stop: bool, trace: &mut u32) -> Result<u32, u8> {
    if let Some(node) = root {
        *root = alter(&mut node.left, stop, trace)?;
        *trace = *trace * 10 + 2;
        return Ok(42);
    }
    Ok(0)
}

fn run(root: &mut Slot, stop: bool, trace: &mut u32) -> u32 {
    update(root, stop, trace).unwrap_or(99)
}

fn observe(root: &mut Slot) -> bool {
    if let Some(node) = root {
        let _ = node.left.take();
        *root = None;
        return root.is_none();
    }
    false
}

fn alias(root: &mut Slot) {
    if let Some(node) = root {
        let right = node.right.take();
        let other = root;
        *other = right;
    }
}
"""

DRIVER = """
fn main() {
    let mut t = TREE::new();
    for value in [9, 5, 21, 8, 6, 16, 15, 1, 29, 40, 3, 0, u32::MAX] {
        t.insert(value);
    }
    dump(&t);
    for key in [2, 8, 9, 9, 0, 1, 16, 6, 21, u32::MAX, 15, 40, 5, 29, 3, 4] {
        println!("{} {} {}", key, discard(&mut t, key), t.len());
        dump(&t);
    }
    for stop in [false, true] {
        let mut t = [2, 1, 3].into_iter().collect::<TREE<u32>>();
        dump(&t);
        let mut trace = 0;
        println!("{} {}", run(&mut t.root, stop, &mut trace), trace);
        dump(&t);
    }
}
"""


def remove_cases(tree, output):
    cases = []
    before = ast.literal_eval(output[0])
    prefix = tree + "_T__"
    for index in range(1, len(output) - 6, 2):
        key, removed, length = output[index].split()
        after = ast.literal_eval(output[index + 1])
        for fn in ("remove<u32>", "remove__u32", prefix + "remove<u32>", prefix + "remove__u32", "discard"):
            method = fn.startswith(prefix) or fn == "discard"
            target = "t" if method else "t.root"
            size = f"assert t.length == {length}u64" if method else ""
            cases.append(f"""test "remove {len(cases)}" {{
    let data: Vec<((u32, u64), u64)> = {rows(before)}
    let t = {tree}<u32> {{ root: baOpenBranch<u32>(mut data), length: {len(before)}u64 }}
    assert {fn}(mut {target}, {key}u32) == {removed}
    {size}
    assert baPackBranch<u32>(move t.root) == {rows(after)}
}}""")
        before = after

    for stop, index in [("false", -6), ("true", -3)]:
        before = ast.literal_eval(output[index])
        result, trace = output[index + 1].split()
        after = ast.literal_eval(output[index + 2])
        cases.append(f"""test "replacement stop {stop}" {{
    let data: Vec<((u32, u64), u64)> = {rows(before)}
    let root = baOpenBranch<u32>(mut data)
    let trace = 0u32
    assert run(mut root, {stop}, mut trace) == {result}u32
    assert trace == {trace}u32
    assert baPackBranch<u32>(move root) == {rows(after)}
}}""")
    return cases


SELECTED = """
fn pick(right: bool, trace: &mut u32) -> Side {
    *trace = *trace * 10 + 1;
    if right { Side::Right } else { Side::Left }
}
fn arg(trace: &mut u32) -> bool {
    *trace = *trace * 10 + 2;
    true
}
fn drain(slot: &mut Slot, ok: bool, trace: &mut u32) -> bool {
    *trace = *trace * 10 + 3;
    ok && slot.take().is_some()
}
fn choose(root: &mut Slot, right: bool, trace: &mut u32) -> bool {
    if let Some(n) = root {
        let found = drain(n.child_mut(pick(right, trace)), arg(trace), trace);
        let saved = root.take();
        let empty = root.take().is_none();
        *root = saved;
        return found && empty;
    }
    false
}
fn keep(slot: &mut Slot) -> &mut Slot { slot }
fn escaped(root: &mut Slot) -> Option<&mut Slot> {
    if let Some(n) = root { Some(keep(n.child_mut(Side::Left))) } else { None }
}
fn borrowed(n: &mut Box<NODE<u32>>, trace: &mut u32) -> bool {
    drain(n.child_mut(Side::Left), true, trace)
}
"""

SELECTED_DRIVER = """
fn main() {
    for right in [false, true] {
        let leaf = |value, priority| Some(Box::new(NODE { value, priority, left: None, right: None }));
        let build = || TREE { length: 3, root: Some(Box::new(NODE {
            value: 2, priority: 10,
            left: leaf(1, if right { 3 } else { 7 }),
            right: leaf(3, 5),
        })) };
        let mut t = build();
        dump(&t);
        let mut trace = 0;
        println!("{} {}", choose(&mut t.root, right, &mut trace), trace);
        dump(&t);
        let mut original = build();
        assert!(discard(&mut original, 2));
        dump(&original);
    }
}
"""


def selected_cases(output):
    for right, index in [("false", 0), ("true", 4)]:
        before = ast.literal_eval(output[index])
        result, trace = output[index + 1].split()
        after = ast.literal_eval(output[index + 2])
        yield f"""test "selected {right}" {{
    let data: Vec<((u32, u64), u64)> = {rows(before)}
    let root = baOpenBranch<u32>(mut data)
    let trace = 0u32
    assert choose(mut root, {right}, mut trace) == {result}
    assert trace == {trace}u32
    assert baPackBranch<u32>(move root) == {rows(after)}
}}"""


        deleted = ast.literal_eval(output[index + 3])
        for fn in ("remove<u32>", "remove__u32"):
            yield f"""test "two children {right} {fn}" {{
    let data: Vec<((u32, u64), u64)> = {rows(before)}
    let root = baOpenBranch<u32>(mut data)
    assert {fn}(mut root, 2u32)
    assert baPackBranch<u32>(move root) == {rows(deleted)}
}}"""


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned tools and Rust")
class BranchRemove(unittest.TestCase):
    def test_avl(self):
        self.check_remove(TREES[0])

    def test_treap(self):
        self.check_remove(TREES[1])

    def test_selected(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = source_for(*TREES[1], WRAPPERS + SELECTED, SELECTED_DRIVER)
            port, output = translate_and_run(root, *source)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("borrowed", "escaped"):
                self.assertIsNotNone(todos[name])
            native(root, port, list(selected_cases(output)))

    def check_remove(self, spec):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port, output = translate_and_run(root, *source_for(*spec, WRAPPERS, DRIVER))
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("alias", "observe"):
                self.assertIsNotNone(todos[name])
            native(root, port, remove_cases(spec[1], output))


if __name__ == "__main__":
    unittest.main()
