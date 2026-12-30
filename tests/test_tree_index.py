import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", Path(__file__).resolve().parents[2] / "clones" / "Rust"))

SOURCE = r'''
use std::collections::BTreeMap;
use std::cell::Cell;

pub fn degree<V: Ord + Copy>(tree: &BTreeMap<V, Vec<V>>, key: V) -> usize { tree[&key].len() }
pub fn degree_u8(tree: &BTreeMap<u8, Vec<u8>>, key: u8) -> usize { degree(tree, key) }
pub fn scalar<V: Ord + Copy>(tree: &BTreeMap<V, u64>, key: V) -> u64 { tree[&key] }
pub fn scalar_u8(tree: &BTreeMap<u8, u64>, key: u8) -> u64 { scalar(tree, key) }
pub fn key_effect(tree: &BTreeMap<u8, u64>, log: &mut u64, key: u8) -> u64 {
    tree[&{ *log = *log * 10 + key as u64; key }]
}
pub fn cell_value(tree: &BTreeMap<u8, Cell<u64>>, key: u8) -> u64 { tree[&key].get() }
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd)]
pub struct ManualKey(pub u8);
impl Ord for ManualKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering { self.0.cmp(&other.0) }
}
pub fn manual_key(tree: &BTreeMap<ManualKey, u64>, key: ManualKey) -> u64 { tree[&key] }
'''

