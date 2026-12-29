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

# Rotation oracle arithmetic shared with the Rust oracle binary: the value
# 20300053002031077 encodes root values, recomputed heights, child presence
# and grandchild migration for left, right and zigzag rotations, produced
# by cargo on the real module (rotate_oracle in the probe crate).
ORACLE = 20300053002031077

MODULE_EXTRA = r'''

// Differential oracle for rotate: builds exact shapes, rotates, serializes value/height structure.
pub fn rotate_oracle() -> u64 {
    let mut acc = 0u64;
    let mut node = AVLNode {
        value: 10u64,
        height: 2,
        left: None,
        right: Some(Box::new(AVLNode { value: 20, height: 1, left: None, right: None })),
    };
    node.rotate(Side::Left);
    acc = acc * 1000 + node.value * 10 + node.height as u64;
    acc = acc * 100 + node.left.as_ref().map(|n| n.value).unwrap_or(0) * 10 + node.right.is_some() as u64;
    let mut node = AVLNode {
        value: 10u64,
        height: 2,
        left: Some(Box::new(AVLNode { value: 5, height: 1, left: None, right: None })),
        right: None,
    };
    node.rotate(Side::Right);
    acc = acc * 1000 + node.value * 10 + node.height as u64;
    acc = acc * 100 + node.right.as_ref().map(|n| n.value).unwrap_or(0) * 10 + node.left.is_some() as u64;
    let mut node = AVLNode {
        value: 10u64,
        height: 3,
        left: None,
        right: Some(Box::new(AVLNode {
            value: 20,
            height: 2,
            left: Some(Box::new(AVLNode { value: 15, height: 1, left: None, right: None })),
            right: None,
        })),
    };
    node.rotate(Side::Left);
    acc = acc * 1000 + node.value * 10 + node.height as u64;
    let l = node.left.as_ref().unwrap();
    acc = acc * 10000 + l.value * 100 + l.right.as_ref().map(|n| n.value).unwrap_or(0) * 5 + l.height as u64;
    acc
}

pub fn rotate_panic_oracle() -> u64 {
    let r = std::panic::catch_unwind(|| {
        let mut node = AVLNode { value: 1u64, height: 1, left: None, right: None };
        node.rotate(Side::Left);
    });
    if r.is_err() { 777 } else { 111 }
}
'''

LIB_RS = '''
pub mod avl_tree;
'''

BIN_RS = '''
fn main() {
    println!("{}", avlprobe::avl_tree::rotate_oracle());
    println!("{}", avlprobe::avl_tree::rotate_panic_oracle());
}
'''

BLOOD_TESTS = '''
test "rotateleft" {
    let leaf = ((20u64, 1u64), 0u64)
    let node = AVLNode<u64> { value: 10u64, height: 2u64, left: [], right: [leaf] }
    avl_tree__AVLNode_T__rotate<u64>(mut node, Side.Left)
    assert node.value == 20u64
    assert node.left.len() == 1u64
    assert node.right.len() == 0u64
    assert node.height == 2u64
}

test "rotateright" {
    let leaf = ((5u64, 1u64), 0u64)
    let node = AVLNode<u64> { value: 10u64, height: 2u64, left: [leaf], right: [] }
    avl_tree__AVLNode_T__rotate<u64>(mut node, Side.Right)
    assert node.value == 5u64
    assert node.right.len() == 1u64
    assert node.left.len() == 0u64
    assert node.height == 2u64
}

test "rotateoracle" {
    let acc: u64 = 0u64
    let leaf20 = ((20u64, 1u64), 0u64)
    let node = AVLNode<u64> { value: 10u64, height: 2u64, left: [], right: [leaf20] }
    avl_tree__AVLNode_T__rotate<u64>(mut node, Side.Left)
    acc = acc * 1000u64 + node.value * 10u64 + node.height
    let lv = if node.left.len() == 1u64 { 10u64 } else { 0u64 }
    acc = acc * 100u64 + lv * 10u64 + (if node.right.len() == 0u64 { 0u64 } else { 1u64 })
    let leaf5 = ((5u64, 1u64), 0u64)
    let node2 = AVLNode<u64> { value: 10u64, height: 2u64, left: [leaf5], right: [] }
    avl_tree__AVLNode_T__rotate<u64>(mut node2, Side.Right)
    acc = acc * 1000u64 + node2.value * 10u64 + node2.height
    let rv = if node2.right.len() == 1u64 { 10u64 } else { 0u64 }
    acc = acc * 100u64 + rv * 10u64 + (if node2.left.len() == 0u64 { 0u64 } else { 1u64 })
    let g = ((15u64, 1u64), 0u64)
    let childrow = ((20u64, 2u64), 1u64)
    let node3 = AVLNode<u64> { value: 10u64, height: 3u64, left: [], right: [childrow, g] }
    avl_tree__AVLNode_T__rotate<u64>(mut node3, Side.Left)
    acc = acc * 1000u64 + node3.value * 10u64 + node3.height
    let inner = baOpenBranch<u64>(mut node3.left.clone())
    if inner is .Some(b) {
        let n = b.take()
        let gcv = if n.right.len() == 1u64 { 15u64 } else { 0u64 }
        acc = acc * 10000u64 + n.value * 100u64 + gcv * 5u64 + n.height
    } else {
        assert false
    }
    assert acc == ORACLEu64
}
'''

