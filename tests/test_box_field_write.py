"""Direct differential tests for field writes inside owned boxes.

An exclusively owned Box has a unique payload, so copying the payload out,
updating one field on the copy and storing it back is invisible to the
program: rustc orders the RHS before the write, no user code runs while the
copy is outside the box, and earlier shared snapshots of immutable payload
data keep their frozen values exactly like rustc's disjoint-field borrows.
Only plain concrete payloads are exact: generic values cannot leave Blood's
box view, and concrete monomorphizations of user-defined generic types have
no native link in Blood 0.0.23.
"""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

SOURCE = r'''
pub struct Node {
    pub value: u8,
    pub left: Option<Box<Node>>,
    pub right: Option<Box<Node>>,
}

pub fn leaf(value: u8) -> Box<Node> {
    Box::new(Node { value, left: None, right: None })
}

pub fn set_value(mut node: Box<Node>, v: u8) -> Box<Node> {
    node.value = v;
    node
}

pub fn insert(mut node: Box<Node>, v: u8) -> Box<Node> {
    if v <= node.value {
        node.left = match node.left {
            Some(child) => Some(insert(child, v)),
            None => Some(leaf(v)),
        };
    } else {
        node.right = match node.right {
            Some(child) => Some(insert(child, v)),
            None => Some(leaf(v)),
        };
    }
    node
}

pub fn nested_write(mut node: Box<Node>, v: u8) -> Box<Node> {
    node.value = v.wrapping_add(1);
    node.value = node.value.wrapping_add(v);
    node
}

pub fn collect_values(node: &Box<Node>, out: &mut Vec<u8>) {
    out.push(node.value);
    if let Some(child) = &node.left {
        collect_values(child, out);
    }
    if let Some(child) = &node.right {
        collect_values(child, out);
    }
}

pub fn build_and_read(values: &[u8]) -> Vec<u8> {
    let mut root = leaf(128);
    for v in values {
        root = insert(root, *v);
    }
    let mut out = Vec::new();
    collect_values(&root, &mut out);
    out
}

pub struct Wrap {
    pub inner: Inner,
    pub tag: u8,
}

pub struct Inner {
    pub count: u32,
    pub total: u32,
}

pub fn deep_write(mut w: Box<Wrap>, c: u32, t: u32) -> Box<Wrap> {
    w.inner.count = c;
    w.inner.total = t;
    w.tag = 7;
    w
}

pub fn generic_write<T: Copy>(mut node: Box<Pair<T>>, v: T) -> Box<Pair<T>> {
    node.first = v;
    node
}

pub struct Pair<T> {
    pub first: T,
    pub second: T,
}
'''

ORACLE = r'''
fn emit(name: &str, values: &[u8]) {
    println!("    assert {name}.len() == {}u64", values.len());
    for (index, value) in values.iter().enumerate() {
        println!("    assert {name}[{index}u64] == {value}u8");
    }
}
fn main() {
    println!("namespace baport");
    println!("test \u{22}box field writes match rust\u{22} {{");
    for (case, values) in [
        vec![1u8, 200, 5, 250, 3],
        vec![128u8],
        vec![200u8, 3, 250],
        vec![],
    ]
    .into_iter()
    .enumerate()
    {
        let out = build_and_read(&values);
        println!("    let in{case}: Vec<u8> = [{}]", values.iter().map(|v| format!("{v}u8")).collect::<Vec<_>>().join(", "));
        println!("    let tree{case}: Vec<u8> = build_and_read(in{case})");
        emit(&format!("tree{case}"), &out);
    }
    let w = Box::new(Wrap { inner: Inner { count: 0, total: 0 }, tag: 0 });
    let w = deep_write(w, 11, 22);
    println!("    let w: Wrap = Wrap {{ inner: Inner {{ count: 0u32, total: 0u32 }}, tag: 0u8 }}");
    println!("    let w2: Wrap = deep_write(move w, 11u32, 22u32)");
    println!("    assert w2.inner.count == {}u32", w.inner.count);
    println!("    assert w2.inner.total == {}u32", w.inner.total);
    println!("    assert w2.tag == {}u8", w.tag);
    let n = set_value(leaf(9), 4);
    println!("    let n: std.Box<Node> = set_value(leaf(9u8), 4u8)");
    println!("    assert (n).get().value == {}u8", n.value);
    let nw = nested_write(leaf(1), 5);
    println!("    let nw: std.Box<Node> = nested_write(leaf(1u8), 5u8)");
    println!("    assert (nw).get().value == {}u8", nw.value);
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class BoxFieldWrite(unittest.TestCase):
    def test_box_field_write_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            source = root / "input.rs"
            source.write_text(SOURCE)
            result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for name in [
                "leaf",
                "set_value",
                "insert",
                "nested_write",
                "collect_values",
                "build_and_read",
                "deep_write",
            ]:
                self.assertIsNone(functions[name]["todo"], (name, functions[name]["todo"]))
            self.assertIsNotNone(functions["generic_write"]["todo"])

            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE)
            binary = root / "oracle-bin"
            compile_result = subprocess.run(
                ["rustc", "-C", "overflow-checks=on", oracle_source, "-O", "-o", binary],
                capture_output=True, text=True,
            )
            self.assertEqual(compile_result.returncode, 0, compile_result.stderr)
            oracle = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            (port / "box_write_test.blood").write_text(oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check.db"), "check", "--json", "--all-errors"],
                cwd=port, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            native = subprocess.run(
                ["blood", "--db", str(root / "native.db"), "test", "box_write_test.blood", "--engine", "native"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)


import os

if __name__ == "__main__":
    unittest.main()