ORACLE_MAIN = r'''
fn main() {
    let tree = BTreeMap::from([(1u8, vec![2u8, 3]), (4, vec![5]), (7, vec![])]);
    println!("degree {}", degree(&tree, 1));
    println!("degreecaller {}", degree_u8(&tree, 4));
    let scalars = BTreeMap::from([(1u8, 30u64), (4, 40), (7, 70)]);
    println!("scalar {}", scalar(&scalars, 7));
    println!("scalarcaller {}", scalar_u8(&scalars, 1));
    let mut log = 2u64;
    println!("effect {} {}", key_effect(&scalars, &mut log, 4), log);
}
'''


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class TreeIndex(unittest.TestCase):
    def translate(self, source, target):
        result = subprocess.run([*CLI, source, target], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def check_and_native(self, root, port, test, panic=False):
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            ["blood", "--db", str(root / (test.stem + "-check-db")), "check", "--json", "--all-errors"],
            cwd=port,
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
        native = subprocess.run(
            ["blood", "--db", str(root / (test.stem + "-test-db")), "test", "--engine", "native", test.name],
            cwd=port,
            env=env,
            capture_output=True,
            text=True,
        )
        output = native.stdout + native.stderr
        if panic:
            self.assertNotEqual(native.returncode, 0, output)
            self.assertIn("failed=1", output)
            self.assertIn("assertion_failed", output)
        else:
            self.assertEqual(native.returncode, 0, output)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)

    def test_ordered_index_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "tree_index.rs"
            source.write_text(SOURCE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = {}
            for line in subprocess.check_output([binary], text=True).splitlines():
                parts = line.split()
                rows[parts[0]] = parts[1:]
            self.assertEqual(rows, {
                "degree": ["2"],
                "degreecaller": ["1"],
                "scalar": ["70"],
                "scalarcaller": ["30"],
                "effect": ["40", "24"],
            })

            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["degree", "degree_u8", "scalar", "scalar_u8", "key_effect"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["cell_value"]["todo"], "map index requires a snapshot")
            self.assertEqual(items["manual_key"]["todo"], "map edit requires a direct receiver and an ordered scalar key")

            test = port / "tree_index_test.blood"
            test.write_text('''namespace baport

test "ordered map index" {
    let tree: Vec<(u8, Vec<u8>)> = [(1u8, [2u8, 3u8]), (4u8, [5u8]), (7u8, [])]
    assert degree<u8>(tree, 1u8) == 2u64
    assert degree__u8(tree, 4u8) == 1u64
    assert degree_u8(tree, 4u8) == 1u64
    assert degree<u8>(tree, 7u8) == 0u64
    let scalars: Vec<(u8, u64)> = [(1u8, 30u64), (4u8, 40u64), (7u8, 70u64)]
    assert scalar<u8>(scalars, 7u8) == 70u64
    assert scalar__u8(scalars, 4u8) == 40u64
    assert scalar_u8(scalars, 1u8) == 30u64
    let log: u64 = 2
    assert key_effect(scalars, mut log, 4u8) == 40u64
    assert log == 24u64
}
''')
            self.check_and_native(root, port, test)

            panic_test = port / "tree_index_panic_test.blood"
            panic_test.write_text('''namespace baport

test "missing ordered index panics" {
    let scalars: Vec<(u8, u64)> = [(1u8, 30u64)]
    let _ = scalar<u8>(scalars, 2u8)
}
''')
            self.check_and_native(root, port, panic_test, panic=True)

    def test_recursive_children_are_restored_before_owner_reads(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "scoped.rs"
            source.write_text("""
struct Node<T> { keys: Vec<T>, children: Vec<Node<T>> }
struct Tree<T> { root: Node<T> }
struct Writer { count: usize }

impl Writer {
    fn append(&mut self, child: &mut Node<u32>, key: u32) {
        child.keys.push(key);
        self.count += 1;
    }
    fn read(&self, child: &Node<u32>) -> usize { child.keys.len() }
    fn view<'a>(&self, child: &'a Node<u32>) -> &'a [u32] { &child.keys }
}
fn grow<T>(tree: &mut Tree<T>, mut other: Node<T>) {
    std::mem::swap(&mut other, &mut tree.root);
    tree.root.children.insert(0, other);
}
fn relay<T>(tree: &mut Tree<T>, other: Node<T>) { grow(tree, other) }
fn direct(tree: &mut Tree<u32>, other: Node<u32>) { relay(tree, other) }
fn size(node: &Node<u32>) -> usize { node.children.len() }
fn update(writer: &mut Writer, node: &mut Node<u32>, key: u32) -> usize {
    if size(node) == 0 { return 0; }
    writer.append(&mut node.children[0], key);
    if key == 7 { return size(node); }
    writer.read(&node.children[0]) + size(node)
}
fn observe(writer: &Writer, node: &mut Node<u32>) -> usize {
    writer.read(&node.children[size(node) - 1])
}
fn escape<'a>(writer: &Writer, node: &'a mut Node<u32>) -> &'a [u32] {
    let _ = size(node);
    writer.view(&node.children[0])
}
fn shared(writer: &Writer, node: &Node<u32>) -> usize { writer.read(&node.children[0]) }
fn observe_insert(node: &mut Node<u32>, other: Node<u32>) {
    node.children.insert(size(node), other);
}
""")
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            blocked = {item["rust"] for item in report["functions"] if item["todo"]}
            self.assertEqual(blocked, {"observe", "escape", "shared", "observe_insert"})
            test = port / "scoped_test.blood"
            test.write_text("""namespace baport

test "a later owner read sees writes to the original subtree" {
    let tree = Tree<u32> { root: Node<u32> { keys: [1u32], children: [] } }
    let writer = Writer { count: 0 }
    assert update(mut writer, mut tree.root, 7) == 0
    grow<u32>(mut tree, move Node<u32> { keys: [2u32], children: [] })
    assert update(mut writer, mut tree.root, 7) == 1
    assert update(mut writer, mut tree.root, 8) == 4
    assert writer.count == 2
    relay<u32>(mut tree, move Node<u32> { keys: [3u32], children: [] })
    grow__u32(mut tree, move Node<u32> { keys: [4u32], children: [] })
    relay__u32(mut tree, move Node<u32> { keys: [5u32], children: [] })
    direct(mut tree, move Node<u32> { keys: [6u32], children: [] })
    assert tree.root.children.len() == 1
    assert tree.root.children[0].len() == 5
    assert tree.root.children[0][0].1 == 5
    assert tree.root.children[0][4].0 == [1u32, 7u32, 8u32]
}
""")
            self.check_and_native(root, port, test)

    def test_recursive_search_preserves_the_lender(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "search.rs"
            source.write_text("""
struct Node<T> { keys: Vec<T>, children: Vec<Node<T>> }
struct Tree<T> { top: Node<T> }

fn contains<T: Copy + Ord>(tree: &Tree<T>, key: T) -> bool {
    let mut cursor = &tree.top;
    loop {
        match cursor.keys.binary_search(&key) {
            Ok(_) => return true,
            Err(i) => {
                if cursor.children.is_empty() { return false; }
                cursor = &cursor.children[i];
            }
        }
    }
}
fn via<T: Copy + Ord>(tree: &Tree<T>, key: T) -> bool { contains(tree, key) }
fn direct(tree: &Tree<u32>, key: u32) -> bool { via(tree, key) }
fn indirect(tree: &Tree<u32>, key: u32) -> bool { direct(tree, key) }
fn escape(tree: &Tree<u32>) -> &Node<u32> {
    let mut cursor = &tree.top;
    cursor = &cursor.children[0];
    cursor
}
fn retained(tree: &Tree<u32>) -> usize {
    let mut cursor = &tree.top;
    let old = cursor;
    cursor = &cursor.children[0];
    old.children.len() + cursor.children.len()
}
fn noncopy<T>(tree: &Tree<T>) -> usize {
    let mut cursor = &tree.top;
    cursor = &cursor.children[0];
    cursor.children.len()
}
fn captured(tree: &Tree<u32>) -> usize {
    let mut cursor = &tree.top;
    cursor = &cursor.children[0];
    let count = || cursor.children.len();
    count()
}
fn switch(tree: &Tree<u32>, other: &Tree<u32>) -> usize {
    let mut cursor = &tree.top;
    cursor = &other.top.children[0];
    cursor.children.len()
}
""")
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            blocked = {item["rust"] for item in report["functions"] if item["todo"]}
            self.assertEqual(blocked, {"escape", "retained", "noncopy", "captured", "switch"})
            test = port / "search_test.blood"
            test.write_text("""namespace baport
test "each descent leaves the root and both children available" {
    let tree = Tree<u32> { top: Node<u32> {
        keys: [4u32], children: [[([2u32], 1u64)], [([8u32], 1u64)]]
    } }
    for key in 0u32..10u32 {
        let found = key == 2 || key == 4 || key == 8
        assert contains<u32>(tree, move key) == found
        assert contains__u32(tree, key) == found
        assert via<u32>(tree, move key) == found
        assert via__u32(tree, key) == found
        assert direct(tree, key) == found
        assert indirect(tree, key) == found
    }
    assert tree.top.keys == [4u32]
    assert tree.top.children.len() == 2
    assert tree.top.children[0][0].0 == [2u32]
    assert tree.top.children[1][0].0 == [8u32]
}
""")
            self.check_and_native(root, port, test)

    def test_shared_branch_cursor_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "lookup.rs"
            source.write_text("""
use std::cmp::Ordering;

struct Node<T> {
    key: T,
    id: usize,
    before: Option<Box<Node<T>>>,
    after: Option<Box<Node<T>>>,
}

pub struct Index<T> {
    top: Option<Box<Node<T>>>,
}

pub fn lookup<T: Ord>(index: &Index<T>, value: &T) -> bool {
    let mut cursor = &index.top;
    while let Some(node) = cursor {
        cursor = match value.cmp(&node.key) {
            Ordering::Equal => return true,
            Ordering::Less => &node.before,
            Ordering::Greater => &node.after,
        }
    }
    false
}
pub fn inner(t: &Index<i32>, x: i32) -> bool { lookup(t, &x) }
pub fn outer(t: &Index<i32>, x: i32) -> bool { inner(t, x) }

struct Walk<'a, T> { pending: Vec<&'a Node<T>> }

fn start<T>(index: &Index<T>, cap: usize) -> Walk<'_, T> {
    let mut path = Walk { pending: Vec::with_capacity(cap) };
    let mut cursor = &index.top;
    while let Some(node) = cursor {
        path.pending.push(node.as_ref());
        cursor = &node.after;
    }
    path
}

fn step<'a, T>(path: &mut Walk<'a, T>) -> Option<&'a Node<T>> {
    if let Some(node) = path.pending.pop() {
        let mut cursor = &node.before;
        while let Some(branch) = cursor {
            path.pending.push(branch.as_ref());
            cursor = &branch.after;
        }
        Some(node)
    } else {
        None
    }
}

fn advance<'a, T>(path: &mut Walk<'a, T>) -> Option<&'a T> {
    match step(path) {
        Some(node) => Some(&node.key),
        None => None,
    }
}

fn inner_step<'a>(path: &mut Walk<'a, i32>) -> Option<&'a i32> { advance(path) }
fn outer_step<'a>(path: &mut Walk<'a, i32>) -> Option<&'a i32> { inner_step(path) }
fn bad_alias<'a>(path: &mut Walk<'a, i32>) -> Option<&'a Node<i32>> {
    if let Some(node) = path.pending.pop() {
        let alias = node;
        Some(alias)
    } else { None }
}
fn bad_capture<'a>(path: &mut Walk<'a, i32>) -> Option<&'a Node<i32>> {
    if let Some(node) = path.pending.pop() {
        let capture = || Some(node);
        capture()
    } else { None }
}
fn bad_payload<'a>(path: &mut Walk<'a, i32>) -> Option<&'a i32> {
    if let Some(node) = path.pending.pop() { Some(&node.key) } else { None }
}
fn bad_stack<'a>(stack: &mut Vec<&'a Node<i32>>) -> Option<&'a Node<i32>> {
    if let Some(node) = stack.pop() { Some(node) } else { None }
}
fn bad_item(index: &Index<String>) -> Walk<'_, String> { start(index, 2) }

pub fn other(tree: &Index<i32>, second: &Index<i32>) -> bool {
    let mut cursor = &tree.top;
    if let Some(node) = cursor {
        cursor = match 1.cmp(&node.key) {
            Ordering::Equal => return true,
            _ => &second.top,
        };
    }
    if let Some(node) = cursor { return 2.cmp(&node.key) == Ordering::Equal; }
    false
}
pub fn borrow_key(index: &Index<i32>) -> Option<&i32> {
    let mut cursor = &index.top;
    while let Some(node) = cursor {
        cursor = match 1.cmp(&node.key) {
            Ordering::Equal => return Some(&node.key),
            _ => &node.before,
        };
    }
    None
}
pub fn mutate(index: &mut Index<i32>) {
    let mut cursor = &mut index.top;
    while let Some(node) = cursor {
        node.id += 1;
        cursor = &mut node.after;
    }
}
pub fn alias(index: &Index<i32>) -> bool {
    let mut cursor = &index.top;
    let old = cursor;
    while let Some(node) = cursor {
        cursor = match 1.cmp(&node.key) {
            Ordering::Equal => return true,
            _ => &node.before,
        };
    }
    old.is_some()
}
pub fn capture(index: &Index<i32>) -> bool {
    let mut cursor = &index.top;
    while let Some(node) = cursor {
        let f = || 2.cmp(&node.key);
        cursor = match f() {
            Ordering::Equal => return true,
            _ => &node.before,
        };
    }
    false
}
pub fn noncopy(index: &Index<String>, x: &String) -> bool { lookup(index, x) }
""")
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            blocked = {f["name"] for f in report["functions"] if f["todo"]}
            self.assertEqual(blocked, {
                "other", "borrow_key", "mutate", "alias", "capture", "noncopy",
                "bad_alias", "bad_capture", "bad_payload", "bad_stack", "bad_item",
            })
            instances = {i["name"] for i in report["instances"] if not i["todo"]}
            self.assertLessEqual({"lookup__i32", "advance__i32", "step__i32"}, instances)

            source.write_text(source.read_text() + """
fn main() {
    let leaf = |key, id| Some(Box::new(Node { key, id, before: None, after: None }));
    let tree = Index { top: Some(Box::new(Node {
        key: 4, id: 0,
        before: Some(Box::new(Node { key: 1, id: 2, before: None, after: leaf(3, 5) })),
        after: leaf(8, 9),
    })) };
    let mut path = start(&tree, 1);
    while let Some(node) = step(&mut path) {
        println!("step {} {} {}", node.key, node.id, path.pending.len());
    }
    assert!(outer_step(&mut path).is_none());
    for key in -1..10 {
        println!("{} {}", key, outer(&tree, key));
    }
}
""")
            oracle = root / "oracle"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", source, "-o", oracle], check=True)
            lines = ["""namespace baport
test "search leaves both subtrees and metadata intact" {
    let rows: Vec<((i32, u64), u64)> = [
        ((4i32, 0u64), 2u64), ((1i32, 2u64), 0u64),
        ((3i32, 5u64), 0u64), ((8i32, 9u64), 0u64)
    ]
    let saved = rows.clone()
    let tree = Index<i32> { top: baOpenBranch<i32>(mut rows) }
    let empty = Index<i32> { top: .None }
    assert !lookup<i32>(empty, 0)
    let nil = start<i32>(empty, 0)
    assert step<i32>(mut nil).is_none()"""]
            steps = []
            for line in subprocess.check_output([oracle], text=True).splitlines():
                if line.startswith("step "):
                    steps.append(line.split()[1:])
                    continue
                key, found = line.split()
                for function in ("lookup<i32>", "lookup__i32", "inner", "outer"):
                    lines.append(f"    assert {function}(tree, {key}i32) == {found}")
            self.assertEqual(len(steps), 4)
            for i, function in enumerate((
                "step<i32>", "step__i32", "advance<i32>", "advance__i32", "inner_step", "outer_step"
            )):
                lines.append(f"    let path{i} = start<i32>(tree, 1)")
                call = f"{function}(mut path{i})"
                for key, metadata, size in steps:
                    if function.startswith("step"):
                        lines.extend([
                            f"    if {call} is .Some(n) {{",
                            f"        assert n.key == {key}i32 && n.id == {metadata}u64",
                            "    } else { assert false }",
                        ])
                    else:
                        lines.append(f"    assert {call} == Option<i32>.Some({key}i32)")
                    lines.append(f"    assert path{i}.pending.len() == {size}u64")
                lines.extend([f"    assert {call}.is_none()"] * 2)
            lines.extend(["    assert baPackBranch<i32>(move tree.top) == saved", "}"])
            test = port / "lookup_test.blood"
            test.write_text("\n".join(lines) + "\n")
            self.check_and_native(root, port, test)

    def test_real_prufer_encode(self):
        real = CHECKOUT / "src/graph/prufer_code.rs"
        if not real.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            self.translate(real, port)
            report = json.loads((port / "translation.json").read_text())
            self.assertIn("prufer_encode", report["symbols"])
            test = port / "prufer_encode_test.blood"
            test.write_text("""namespace baport

test "ordered leaf removal" {
    let tree: Vec<(u8, Vec<u8>)> = [
        (1u8, [2u8, 3u8]), (2u8, [1u8, 4u8, 5u8]), (3u8, [1u8, 6u8, 7u8]),
        (4u8, [2u8]), (5u8, [2u8]), (6u8, [3u8]), (7u8, [3u8]),
    ]
    assert prufer_encode<u8>(tree) == [3u8, 3u8, 2u8, 2u8, 1u8]
    assert tree[1].1 == [1u8, 4u8, 5u8]
}
""")
            self.check_and_native(root, port, test)

    def test_recursive_dictionary_links_and_round_trips(self):
        real = CHECKOUT / "src/general/huffman_encoding.rs"
        if not real.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text("#[path=" + json.dumps(str(real)) + "]\npub mod huffman_encoding;\n")
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            build = items["huffman_encoding::HuffmanDictionary::<T>::new"]
            encode = items["huffman_encoding::HuffmanDictionary::<T>::encode"]
            decode = items["huffman_encoding::HuffmanEncoding::decode"]
            for method in (build, encode, decode):
                self.assertIsNone(method["todo"], method)
            # Instantiate the generic dictionary in a second file. Checking
            # the declarations alone missed the recursive layout at link time.
            test = port / "dictionary_test.blood"
            test.write_text(f"""namespace baport
test "dictionary with two leaves" {{
    let weights: Vec<(u32, u64)> = [(3, 1), (7, 2)]
    match {build['name']}<u32>(weights[..]) {{
        .None => {{ assert false }},
        .Some(dict) => {{
            let input: Vec<u32> = [7, 3, 7, 7]
            let encoded = {encode['name']}<u32>(dict, input[..])
            assert encoded.num_bits == 4u64
            assert encoded.data[0] == 13u64
            assert {decode['name']}<u32>(encoded, dict).unwrap_or([]) == input
        }},
    }}
}}
""")
            self.check_and_native(root, port, test)


if __name__ == "__main__":
    unittest.main()
