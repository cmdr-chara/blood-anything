"""Regression proofs that vec::Drain is never treated as inert deallocation:
its drop moves the unyielded tail back into the source vector, observable
even for trivially droppable elements. Cargo is the semantic oracle at test
time; the translation side asserts the sound refusal of drain-backed fused
consumption next to the admitted into_iter chain. Embedded sources,
TemporaryDirectory, no skips.
"""
import json
import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent


def toolchain():
    text = (REPO / "skills" / "blood-anything" / "rustc" / "rust-toolchain.toml").read_text()
    match = re.search(r'channel\s*=\s*"([^"]+)"', text)
    return match.group(1) if match else "nightly-2026-10-01"


ORACLE = r"""
fn main() {
    // Even for u8 — no drop glue anywhere — a partially consumed Drain
    // moves the unyielded tail back into the source vector when dropped.
    let mut v = vec![1u8, 2, 3, 4];
    {
        let mut d = v.drain(1..3);
        assert_eq!(d.next(), Some(2));
    }
    assert_eq!(v, vec![1u8, 4]);
    // vec::IntoIter instead owns the vector wholly: dropping it partially
    // consumed cannot interact with any other value.
    let w = vec![1u8, 2, 3, 4];
    {
        let mut it = w.into_iter();
        assert_eq!(it.next(), Some(1));
    }
    println!("drain-oracle ok");
}
"""

LIB = r"""
pub fn max_by_into_iter(v: Vec<u64>) -> Option<u64> {
    v.into_iter().enumerate().max_by(|x, y| x.1.cmp(&y.1)).map(|x| x.1)
}

pub fn max_by_drain(v: &mut Vec<u64>) -> Option<u64> {
    v.drain(..).enumerate().max_by(|x, y| x.1.cmp(&y.1)).map(|x| x.1)
}
"""


class TestDrainObservableDrop(unittest.TestCase):
    def test_tail_restoration_oracle(self):
        cargo = shutil.which("cargo")
        self.assertIsNotNone(cargo)
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname = "drainoracle"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (root / "src" / "main.rs").write_text(ORACLE)
            result = subprocess.run(
                ["rustup", "run", toolchain(), cargo, "run", "--release"],
                cwd=root, capture_output=True, text=True, timeout=600,
                env=dict(__import__("os").environ),
            )
            self.assertEqual(result.returncode, 0, result.stderr[-2000:])
            self.assertIn("drain-oracle ok", result.stdout)

    def test_translation_refuses_drain_fusion(self):
        cargo = shutil.which("cargo")
        self.assertIsNotNone(cargo)
        ba = REPO / "skills" / "blood-anything" / "scripts" / "ba.py"
        self.assertTrue(ba.is_file())
        python = shutil.which("python3")
        self.assertIsNotNone(python)
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            probe = root / "probe"
            (probe / "src").mkdir(parents=True)
            (probe / "Cargo.toml").write_text(
                '[package]\nname = "probe"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (probe / "src" / "lib.rs").write_text(LIB)
            check = subprocess.run(
                ["rustup", "run", toolchain(), cargo, "check"],
                cwd=probe, capture_output=True, text=True, timeout=600,
                env=dict(__import__("os").environ),
            )
            self.assertEqual(check.returncode, 0, check.stderr[-2000:])
            target = root / "out"
            translation = subprocess.run(
                [python, str(ba), "translate", "--rustc", str(probe / "Cargo.toml"), str(target)],
                cwd=REPO, capture_output=True, text=True, timeout=600,
                env=dict(__import__("os").environ),
            )
            data = json.loads((target / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in data["functions"]}
            # The owning iterator chain fuses; the drain chain must refuse
            # because drop-fusing it would skip the tail restoration effect.
            self.assertIsNone(todos.get("max_by_into_iter"), todos)
            self.assertIsNotNone(todos.get("max_by_drain"), todos)


if __name__ == "__main__":
    unittest.main()
