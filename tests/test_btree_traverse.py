"""Compare nested shared projections and Debug stream output on the pinned B-tree."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native
from test_print_services import capture
from test_recursive_branch_argument import CHECKOUT
from test_typed import CLI, ROOT, TOOLCHAIN, installed

WRAPPERS = """
pub fn visit(t: &BTree<u32>) { t.traverse() }

fn tick(trace: &mut u32, digit: u32) -> usize {
    *trace = *trace * 10 + digit;
    0
}
fn read(node: &Node<u32>, _: usize) -> u32 { node.keys[0] }
fn probe(node: &Node<u32>, trace: &mut u32) -> u32 {
    read(&node.children[tick(trace, 1)], tick(trace, 2))
}

fn leak(node: &Node<u32>) -> &Node<u32> { node.children.last().unwrap() }
fn expose(node: &Node<u32>) -> &Node<u32> { node }
fn forward(node: &Node<u32>) -> &Node<u32> { expose(&node.children[0]) }

#[derive(Clone, Copy)]
struct Loud;
impl std::fmt::Debug for Loud {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        print!("effect");
        f.write_str("value")
    }
}
fn print_effect(keys: &Vec<Loud>) { print!("{:?}", keys) }
fn print_items<T: std::fmt::Debug>(keys: &Vec<T>) { print!("{:?}", keys) }
fn indirect_effect(keys: &Vec<Loud>) { print_items(keys) }
"""

INPUTS = [
    (2, []),
    (2, [0, 42, 4294967295]),
    (2, [8, 3, 1, 11, 7, 4, 2, 12, 6, 5, 10, 9, 8, 0, 4294967295]),
    (3, list(range(29, 0, -1))),
]


def cases(exe):
    calls = [
        "BTreeProps_traverse_node<u32>(tree.root, 2u64)",
        "BTreeProps_traverse_node__u32(tree.root, 2u64)",
        "BTree_T__traverse<u32>(tree)",
        "BTree_T__traverse__u32(tree)",
        "visit(tree)",
    ]
    for index, (factor, keys) in enumerate(INPUTS):
        setup = [f"let tree = BTree_T__new<u32>({factor}u64)"]
        setup.extend(f"BTree_T__insert<u32>(mut tree, {key}u32)" for key in keys)
        stream = f"Stdout{index}"
        for op, call in enumerate(calls):
            body = "\n        ".join(setup)
            oracle = "Node" if op < 2 else "Tree"
            name = stream + oracle
            if op in (0, 2):
                data = subprocess.check_output([exe, str(index), oracle])
                layer = capture(name, data).replace(f"Ba{name}", "BaStdout")
            else:
                layer = ""
            yield layer + f"""
test "B-tree {index} call {op}" {{
    provide {{ Record{name} }} {{
        {body}
        {call}
        Inspect{name}.verify()
    }}
}}"""
    result, trace = subprocess.check_output([exe, "probe"], text=True).split()
    yield f"""test "shared argument order" {{
    let tree = BTree_T__new<u32>(2u64)
    for i in 1u32..6u32 {{ BTree_T__insert<u32>(mut tree, i) }}
    let trace = 0u32
    assert probe(tree.root, mut trace) == {result}u32
    assert trace == {trace}u32
}}"""


def driver():
    inputs = ", ".join(f"({k}, vec!{v})" for k, v in INPUTS)
    return """
fn main() {
    let args: Vec<_> = std::env::args().collect();
    if args[1] == "probe" {
        let mut t = BTree::new(2);
        for i in 1..6 { t.insert(i); }
        let mut trace = 0;
        println!("{} {}", probe(&t.root, &mut trace), trace);
        return;
    }
    let inputs: Vec<(usize, Vec<u32>)> = vec![INPUTS];
    let (factor, keys) = &inputs[args[1].parse::<usize>().unwrap()];
    let mut t = BTree::new(*factor);
    for key in keys { t.insert(*key); }
    if args[2] == "Node" { BTreeProps::traverse_node(&t.root, 2); }
    else { visit(&t); }
}
""".replace("INPUTS", inputs)


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned tools and Rust")
class BTreeTraverse(unittest.TestCase):
    def test_traverse(self):
        pin = json.loads((ROOT / "benchmarks/sources.json").read_text())["TheAlgorithms/Rust"]
        source = subprocess.check_output(
            ["git", "show", f"{pin}:src/data_structures/b_tree.rs"], cwd=CHECKOUT, text=True,
        ) + WRAPPERS
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            rust = root / "input.rs"
            rust.write_text(source)
            port = root / "port"
            subprocess.run([*CLI, rust, port], check=True, stdout=subprocess.DEVNULL)
            exe = root / "oracle"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", "-Awarnings", "-", "-o", exe],
                input=source + driver(), text=True, check=True,
            )
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("leak", "forward", "print_effect", "indirect_effect"):
                self.assertIsNotNone(todos[name])
            native(root, port, list(cases(exe)))


if __name__ == "__main__":
    unittest.main()
