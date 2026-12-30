"""Compare shared link reads with Rust, including aliases and back edges."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native
from test_recursive_branch_argument import CHECKOUT
from test_typed import CLI, TOOLCHAIN, installed


def source():
    root = CHECKOUT / "src/data_structures"
    records = (root / "linked_list.rs").read_text().split("#[cfg(test)]")[0]
    algorithms = (root / "floyds_algorithm.rs").read_text().split("#[cfg(test)]")[0]
    return "mod data_structures { pub mod linked_list {\n" + records + """
pub fn snapshot(list: &LinkedList<u32>, nodes: &[NonNull<Node<u32>>]) {
    let index = |p: Option<NonNull<Node<u32>>>| {
        p.map(|ptr| nodes.iter().position(|&el| el == ptr).unwrap() as i32).unwrap_or(-1)
    };
    let next: Vec<_> = nodes.iter().map(|p| index(unsafe { p.as_ref() }.next)).collect();
    let prev: Vec<_> = nodes.iter().map(|p| index(unsafe { p.as_ref() }.prev)).collect();
    print!("[{},{},{},{next:?},{prev:?},", list.length, index(list.head), index(list.tail));
}
}}\n""" + algorithms


WRAPPERS = """
pub fn cyclic(list: &LinkedList<u32>) -> bool { has_cycle(list) }
pub fn size(list: &LinkedList<u32>) -> Option<usize> { detect_cycle(list) }
"""
DRIVER = """
fn main() {
    for n in [0, 1, 2, 3, 7, 32, 65] {
        let mut list = LinkedList::new();
        let mut nodes = Vec::new();
        for _ in 0..n {
            list.insert_at_tail(7u32);
            nodes.push(list.tail.unwrap());
        }
        // Number the allocations in a different order from the traversal.
        nodes.reverse();
        let ends = [None, list.head, list.tail, nodes.get(n / 2).copied()];
        for end in ends.into_iter().take(if n == 0 { 1 } else if n == 1 { 2 } else { 4 }) {
            if let Some(last) = list.tail {
                unsafe { (*last.as_ptr()).next = end; }
            }
            data_structures::linked_list::snapshot(&list, &nodes);
            let value = size(&list);
            println!("{},{}]", cyclic(&list), value.map(|n| n as i32).unwrap_or(-1));
        }
        // Restore the original owning chain before Drop.
        if let Some(last) = list.tail {
            unsafe { (*last.as_ptr()).next = None; }
        }
    }
}
"""
NEGATIVE = """
struct Signal;
impl Drop for Signal { fn drop(&mut self) { println!("dropped"); } }
pub fn dropped(p: &LinkedList<u32>) -> u32 { let _ = Signal; p.length }
pub fn bits(p: &LinkedList<u32>) -> usize {
    if let Some(node) = p.head { return node.as_ptr() as usize; }
    0
}
pub fn write(p: &LinkedList<u32>) -> bool {
    if let Some(node) = p.head { unsafe { (*node.as_ptr()).next = None; } }
    true
}
pub fn alias(p: &LinkedList<u32>) -> bool { let q = p; has_cycle(q) }
pub fn returned(p: &LinkedList<u32>) -> Option<std::ptr::NonNull<data_structures::linked_list::Node<u32>>> {
    p.head
}
pub fn effect(p: &LinkedList<u32>) -> bool { println!("read"); has_cycle(p) }
pub fn payload(p: &LinkedList<u32>) -> u32 {
    if let Some(node) = p.head { return unsafe { node.as_ref().val }; }
    0
}
pub fn computed(p: &[LinkedList<u32>], i: usize) -> bool { has_cycle(&p[i]) }
pub fn fabricated() -> bool { has_cycle(&LinkedList::<u32>::new()) }
pub fn callback(p: &LinkedList<u32>, f: fn(&LinkedList<u32>) -> bool) -> bool { f(p) }
pub fn moved(p: LinkedList<u32>) -> bool { has_cycle(&p) }
pub fn offset(p: &LinkedList<u32>) -> bool {
    if let Some(node) = p.head {
        let other = unsafe { node.as_ptr().add(1) };
        let link = unsafe { (*other).next };
        let start = p.head;
        return link == start;
    }
    false
}
"""


def oracle(root):
    exe = root / "cycles"
    subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", "-Awarnings",
                    "-", "-o", exe], input=source() + WRAPPERS + DRIVER, text=True, check=True)
    rows = subprocess.check_output([exe], text=True, timeout=10).splitlines()
    assert len(rows) == 23
    return [json.loads(row) for row in rows]


def option(index):
    return "Option<u64>.None" if index < 0 else f"Option<u64>.Some({index}u64)"


def snapshot(n, head, tail, forward, backward):
    def column(links):
        return "[" + ", ".join(map(option, links)) + "]"

    return f"""let header = LinkedList<u32> {{ length: {n}u32, head: {option(head)}, tail: {option(tail)} }}
    let next: Vec<Option<u64>> = {column(forward)}
    let prev: Vec<Option<u64>> = {column(backward)}
    let graph = (header, next, prev)"""


def cases(rows, generic_only=False):
    names = [("has_cycle<u32>", "detect_cycle<u32>")]
    if not generic_only:
        names.extend([("has_cycle__u32", "detect_cycle__u32"), ("cyclic", "size")])
    tests = []
    for n, head, tail, forward, backward, cyclic, size in rows:
        for check, detect in names:
            tests.append(f"""test "pointer graph {len(tests)}" {{
    {snapshot(n, head, tail, forward, backward)}
    assert {check}(graph) == {json.dumps(cyclic)}
    assert {detect}(graph) == {option(size)}
}}""")
    return tests


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned sources")
class LinkView(unittest.TestCase):
    def test_cycles(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port = root / "port"
            path = root / "input.rs"
            path.write_text(source() + WRAPPERS + NEGATIVE)
            subprocess.run([*CLI, path, port, "--edition", "2021"], stdout=subprocess.DEVNULL, check=True)
            meta = json.loads((port / "translation.json").read_text())
            rows = {r["rust"]: r["todo"] for r in meta["functions"] if "::" not in r["rust"]}
            self.assertEqual({name for name, reason in rows.items() if not reason},
                             {"has_cycle", "detect_cycle", "cyclic", "size"})
            self.assertEqual(sum(bool(reason) for reason in rows.values()), 12)
            native(root, port, cases(oracle(root)))
            malformed = [(1, 1, 0, [-1], [-1]), (1, 0, 0, [1], [-1]), (1, 0, 0, [-1], [])]
            with (port / "port.blood").open("a") as module:
                for i, graph in enumerate(malformed):
                    module.write(f"""
test "malformed {i}" {{
    {snapshot(*graph)}
    let _ = cyclic(graph)
}}
""")
            for i in range(len(malformed)):
                result = subprocess.run(
                    ["blood", "test", f"baport.malformed {i}", "--engine", "native",
                     "--db", root / f"bad{i}"], cwd=port, capture_output=True, text=True,
                    env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                )
                output = result.stdout + result.stderr
                self.assertIn("executed=1 passed=0 failed=1 skipped=0 refused=0", output)
                self.assertIn("blood trap:", output)


if __name__ == "__main__":
    unittest.main()
