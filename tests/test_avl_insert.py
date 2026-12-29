"""Differential verification of AVL insertion through rows-parameter recursion."""
import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REAL_SOURCE = pathlib.Path(
    os.environ.get("BA_ALGORITHMS_CHECKOUT", "clones/Rust")
) / "src/data_structures/avl_tree.rs"

BLOOD_TEST = """
test "insertshapes" {
    // ascending inserts force left rotations: rust truth root 4 h3, kids 2|6, grandchild 3
    let treeA = avl_tree__AVLTree_T__new<u32>()
    avl_tree__AVLTree_T__insert<u32>(mut treeA, move 1u32)
    avl_tree__AVLTree_T__insert<u32>(mut treeA, move 2u32)
    avl_tree__AVLTree_T__insert<u32>(mut treeA, move 3u32)
    avl_tree__AVLTree_T__insert<u32>(mut treeA, move 4u32)
    avl_tree__AVLTree_T__insert<u32>(mut treeA, move 5u32)
    avl_tree__AVLTree_T__insert<u32>(mut treeA, move 6u32)
    avl_tree__AVLTree_T__insert<u32>(mut treeA, move 7u32)
    let optA = baOpenBranch<u32>(mut baPackBranch<u32>(move treeA.root.clone()))
    if optA is .Some(bx) {
        let n = bx.take()
        assert n.value == 4u32
        assert n.height == 3u64
        assert n.left.len() == 3u64
        assert n.right.len() == 3u64
    } else {
        assert false
    }
    // duplicates: reinsertion returns false, new returns true
    let treeD = avl_tree__AVLTree_T__new<u32>()
    avl_tree__AVLTree_T__insert<u32>(mut treeD, move 5u32)
    avl_tree__AVLTree_T__insert<u32>(mut treeD, move 3u32)
    avl_tree__AVLTree_T__insert<u32>(mut treeD, move 7u32)
    let r1 = avl_tree__AVLTree_T__insert<u32>(mut treeD, move 5u32)
    let r2 = avl_tree__AVLTree_T__insert<u32>(mut treeD, move 3u32)
    let r3 = avl_tree__AVLTree_T__insert<u32>(mut treeD, move 9u32)
    assert r1 == false
    assert r2 == false
    assert r3 == true
    assert treeD.length == 4u64
    // descending: rust truth root 6 h3
    let treeB = avl_tree__AVLTree_T__new<u32>()
    avl_tree__AVLTree_T__insert<u32>(mut treeB, move 9u32)
    avl_tree__AVLTree_T__insert<u32>(mut treeB, move 8u32)
    avl_tree__AVLTree_T__insert<u32>(mut treeB, move 7u32)
    avl_tree__AVLTree_T__insert<u32>(mut treeB, move 6u32)
    avl_tree__AVLTree_T__insert<u32>(mut treeB, move 5u32)
    avl_tree__AVLTree_T__insert<u32>(mut treeB, move 4u32)
    avl_tree__AVLTree_T__insert<u32>(mut treeB, move 3u32)
    let optB = baOpenBranch<u32>(mut baPackBranch<u32>(move treeB.root.clone()))
    if optB is .Some(bx2) {
        let n2 = bx2.take()
        assert n2.value == 6u32
        assert n2.height == 3u64
    } else {
        assert false
    }
    // empty tree single insert: root is the leaf, height 1
    let treeE = avl_tree__AVLTree_T__new<u32>()
    let first = avl_tree__AVLTree_T__insert<u32>(mut treeE, move 42u32)
    assert first == true
    let optE = baOpenBranch<u32>(mut baPackBranch<u32>(move treeE.root.clone()))
    if optE is .Some(bx3) {
        let n3 = bx3.take()
        assert n3.value == 42u32
        assert n3.height == 1u64
    } else {
        assert false
    }
}
"""


def blood_env():
    env = os.environ.copy()
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    return env


@unittest.skipUnless(
    shutil.which("blood") and REAL_SOURCE.exists(), "blood/pinned clone missing"
)
class AvlInsert(unittest.TestCase):
    def setUp(self):
        self.tmp = pathlib.Path(tempfile.mkdtemp())
        self.crate = self.tmp / "avlins"
        (self.crate / "src").mkdir(parents=True)
        shutil.copy(REAL_SOURCE, self.crate / "src/avl_tree.rs")
        (self.crate / "src/lib.rs").write_text("pub mod avl_tree;\n")
        (self.crate / "Cargo.toml").write_text(
            '[package]\nname = "avlins"\nversion = "0.1.0"\nedition = "2021"\n'
        )

    def translate(self):
        out = self.tmp / "out"
        shutil.rmtree(out, ignore_errors=True)
        result = subprocess.run(
            ["python3", "ba.py", "translate", str(self.crate / "Cargo.toml"), str(out), "--rustc"],
            cwd=pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts",
            capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-600:])
        return out

    def test_insert_matches_rust(self):
        port = self.translate()
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(items["avl_tree::insert"]["todo"], "insert helper must translate")
        text = (port / "port.blood").read_text()
        work = self.tmp / "bloodwork"
        work.mkdir()
        shutil.copy(port / "package.blood", work / "package.blood")
        (work / "port.blood").write_text(text + BLOOD_TEST)
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", work / "native-db", "port.blood"],
            cwd=work, capture_output=True, text=True, env=blood_env(),
        )
        output = native.stdout + native.stderr
        self.assertIn("executed=1 passed=1", output, output[-1400:])

    def test_shared_reference_is_not_rows(self):
        # A shared borrow of the same Option<Box<Node>> shape must never be
        # represented as packed rows: rows require the exact mutable borrow.
        with open(self.crate / "src/avl_tree.rs", "a") as extra:
            extra.write(
                "\npub fn peek_shared(tree: &Option<Box<AVLNode<u32>>>) -> bool {\n"
                "    tree.is_some()\n"
                "}\n"
            )
        port = self.translate()
        text = (port / "port.blood").read_text()
        for line in text.splitlines():
            if "peek_shared" in line and line.startswith(("fn ", "pub fn ")):
                self.assertNotIn(
                    "Vec<((u32, u64), u64)>",
                    line,
                    "shared reference parameter must not become packed rows",
                )
                break
        else:
            self.fail("peek_shared signature not found")


if __name__ == "__main__":
    unittest.main()