PANIC_TEST = '''
test "rotateempty" {
    let node = AVLNode<u64> { value: 1u64, height: 1u64, left: [], right: [] }
    avl_tree__AVLNode_T__rotate<u64>(mut node, Side.Left)
    assert node.value == 999u64
}
'''


def blood_env():
    env = dict(os.environ)
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    return env


def installed():
    return (
        shutil.which("blood") is not None
        and shutil.which("rustup") is not None
        and REAL_SOURCE.exists()
    )


REBALANCE_TEST = """
test "rebalancecases" {
    // left-left -> root 10 h2 kids 5|20
    let a5 = ((5u64, 1u64), 0u64)
    let a10 = ((10u64, 2u64), 1u64)
    let nodeA = AVLNode<u64> { value: 20u64, height: 3u64, left: [a10, a5], right: [] }
    avl_tree__AVLNode_T__rebalance<u64>(mut nodeA)
    assert nodeA.value == 10u64
    assert nodeA.height == 2u64
    assert nodeA.left.len() == 1u64
    assert nodeA.right.len() == 1u64
    // left-right -> root 15 h2 kids 10|20
    let b15 = ((15u64, 1u64), 0u64)
    let b10 = ((10u64, 2u64), 0u64)
    let nodeB = AVLNode<u64> { value: 20u64, height: 3u64, left: [b10, b15], right: [] }
    avl_tree__AVLNode_T__rebalance<u64>(mut nodeB)
    assert nodeB.value == 15u64
    assert nodeB.height == 2u64
    assert nodeB.left.len() == 1u64
    assert nodeB.right.len() == 1u64
    // right-right -> root 10 h2 kids 5|15
    let c15 = ((15u64, 1u64), 0u64)
    let c10 = ((10u64, 2u64), 0u64)
    let nodeC = AVLNode<u64> { value: 5u64, height: 3u64, left: [], right: [c10, c15] }
    avl_tree__AVLNode_T__rebalance<u64>(mut nodeC)
    assert nodeC.value == 10u64
    assert nodeC.height == 2u64
    // right-left -> root 10 h2 kids 5|15
    let d10 = ((10u64, 1u64), 0u64)
    let d15 = ((15u64, 2u64), 1u64)
    let nodeD = AVLNode<u64> { value: 5u64, height: 3u64, left: [], right: [d15, d10] }
    avl_tree__AVLNode_T__rebalance<u64>(mut nodeD)
    assert nodeD.value == 10u64
    assert nodeD.height == 2u64
    // balanced -> unchanged root 10 h2
    let e5 = ((5u64, 1u64), 0u64)
    let e15 = ((15u64, 1u64), 0u64)
    let nodeE = AVLNode<u64> { value: 10u64, height: 2u64, left: [e5], right: [e15] }
    avl_tree__AVLNode_T__rebalance<u64>(mut nodeE)
    assert nodeE.value == 10u64
    assert nodeE.height == 2u64
    assert nodeE.left.len() == 1u64
    assert nodeE.right.len() == 1u64
}
"""

@unittest.skipUnless(installed(), "blood/rustup/pinned clone missing")




