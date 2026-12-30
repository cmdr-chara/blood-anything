import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate"]
CHECKOUT = Path(os.environ.get(
    "BA_ALGORITHMS_CHECKOUT",
    Path(__file__).resolve().parents[2] / "clones" / "Rust",
))
REAL_SOURCE = CHECKOUT / "src/data_structures/avl_tree.rs"

TREAP_SOURCE = CHECKOUT / "src/data_structures/treap.rs"

# Each entry has the operation and preorder rows (key, height/priority,
# left subtree size). The first row is the root, remaining rows its children.
AVL = [
    ("Left", [(10, 2, 0), (20, 1, 0)]),
    ("Right", [(10, 2, 1), (5, 1, 0)]),
    ("Left", [(10, 3, 0), (20, 2, 1), (15, 1, 0)]),
    ("Right", [(20, 3, 2), (10, 2, 0), (15, 1, 0)]),
    ("rebalance", [(20, 3, 2), (10, 2, 1), (5, 1, 0)]),
    ("rebalance", [(20, 3, 2), (10, 2, 0), (15, 1, 0)]),
    ("rebalance", [(5, 3, 0), (10, 2, 0), (15, 1, 0)]),
    ("rebalance", [(5, 3, 0), (15, 2, 1), (10, 1, 0)]),
    ("rebalance", [(10, 2, 1), (5, 1, 0), (15, 1, 0)]),
]
TREAP = [
    ("Left", [(10, 5, 0), (20, 9, 0)]),
    ("Right", [(10, 5, 1), (5, 9, 0)]),
    ("Left", [(10, 5, 1), (5, 9, 0)]),
    ("Right", [(10, 5, 0), (20, 9, 0)]),
    ("Left", [(10, 5, 0), (20, 9, 1), (15, 7, 0)]),
    ("rebalance", [(10, 5, 1), (5, 9, 0), (15, 9, 0)]),
    ("rebalance", [(10, 5, 1), (5, 6, 0), (15, 9, 0)]),
    ("rebalance", [(10, 9, 1), (5, 6, 0), (15, 9, 0)]),
]
TREES = [
    ("avl_tree", "AVLNode", "height", "Side", AVL),
    ("treap", "TreapNode", "priority", "Side_2", TREAP),
]


def rust_node(node, field, rows):
    if not rows:
        return "None"
    key, metadata, left_size = rows[0]
    left = rust_node(node, field, rows[1:1 + left_size])
    right = rust_node(node, field, rows[1 + left_size:])
    return (f"Some(Box::new({node} {{ value: {key}u64, {field}: {metadata}, "
            f"left: {left}, right: {right} }}))")


def oracle_module(module, node, field, cases):
    # Include the original Rust modules in the oracle binary so it can call
    # private methods without altering the library being translated.
    lines = [f'mod {module} {{', f'include!("../{module}.rs");', f'''
        fn dump(node: &{node}<u64>, rows: &mut Vec<(u64, usize, usize)>) {{
            let start = rows.len();
            rows.push((node.value, node.{field}, 0));
            if let Some(left) = &node.left {{ dump(left, rows) }}
            rows[start].2 = rows.len() - start - 1;
            if let Some(right) = &node.right {{ dump(right, rows) }}
        }}
        pub fn run() {{
    ''']
    for operation, rows in cases:
        action = "rebalance()" if operation == "rebalance" else f"rotate(Side::{operation})"
        lines.extend([
            f"let mut tree = {rust_node(node, field, rows)}.unwrap();",
            f"tree.{action};",
            "let mut rows = Vec::new();",
            "dump(&tree, &mut rows);",
            'for (key, meta, left) in rows { print!("{key} {meta} {left} "); }',
            "println!();",
        ])
    if node == "AVLNode":
        lines.extend([
            f"let mut empty = {rust_node(node, field, [(1, 1, 0)])}.unwrap();",
            "assert!(std::panic::catch_unwind(move || empty.rotate(Side::Left)).is_err());",
        ])
    lines.extend(["}", "}"])
    return "\n".join(lines)


def blood_rows(rows):
    return "[" + ", ".join(f"(({v}u64, {m}u64), {l}u64)" for v, m, l in rows) + "]"


