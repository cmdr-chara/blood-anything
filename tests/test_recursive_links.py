"""Pinned skip-list node constructors and type-checked null link storage."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native, translate_and_run
from test_recursive_branch_argument import CHECKOUT
from test_typed import ROOT, installed

PROBES = """
type Bucket = Node<u32, u32>;
fn empty() -> Bucket { Node::new() }
fn make(cap: usize, k: u32, v: u32) -> Bucket { Node::make_node(cap, k, v) }
fn tick(trace: &mut u32, digit: u32) -> usize {
    *trace = *trace * 10 + digit;
    digit as usize
}
fn sized(trace: &mut u32) -> Bucket {
    let mut forward = Vec::with_capacity(tick(trace, 1));
    forward.resize(tick(trace, 3), null_mut());
    forward.resize(tick(trace, 2), null_mut());
    Node { key: None, value: None, forward }
}

fn resize_with_input(n: &mut Bucket, item: &mut Bucket) { n.forward.resize(5, item); }
fn push(n: &mut Bucket, item: &mut Bucket) { n.forward.push(item); }
fn store(n: &mut Bucket, item: &mut Bucket) { n.forward[0] = item; }
fn assign(n: &mut Bucket, item: &mut Bucket) { n.forward[0] = item as *mut _; }
fn deref(n: &Bucket) -> u32 { unsafe { (*n.forward[0]).key.unwrap() } }
fn spoof(n: &mut Bucket) {
    fn null_mut() -> *mut Bucket { std::ptr::null_mut() }
    n.forward.resize(5, null_mut());
}
fn computed(n: &mut Bucket, trace: &mut u32) {
    n.forward.resize(5, ({ *trace += 1; null_mut })());
}
fn unrelated(cap: usize) -> Vec<*mut u32> { Vec::with_capacity(cap) }
"""

DRIVER = """
fn dump(n: Bucket) {
    assert!(n.forward.iter().all(|p| p.is_null()));
    println!("{:?} {:?} {}", n.key, n.value, n.forward.len());
}
fn main() {
    dump(empty());
    for cap in [0, 1, 3, 4, 5, 31, 128] {
        dump(make(cap, cap as u32, u32::MAX - cap as u32));
    }
    let mut trace = 0;
    dump(sized(&mut trace));
    println!("{}", trace);
}
"""


def cases(rows):
    for index, row in enumerate(rows[:-1]):
        key, value, size = row.split()
        if index == 0:
            calls = ["Node_K__V__new<u32, u32>()", "Node_K__V__new__u32_u32()", "empty()"]
        elif index == len(rows) - 2:
            calls = ["sized(mut trace)"]
        else:
            args = f"({size}u64, {size}u32, {2**32 - 1 - int(size)}u32)"
            calls = [name + args for name in (
                "Node_K__V__make_node<u32, u32>", "Node_K__V__make_node__u32_u32", "make",
            )]
        for variant, call in enumerate(calls):
            setup = "let trace = 0u32" if len(calls) == 1 else ""
            effect = f"assert trace == {rows[-1]}u32" if setup else ""
            yield f"""test "recursive links {index} {variant}" {{
    {setup}
    let node = {call}
    assert node.key == Option<u32>.{key}
    assert node.value == Option<u32>.{value}
    assert node.forward.len() == {size}u64
    for i in 0u64..node.forward.len() {{ assert node.forward[i] == 0u64 }}
    {effect}
}}"""


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned tools and Rust")
class RecursiveLinks(unittest.TestCase):
    def test_constructors(self):
        pin = json.loads((ROOT / "benchmarks/sources.json").read_text())["TheAlgorithms/Rust"]
        source = subprocess.check_output(
            ["git", "show", f"{pin}:src/data_structures/skip_list.rs"], cwd=CHECKOUT, text=True,
        )
        # Compile the complete Node and its impl without the rand-dependent collection.
        node = source[source.index("use std::"):source.index("/// A probabilistic")]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port, rows = translate_and_run(root, node + PROBES, DRIVER)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("resize_with_input", "push", "store", "assign", "deref", "spoof", "computed", "unrelated"):
                self.assertIsNotNone(todos[name], name)
            native(root, port, list(cases(rows)))


if __name__ == "__main__":
    unittest.main()
