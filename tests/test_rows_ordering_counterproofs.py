"""Structural writeback ordering counterproofs: shapes that mutate tree
state before a trap-reachable point must be refused at the rows boundary,
while the real modules — provably free of post-mutation traps — stay."""
import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REAL = pathlib.Path(
    os.environ.get("BA_ALGORITHMS_CHECKOUT", "clones/Rust")
) / "src/data_structures/avl_tree.rs"


@unittest.skipUnless(
    shutil.which("cargo") and REAL.exists(), "cargo and TheAlgorithms checkout required"
)
class RowsOrderingCounterproofs(unittest.TestCase):
    def probe(self, patch, needle):
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        crate = tmp / "c"
        (crate / "src").mkdir(parents=True)
        (crate / "src/avl_tree.rs").write_text(patch(REAL.read_text()))
        (crate / "src/lib.rs").write_text("pub mod avl_tree;\n")
        (crate / "Cargo.toml").write_text(
            '[package]\nname = "c"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        out = tmp / "out"
        subprocess.run(
            ["python3", "ba.py", "translate", str(crate / "Cargo.toml"), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True,
        )
        rep = json.loads((out / "translation.json").read_text())
        hit = [f for f in rep["functions"] if f["name"].endswith("AVLTree_T__insert")]
        self.assertTrue(hit, "public insert must be listed")
        return hit[0].get("todo")

    def test_panic_after_rebalance_writes_rejected(self):
        # rebalance commits node writes in memory; a panic afterwards in the
        # same frame leaves Rust with visible mutations the copy writeback
        # would discard — the boundary must refuse.
        def patch(text):
            marker = "            node.rebalance();\n"
            assert marker in text
            return text.replace(marker, marker + '            panic!("post mutation");\n', 1)
        todo = self.probe(patch, None)
        self.assertIsNotNone(todo)
        self.assertIn("mutation before trap", todo)

    def test_caller_panic_after_child_writes_rejected(self):
        # the recursive child can commit writes; a panic in the caller after
        # the child returns traps with mutations already visible in Rust.
        def patch(text):
            marker = "        if inserted {\n            node.rebalance();\n        }"
            assert marker in text
            return text.replace(
                marker, marker + '\n        if inserted {\n            panic!("caller after child");\n        }', 1
            )
        todo = self.probe(patch, None)
        self.assertIsNotNone(todo)
        self.assertIn("mutation before trap", todo)

    def test_write_then_assert_same_block_rejected(self):
        # statements precede the terminator in one block: a user assertion
        # after a node write is a trap reachable after the mutation.
        def patch(text):
            marker = "            node.rebalance();\n"
            assert marker in text
            return text.replace(
                marker,
                marker + "            node.height = node.height + 1;\n            assert!(node.height > 0);\n",
                1,
            )
        todo = self.probe(patch, None)
        self.assertIsNotNone(todo)
        self.assertIn("mutation before trap", todo)

    def test_real_module_accepted(self):
        todo = self.probe(lambda t: t, None)
        self.assertIsNone(todo, "the real module has no post-mutation trap")


if __name__ == "__main__":
    unittest.main()