def blood_cases(oracle, prefix=""):
    tests = []
    for module, node, field, side, cases in TREES:
        for index, (operation, rows) in enumerate(cases):
            key, meta, count = rows[0]
            left = blood_rows(rows[1:1 + count])
            right = blood_rows(rows[1 + count:])
            target = f"{prefix}{module}__{node}_T__"
            action = ("rebalance<u64>(mut tree)" if operation == "rebalance"
                      else f"rotate<u64>(mut tree, {side}.{operation})")
            expected = list(map(int, next(oracle).split()))
            assert len(expected) == 3 * len(rows)
            result = list(zip(expected[::3], expected[1::3], expected[2::3]))
            root, metadata, left_size = result[0]
            tests.extend([
                f'test "{module}{index}" {{',
                f"let tree = {node}<u64> {{ value: {key}u64, {field}: {meta}u64, left: {left}, right: {right} }}",
                target + action,
                f"assert tree.value == {root}u64",
                f"assert tree.{field} == {metadata}u64",
            ])
            for branch, values in (("left", result[1:1 + left_size]), ("right", result[1 + left_size:])):
                tests.append(f"assert tree.{branch}.len() == {len(values)}u64")
                for j, (value, data, size) in enumerate(values):
                    row = f"tree.{branch}[{j}u64]"
                    tests.extend([
                        f"assert {row}.0.0 == {value}u64",
                        f"assert {row}.0.1 == {data}u64",
                        f"assert {row}.1 == {size}u64",
                    ])
            tests.append("}")
    assert next(oracle, None) is None
    return "\n".join(tests)


PANIC_TEST = '''
test "rotateempty" {
    let node = AVLNode<u64> { value: 1u64, height: 1u64, left: [], right: [] }
    avl_tree__AVLNode_T__rotate<u64>(mut node, Side.Left)
}
'''


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup") and REAL_SOURCE.exists(),
                     "blood/rustup/pinned clone missing")
