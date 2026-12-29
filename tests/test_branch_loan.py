"""Call both loan entry points, restore the selected slot and compare with Rust."""

import ast
import json
from pathlib import Path
import tempfile
import unittest

from test_branch_insert import TREES, native, source_for, translate_and_run
from test_branch_remove import SELECTED, WRAPPERS
from test_recursive_branch_argument import CHECKOUT, rows
from test_typed import installed

DRIVER = """
fn main() {
    for right in [false, true] {
        for populated in [false, true] {
            let leaf = |value| Some(Box::new(NODE { value, META: 1, left: None, right: None }));
            let mut t = TREE { length: 2, root: Some(Box::new(NODE {
                value: 2, META: 2,
                left: if populated != right { leaf(1) } else { None },
                right: if populated == right { leaf(3) } else { None },
            })) };
            dump(&t);
            let node = t.root.as_mut().unwrap();
            let side = if right { Side::Right } else { Side::Left };
            let loan = node.child_mut(side);
            let old = std::mem::replace(loan, leaf(if right { 5 } else { 0 }));
            dump(&TREE { root: old, length: populated as usize });
            dump(&t);
            let mut trace = 0;
            println!("{} {}", choose(&mut t.root, right, &mut trace), trace);
            dump(&t);
        }
    }
}
"""

UNSAFE = """
fn stored(n: &mut NODE<u32>, side: Side) -> &mut Slot {
    let slot = n.child_mut(side);
    slot
}
fn computed(nodes: &mut Vec<Box<NODE<u32>>>, trace: &mut u32) -> bool {
    drain(nodes[0].child_mut(Side::Right), true, trace)
}
"""


def loan_cases(node, output):
    assert len(output) == 20
    for index in range(0, len(output), 5):
        before, old, updated = map(ast.literal_eval, output[index:index + 3])
        found, trace = output[index + 3].split()
        after = ast.literal_eval(output[index + 4])
        side, first, value = ("Left", "true", 0) if index < 10 else ("Right", "false", 5)
        for suffix in ("<u32>", "__u32"):
            yield f"""test "loan {index} {suffix}" {{
    let data: Vec<((u32, u64), u64)> = {rows(before)}
    let owner = match move baOpenBranch<u32>(mut data) {{
        .Some(boxed) => boxed.take(), .None => {{ assert false }}
    }}
    let (first, slot) = {node}_T__child_mut{suffix}(mut owner, Side.{side})
    assert first == {first}
    let replacement: Vec<((u32, u64), u64)> = {rows([(value, 1, 0)])}
    let saved = std.mem.replace(mut slot, baOpenBranch<u32>(mut replacement))
    assert baPackBranch<u32>(move saved) == {rows(old)}
    if first {{ owner.left = baPackBranch<u32>(move slot) }}
    else {{ owner.right = baPackBranch<u32>(move slot) }}
    let restored = Option<std.Box<{node}<u32>>>.Some(std.Box.new(move owner))
    assert baPackBranch<u32>(move restored) == {rows(updated)}
}}"""
        yield f"""test "translated caller {index}" {{
    let data: Vec<((u32, u64), u64)> = {rows(updated)}
    let root = baOpenBranch<u32>(mut data)
    let trace = 0u32
    assert choose(mut root, !{first}, mut trace) == {found}
    assert trace == {trace}u32
    assert baPackBranch<u32>(move root) == {rows(after)}
}}"""


@unittest.skipUnless(installed() and (CHECKOUT / "Cargo.toml").exists(), "requires pinned tools and Rust")
class BranchLoan(unittest.TestCase):
    def test_loan(self):
        for spec in TREES:
            with self.subTest(tree=spec[1]), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                source = source_for(*spec, WRAPPERS + SELECTED + UNSAFE, DRIVER)
                port, output = translate_and_run(root, *source)
                report = json.loads((port / "translation.json").read_text())
                todos = {f["name"]: f["todo"] for f in report["functions"]}
                for name in ("stored", "computed", "borrowed", "escaped"):
                    self.assertIsNotNone(todos[name])
                native(root, port, list(loan_cases(spec[2], output)))


if __name__ == "__main__":
    unittest.main()