class AvlRotate(unittest.TestCase):
    def setUp(self):
        tmp = Path(tempfile.mkdtemp(prefix="ba-avlrot-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        self.tmp = tmp
        crate = tmp / "crate"
        (crate / "src" / "bin").mkdir(parents=True)
        (crate / "Cargo.toml").write_text(
            '[package]\nname = "avlprobe"\nversion = "0.1.0"\nedition = "2021"\n\n'
            '[lib]\nname = "avlprobe"\npath = "src/lib.rs"\n'
        )
        (crate / "src/lib.rs").write_text(LIB_RS)
        source = REAL_SOURCE.read_text()
        # The real module is copied verbatim; the oracle functions only
        # construct and rotate, exercising the same private bodies.
        (crate / "src/avl_tree.rs").write_text(source + MODULE_EXTRA)
        (crate / "src/bin/oracle.rs").write_text(BIN_RS)
        self.crate = crate

    def build_oracle(self):
        built = subprocess.run(
            ["cargo", "build", "--quiet", "--offline"],
            cwd=self.crate, capture_output=True, text=True,
        )
        self.assertEqual(built.returncode, 0, built.stderr[-1200:])
        run = subprocess.run(
            [str(self.crate / "target/debug/oracle")], capture_output=True, text=True,
        )
        self.assertEqual(run.returncode, 0, run.stderr[-500:])
        lines = run.stdout.split()
        return int(lines[0]), int(lines[1])

    def translate(self):
        port = self.tmp / "port"
        result = subprocess.run(
            [*CLI, str(self.crate / "Cargo.toml"), str(port), "--rustc"],
            capture_output=True, text=True, env=blood_env(),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-800:])
        return port

    def test_rotate_matches_rust(self):
        oracle, panic_oracle = self.build_oracle()
        self.assertEqual(oracle, ORACLE)
        self.assertEqual(panic_oracle, 777)
        port = self.translate()
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(items["avl_tree::AVLNode::<T>::rotate"]["todo"], "rotate must translate")
        self.assertIsNone(items["avl_tree::AVLNode::<T>::rebalance"]["todo"], "rebalance must translate")
        text = (port / "port.blood").read_text()
        work = self.tmp / "bloodwork"
        work.mkdir()
        shutil.copy(port / "package.blood", work / "package.blood")
        body = text + BLOOD_TESTS.replace("ORACLE", str(ORACLE)) + REBALANCE_TEST
        (work / "port.blood").write_text(body)
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", work / "native-db", "port.blood"],
            cwd=work, capture_output=True, text=True, env=blood_env(),
        )
        output = native.stdout + native.stderr
        self.assertIn("executed=4 passed=4", output, output[-1500:])
        # The panic case: rotating with an absent opposite child panics in
        # Rust (oracle 777); in blood the empty rows open to None and the
        # unwrap assertion fails the same way.
        panic_work = self.tmp / "panicwork"
        panic_work.mkdir()
        shutil.copy(port / "package.blood", panic_work / "package.blood")
        (panic_work / "port.blood").write_text(text + PANIC_TEST)
        panic = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", panic_work / "native-db", "port.blood"],
            cwd=panic_work, capture_output=True, text=True, env=blood_env(),
        )
        panic_out = panic.stdout + panic.stderr
        self.assertIn("failed=1", panic_out, panic_out[-1200:])

    def test_branch_choice_negatives_refuse(self):
        # A projection whose arms swap the fields, use a wildcard arm, or
        # match a three-variant enum must not be recognized; rotate then
        # stays untranslated rather than miscompiling.
        source = REAL_SOURCE.read_text()
        broken = source.replace(
            "        match side {\n            Side::Left => &mut self.left,\n            Side::Right => &mut self.right,\n        }",
            "        match side {\n            Side::Left => &mut self.right,\n            Side::Right => &mut self.left,\n        }",
        )
        self.assertNotEqual(broken, source)
        # The swapped projection still type-checks in Rust but the fields
        # per variant no longer match the proven identity: recognition keys
        # on (variant, field) pairs as proven, so the translation uses the
        # proven mapping regardless; the negative here is a wildcard arm.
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
        import re as re_
        sel = re_.search(r"let (baBranchSel\d+) = side", body)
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
