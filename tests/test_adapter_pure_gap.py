"""Deferred adapter construction across effect-free statement gaps.

A `let m = it.map(f)` iterator adapter is lowered at its consuming use.
The substitution was originally restricted to a use in the immediately
following statement. Since adapter construction only moves its inputs,
the substitution may cross intervening statements that never mention
the binding and are themselves effect-free — provided the adapter
inputs are pure and the binding is consumed exactly once in the whole
block. Effectful gaps, multi-use bindings, and impure inputs must
remain refused.
"""

import json
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]

GENERIC = r"""
pub fn order_b<I, F>(it: I, f: F) -> u32
where
    I: Iterator<Item = u32>,
    F: FnMut(u32) -> u32,
{
    let m = it.map(f);
    let mut total = 0u32;
    for x in m {
        total += x;
    }
    total
}
"""

EFFECTFUL = r"""
fn compute() -> u32 { 1 }
pub fn effectful_gap<I, F>(it: I, f: F) -> u32
where
    I: Iterator<Item = u32>,
    F: FnMut(u32) -> u32,
{
    let m = it.map(f);
    let mut total = 0u32;
    total = total + compute();
    for x in m {
        total += x;
    }
    total
}
"""

MULTI_USE = r"""
pub fn use_in_gap<I, F>(it: I, f: F) -> u32
where
    I: Iterator<Item = u32>,
    F: FnMut(u32) -> u32,
{
    let m = it.map(f);
    let mut total = 0u32;
    let probe = &m;
    let _ = probe;
    for x in m {
        total += x;
    }
    total
}
"""


def translate(source):
    with tempfile.TemporaryDirectory() as tmp:
        src = Path(tmp) / "input.rs"
        src.write_text(source)
        target = Path(tmp) / "out"
        subprocess.run(
            CLI + [src, target], cwd=ROOT, capture_output=True, timeout=300
        )
        data = json.loads((target / "translation.json").read_text())
        return {f["rust"]: f["todo"] for f in data["functions"]}


class AdapterPureGapTest(unittest.TestCase):
    def test_pure_gap_translates(self):
        todos = translate(GENERIC)
        self.assertIsNone(todos.get("order_b"))

    def test_effectful_gap_refused(self):
        todos = translate(EFFECTFUL)
        self.assertEqual(todos.get("effectful_gap"), "iterator terminal map")

    def test_multi_use_refused(self):
        todos = translate(MULTI_USE)
        self.assertEqual(todos.get("use_in_gap"), "iterator terminal map")


if __name__ == "__main__":
    unittest.main()
