"""Differential verification of treap rotations through branch projections."""
import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REAL_SOURCE = pathlib.Path(
    os.environ.get("BA_ALGORITHMS_CHECKOUT", "clones/Rust")
) / "src/data_structures/treap.rs"

ORACLE = "r20p9l1r0|10|0;r5p9l0r1|0|10;r10p5l1r0|5|0;r20p9l1r0|10|0;in10|15"

BLOOD_TEST = """
test "treaprotate" {
    // rotate left: root 20 p9, left kid 10
    let a20 = ((20u64, 9u64), 0u64)
    let nodeA = TreapNode<u64> { value: 10u64, priority: 5u64, left: [], right: [a20] }
    treap__TreapNode_T__rotate<u64>(mut nodeA, Side.Left)
    assert nodeA.value == 20u64
    assert nodeA.priority == 9u64
    assert nodeA.left.len() == 1u64
    assert nodeA.right.len() == 0u64
    // rotate right: root 5 p9
    let b5 = ((5u64, 9u64), 0u64)
    let nodeB = TreapNode<u64> { value: 10u64, priority: 5u64, left: [b5], right: [] }
    treap__TreapNode_T__rotate<u64>(mut nodeB, Side.Right)
    assert nodeB.value == 5u64
    assert nodeB.priority == 9u64
    assert nodeB.right.len() == 1u64
    // guard: rotate left without right child -> unchanged
    let c5 = ((5u64, 9u64), 0u64)
    let nodeC = TreapNode<u64> { value: 10u64, priority: 5u64, left: [c5], right: [] }
    treap__TreapNode_T__rotate<u64>(mut nodeC, Side.Left)
    assert nodeC.value == 10u64
    assert nodeC.priority == 5u64
    assert nodeC.left.len() == 1u64
    // zigzag: root 20, left kid 10, 10 right child 15 migrated
    let d15 = ((15u64, 7u64), 0u64)
    let d20 = ((20u64, 9u64), 1u64)
    let nodeD = TreapNode<u64> { value: 10u64, priority: 5u64, left: [], right: [d20, d15] }
    treap__TreapNode_T__rotate<u64>(mut nodeD, Side.Left)
    assert nodeD.value == 20u64
    let inner = baOpenBranch<u64>(mut nodeD.left.clone())
    if inner is .Some(bx) {
        let n = bx.take()
        assert n.value == 10u64
        assert n.right.len() == 1u64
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
class TreapRotate(unittest.TestCase):
    def setUp(self):
        self.tmp = pathlib.Path(tempfile.mkdtemp())
        self.crate = self.tmp / "treaprobe"
        (self.crate / "src/bin").mkdir(parents=True)
        shutil.copy(REAL_SOURCE, self.crate / "src/treap.rs")
        (self.crate / "src/lib.rs").write_text("pub mod treap;\n")
        (self.crate / "Cargo.toml").write_text(
            '[package]\nname = "treaprobe"\nversion = "0.1.0"\nedition = "2021"\n'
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

    def test_treap_rotate_matches_rust(self):
        port = self.translate()
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(items["treap::TreapNode::<T>::rotate"]["todo"], "rotate must translate")
        self.assertIsNone(items["treap::TreapNode::<T>::rebalance"]["todo"], "rebalance must translate")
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
        self.assertIn("executed=1 passed=1", output, output[-1200:])


if __name__ == "__main__":
    unittest.main()
