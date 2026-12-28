"""In-place clone relaxation for shared-reference pattern bindings.

A match-ergonomics binding whose type is a shared reference into data
that may carry interior mutability is normally refused, because the
Blood encoding copies the payload at the match head while Rust reads
through the reference. When the arm uses the binding exactly once, in
place, as the receiver of a clone — and contains no other call,
assignment, mutable borrow, or closure that could mutate the shared
interior or carry the reference away — the copy and the reference
observe the same state, so the binding is sound. Escapes, indirect
uses, and mutations before the copy must still be refused.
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
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
).group(1)

CELLISH = r"""
use std::cell::Cell;

#[derive(Clone)]
pub struct Cellish { pub v: Cell<u32> }
pub enum Wrap { One { field0: Cellish }, Other }
pub enum Wrap2 { Pair { a: Cellish, b: Cellish }, None2 }

pub fn takes_ref(x: &Cellish) -> u32 { x.v.get() }
"""

POSITIVE = CELLISH + r"""
pub fn immediate(w: &Wrap) -> Wrap {
    match w {
        Wrap::One { field0: x } => Wrap::One { field0: x.clone() },
        Wrap::Other => Wrap::Other,
    }
}
"""

NEGATIVE_ESCAPE = CELLISH + r"""
pub fn escape_fn(w: &Wrap) -> u32 {
    match w {
        Wrap::One { field0: x } => { takes_ref(x); 1 }
        Wrap::Other => 0,
    }
}
"""

NEGATIVE_MUTATION = CELLISH + r"""
pub fn mutate_then_clone(w: &Wrap2) -> Wrap2 {
    match w {
        Wrap2::Pair { a, b } => { a.v.set(9); Wrap2::Pair { a: a.clone(), b: b.clone() } }
        Wrap2::None2 => Wrap2::None2,
    }
}
"""

NEGATIVE_CLOSURE = CELLISH + r"""
pub fn closure_capture(w: &Wrap) -> u32 {
    match w {
        Wrap::One { field0: x } => { let f = || { x.clone() }; f(); 2 }
        Wrap::Other => 0,
    }
}
"""

NEGATIVE_STORE = CELLISH + r"""
pub fn store_direct(w: &Wrap) -> u32 {
    match w {
        Wrap::One { field0: x } => { let _hold: &Cellish = x; 3 }
        Wrap::Other => 0,
    }
}
"""


def translate(source):
    with tempfile.TemporaryDirectory() as tmp:
        src = Path(tmp) / "input.rs"
        src.write_text(source)
        target = Path(tmp) / "out"
        subprocess.run(
            CLI + [src, target],
            cwd=ROOT,
            capture_output=True,
            timeout=300,
        )
        data = json.loads((target / "translation.json").read_text())
        return {f["rust"]: f["todo"] for f in data["functions"]}


class ClonePatternAliasTest(unittest.TestCase):
    def test_immediate_clone_translates(self):
        todos = translate(POSITIVE)
        self.assertNotEqual(
            todos.get("immediate"), "mutable pattern alias",
            "in-place clone use must pass the alias gate",
        )

    def test_reference_argument_escape_refused(self):
        todos = translate(NEGATIVE_ESCAPE)
        self.assertEqual(todos.get("escape_fn"), "mutable pattern alias")

    def test_mutation_before_clone_refused(self):
        todos = translate(NEGATIVE_MUTATION)
        self.assertEqual(todos.get("mutate_then_clone"), "mutable pattern alias")

    def test_closure_capture_refused(self):
        todos = translate(NEGATIVE_CLOSURE)
        self.assertEqual(todos.get("closure_capture"), "mutable pattern alias")

    def test_reference_store_refused(self):
        todos = translate(NEGATIVE_STORE)
        self.assertEqual(todos.get("store_direct"), "mutable pattern alias")


if __name__ == "__main__":
    unittest.main()