class AvlRotate(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="ba-avlrot-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.crate = self.tmp / "crate"
        src = self.crate / "src"
        (src / "bin").mkdir(parents=True)
        (self.crate / "Cargo.toml").write_text(
            '[package]\nname = "avlprobe"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        (src / "lib.rs").write_text("pub mod avl_tree;\npub mod treap;\n")
        shutil.copy(REAL_SOURCE, src / "avl_tree.rs")
        shutil.copy(TREAP_SOURCE, src / "treap.rs")

    def build_oracle(self):
        modules = [oracle_module(module, node, field, cases)
                   for module, node, field, _, cases in TREES]
        (self.crate / "src/bin/oracle.rs").write_text(
            "\n".join(modules) + "\nfn main() { avl_tree::run(); treap::run(); }\n"
        )
        run = subprocess.run(
            ["cargo", "run", "--quiet", "--offline", "--bin", "oracle"],
            cwd=self.crate, capture_output=True, text=True,
        )
        self.assertEqual(run.returncode, 0, run.stderr[-1500:])
        return iter(run.stdout.splitlines())

    def translate(self):
        port = self.tmp / "port"
        result = subprocess.run(
            [*CLI, str(self.crate / "Cargo.toml"), str(port), "--rustc"],
            capture_output=True, text=True, env=blood_env(),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-1200:])
        return port

    def test_rotate_matches_rust(self):
        port = self.translate()
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        for module, node, *_ in TREES:
            for method in ("rotate", "rebalance"):
                name = f"{module}::{node}::<T>::{method}"
                self.assertIsNone(items[name]["todo"], name)
        cases = blood_cases(self.build_oracle())
        count = len(AVL) + len(TREAP)
        for label, tests, picked, failed in [
            ("positive", cases, count, 0),
            ("panic", PANIC_TEST, 1, 1),
        ]:
            work = self.tmp / label
            work.mkdir()
            shutil.copy(port / "package.blood", work / "package.blood")
            (work / "port.blood").write_text((port / "port.blood").read_text() + "\n" + tests)
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", work / "native-db", "port.blood"],
                cwd=work, capture_output=True, text=True, env=blood_env(),
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode == 0, failed == 0, output[-1500:])
            self.assertIn(
                f"listed=0 picked={picked} executed={picked} passed={picked - failed} "
                f"failed={failed} skipped=0 refused=0", output, output[-1500:],
            )

    def test_branch_choice_negatives_refuse(self):
        source = REAL_SOURCE.read_text()
        broken = source.replace(
            "            Side::Right => &mut self.right,\n        }\n    }\n\n    /// Returns the height",
            "            _ => &mut self.right,\n        }\n    }\n\n    /// Returns the height",
        )
        self.assertNotEqual(broken, source)
        (self.crate / "src/avl_tree.rs").write_text(broken)
        port = self.translate()
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNotNone(
            items["avl_tree::AVLNode::<T>::rotate"]["todo"],
            "wildcard arm must refuse recognition",
        )

    def test_early_exit_in_borrow_region_refuses(self):
        # A return between the extraction and the writeback would leave the
        # owner rows empty while the caller still observes the tree.
        source = REAL_SOURCE.read_text()
        broken = source.replace(
            "if let (Side::Left, 1) | (Side::Right, -1) = (side, subtree.balance_factor()) {",
            "if subtree.height == usize::MAX { return }\n        if let (Side::Left, 1) | (Side::Right, -1) = (side, subtree.balance_factor()) {",
        )
        self.assertNotEqual(broken, source)
        (self.crate / "src/avl_tree.rs").write_text(broken)
        port = self.translate()
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNotNone(
            items["avl_tree::AVLNode::<T>::rebalance"]["todo"],
            "early exit in borrow region must refuse",
        )

    def test_selector_materialized_once(self):
        # The selector is materialized before extraction and the writeback
        # reuses that binding: mutating the selector local during the loan
        # must not redirect the restore. Structural check on generated blood.
        port = self.translate()
        text = (port / "port.blood").read_text()
        i = text.find("fn avl_tree__AVLNode_T__rebalance")
        body = text[i:i + 1800]
        sel = re.search(r"let (baBranchSel\d+) = side", body)
        self.assertIsNotNone(sel, body[:600])
        name = sel.group(1)
        self.assertIn(f"match {name} {{ .Left => std.mem.replace", body)
        tail = body[body.find("baBranchRepack"):]
        self.assertIn(f"match {name} {{ .Left =>", tail)

    def test_closure_capture_refuses(self):
        source = REAL_SOURCE.read_text()
        broken = source.replace(
            "if let (Side::Left, 1) | (Side::Right, -1) = (side, subtree.balance_factor()) {",
            "let capture = || subtree.height;\n        if capture() == usize::MAX { return }\n        if let (Side::Left, 1) | (Side::Right, -1) = (side, subtree.balance_factor()) {",
        )
        self.assertNotEqual(broken, source)
        (self.crate / "src/avl_tree.rs").write_text(broken)
        port = self.translate()
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNotNone(
            items["avl_tree::AVLNode::<T>::rebalance"]["todo"],
            "closure capture of the loan must refuse",
        )

    def test_alias_of_loan_refuses(self):
        source = REAL_SOURCE.read_text()
        broken = source.replace(
            "if let (Side::Left, 1) | (Side::Right, -1) = (side, subtree.balance_factor()) {",
            "let alias = &mut *subtree;\n        if alias.height == usize::MAX { return }\n        if let (Side::Left, 1) | (Side::Right, -1) = (side, subtree.balance_factor()) {",
        )
        self.assertNotEqual(broken, source)
        (self.crate / "src/avl_tree.rs").write_text(broken)
        port = self.translate()
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNotNone(
            items["avl_tree::AVLNode::<T>::rebalance"]["todo"],
            "secondary alias of the loan must refuse",
        )

    def test_non_erased_box_assignment_refuses(self):
        # `*self.child_mut(side) = Some(Box::new(...))` stores a real box,
        # not the erased materialized local: reboxing it again would double
        # the layer, so the translation must refuse rather than miscompile.
        source = REAL_SOURCE.read_text()
        broken = source.replace(
            "*self.child_mut(side) = Some(subtree);",
            "let reboxed = Box::new(*subtree);\n        *self.child_mut(side) = Some(reboxed);",
        )
        self.assertNotEqual(broken, source)
        (self.crate / "src/avl_tree.rs").write_text(broken)
        port = self.translate()
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNotNone(
            items["avl_tree::AVLNode::<T>::rotate"]["todo"],
            "non-erased box assignment must refuse",
        )


if __name__ == "__main__":
    unittest.main()
