"""Differential checks for a mutable branch of a matched Option<Box<_>>."""

import ast
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_recursive_branch_argument import CHECKOUT, rows
from test_typed import CLI, ROOT, TOOLCHAIN, installed

TREES = [
    ("avl_tree", "AVLTree", "AVLNode", "height"),
    ("treap", "Treap", "TreapNode", "priority"),
]

WRAPPERS = """
pub fn add(t: &mut TREE<u32>, value: u32) -> bool { t.insert(value) }
#[derive(Clone, Copy)]
pub struct Keys { left: u32 }
impl Iterator for Keys {
    type Item = u32;
    fn next(&mut self) -> Option<Self::Item> {
        if self.left == 0 { return None; }
        self.left -= 1;
        Some(23)
    }
}
pub fn collect_keys(keys: Keys) -> TREE<u32> { TREE::from_iter(keys) }

type Slot = Option<Box<NODE<u32>>>;
fn observe(branch: &mut Slot, value: u32) -> bool { branch.take().is_some() && value > 0 }
fn overlap(root: &mut Slot) -> bool {
    if let Some(n) = root { observe(&mut n.left, n.value) } else { false }
}
fn borrowed(n: &mut Box<NODE<u32>>) -> bool { observe(&mut n.left, 1) }
fn escape(root: &mut Slot) -> Option<&mut Slot> {
    if let Some(n) = root { Some(&mut n.left) } else { None }
}
fn record(trace: &mut u32, value: u32) -> u32 {
    *trace = *trace * 10 + value;
    value
}
fn change(branch: &mut Slot, a: u32, b: u32, trace: &mut u32) -> bool {
    record(trace, 3);
    branch.take().is_some() && a < b
}
fn effects(root: &mut Slot, trace: &mut u32) -> bool {
    if let Some(n) = root {
        return change(&mut n.left, record(trace, 1), record(trace, 2), trace);
    }
    false
}
"""

DUMP = """
fn dump(t: &TREE<u32>) {
    fn visit(tree: &Slot, out: &mut Vec<(u32, usize, usize)>) {
        if let Some(n) = tree {
            let i = out.len();
            out.push((n.value, n.META, 0));
            visit(&n.left, out);
            out[i].2 = out.len() - i - 1;
            visit(&n.right, out);
        }
    }
    let mut rows = Vec::new();
    visit(&t.root, &mut rows);
    println!("{rows:?}");
}
"""

DRIVER = """
fn main() {
    let mut t = TREE::new();
    for key in [10, 5, 3, 8, 9, 12, 18, 10, 6, 7, 0, u32::MAX] {
        println!("{} {} {}", key, add(&mut t, key), t.len());
        dump(&t);
    }
    for left in [0, 3] {
        dump(&collect_keys(Keys { left }));
    }
    let mut trace = 0;
    println!("{} {}", effects(&mut t.root, &mut trace), trace);
    dump(&t);
}
"""


def source_for(module, tree, node, meta, wrappers, driver):
    pin = json.loads((ROOT / "benchmarks/sources.json").read_text())["TheAlgorithms/Rust"]
    source = subprocess.check_output(
        ["git", "show", f"{pin}:src/data_structures/{module}.rs"], cwd=CHECKOUT, text=True,
    )
    def expand(s):
        return s.replace("TREE", tree).replace("NODE", node).replace("META", meta)
    return source + expand(wrappers), expand(DUMP + driver)


def translate_and_run(root, source, driver):
    rust = root / "input.rs"
    rust.write_text(source)
    port = root / "port"
    subprocess.run([*CLI, rust, port], check=True, stdout=subprocess.DEVNULL)
    exe = root / "oracle"
    subprocess.run(
        ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", "-Awarnings", "-", "-o", exe],
        input=source + driver, text=True, check=True,
    )
    return port, subprocess.check_output([exe], text=True).splitlines()


def native(root, port, cases):
    with (port / "port.blood").open("a") as module:
        module.write("\n" + "\n\n".join(cases) + "\n")
    env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
    subprocess.run(["blood", "check", "--db", root / "check"], cwd=port, env=env, check=True)
    run = subprocess.run(
        ["blood", "test", "--engine", "native", "--db", root / "native", "port.blood"],
        cwd=port, env=env, capture_output=True, text=True,
    )
    output = run.stdout + run.stderr
    count = len(cases)
    assert run.returncode == 0, output
    assert f"executed={count} passed={count} failed=0 skipped=0 refused=0" in output, output


def clock(name, nanos, body):
    # Replay the priority actually sampled by Rust. Duplicates and empty
    # iterators must not poll the clock at all.
    result = ".Ok(BaDuration { secs: 1, nanos: " + str(nanos) + " })"
    if nanos is None:
        result = "assert false"
    return f"""
layer Sample{name}: BaClock {{
    fn since_unix_epoch() -> std.Result<BaDuration, BaDurationError> {{ {result} }}
}}
test "branch {name}" {{ provide {{ Sample{name} }} {{ {body} }} }}"""


def insert_cases(tree, output):
    cases = []
    before = []

    def case(body, nanos=None):
        index = len(cases)
        if tree == "Treap":
            cases.append(clock(index, nanos, body))
        else:
            cases.append(f'test "branch {index}" {{ {body} }}')

    prefix = tree + "_T__"
    for i in range(0, len(output) - 4, 2):
        key, added, length = output[i].split()
        after = ast.literal_eval(output[i + 1])
        priority = next(p for v, p, _ in after if v == int(key)) if added == "true" else None
        for fn in ("insert<u32>", "insert__u32", prefix + "insert<u32>", prefix + "insert__u32", "add"):
            method = fn.startswith(prefix) or fn == "add"
            target = "t" if method else "t.root"
            size = f"assert t.length == {length}u64" if method else ""
            case(f"""
    let data: Vec<((u32, u64), u64)> = {rows(before)}
    let t = {tree}<u32> {{ root: baOpenBranch<u32>(mut data), length: {len(before)}u64 }}
    assert {fn}(mut {target}, {key}u32) == {added}
    {size}
    assert baPackBranch<u32>(move t.root) == {rows(after)}
""", priority)
        before = after

    for left, line in zip([0, 3], output[-4:-2]):
        expected = ast.literal_eval(line)
        for fn in (prefix + "from_iter<u32, Keys, Keys>", prefix + "from_iter__u32_Keys", "collect_keys"):
            case(f"""
    let t = {fn}(Keys {{ left: {left}u32 }})
    assert t.length == {len(expected)}u64
    assert baPackBranch<u32>(move t.root) == {rows(expected)}
""", expected[0][1] if expected else None)

    result, trace = output[-2].split()
    case(f"""
    let data: Vec<((u32, u64), u64)> = {rows(before)}
    let root = baOpenBranch<u32>(mut data)
    let trace = 0u32
    assert effects(mut root, mut trace) == {result}
    assert trace == {trace}u32
    assert baPackBranch<u32>(move root) == {rows(ast.literal_eval(output[-1]))}
""")
    return cases


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned tools and Rust")
class BranchInsert(unittest.TestCase):
    def test_insert(self):
        for spec in TREES:
            with self.subTest(module=spec[0]), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                port, output = translate_and_run(root, *source_for(*spec, WRAPPERS, DRIVER))
                report = json.loads((port / "translation.json").read_text())
                todos = {f["name"]: f["todo"] for f in report["functions"]}
                for name in ("escape", "overlap", "borrowed"):
                    self.assertEqual(todos[name], "recursive vector destructuring or update")
                native(root, port, insert_cases(spec[1], output))


if __name__ == "__main__":
    unittest.main()
