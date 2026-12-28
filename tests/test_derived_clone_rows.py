"""Derived Clone witness rows: rustc-proven fieldwise dispatch.

A derived Clone impl lowers to a witness row whose clone_op clones each
field in declaration order: clone-inert data uses Blood's structural clone,
a field with a local handwritten Clone dispatches to that implementor's row
so user behavior is preserved, and shapes the row cannot prove (references,
containers over custom-Clone elements) are refused rather than approximated.
"""
import subprocess
import tempfile
import unittest
from pathlib import Path

CLI = [
    "/usr/bin/python3",
    Path(__file__).parent.parent / "skills/blood-anything/scripts/ba.py",
    "translate",
    "--rustc",
]

LIB = """
#[derive(Clone)]
pub struct Bag {
    pub items: Vec<u64>,
}

pub struct Custom {
    pub value: u64,
}
impl Clone for Custom {
    fn clone(&self) -> Custom {
        // Observable non-structural behavior: a structural copy would
        // preserve value exactly, this impl adds one.
        Custom { value: self.value + 1 }
    }
}

#[derive(Clone)]
pub struct Nested {
    pub custom: Custom,
    pub plain: u64,
}

#[derive(Clone)]
pub enum Choice {
    Empty,
    Single { item: u64 },
    Double { left: u64, right: u64 },
}

pub fn clone_bag(x: u32) -> u32 {
    let bag = Bag { items: vec![x as u64 % 97, 2] };
    let mut target = Bag { items: vec![0] };
    target.clone_from(&bag);
    (target.items[0] % 50) as u32
}

pub fn clone_nested(x: u32) -> u32 {
    let nested = Nested { custom: Custom { value: x as u64 % 40 }, plain: 3 };
    let mut target = Nested { custom: Custom { value: 0 }, plain: 0 };
    target.clone_from(&nested);
    (target.custom.value % 50) as u32
}

pub fn clone_choice(x: u32) -> u32 {
    let choice = if x % 2 == 0 {
        Choice::Double { left: x as u64 % 30, right: 7 }
    } else {
        Choice::Single { item: x as u64 % 30 }
    };
    let copied = choice.clone();
    match copied {
        Choice::Empty => 0,
        Choice::Single { item } => (item % 20) as u32,
        Choice::Double { left, right } => ((left + right) % 20) as u32,
    }
}
"""

REFUSED = """
pub struct Custom {
    pub value: u64,
}
impl Clone for Custom {
    fn clone(&self) -> Custom {
        Custom { value: self.value + 1 }
    }
}

// Vec<Custom> cloning must dispatch the custom element impl elementwise;
// a structural row cannot represent it, so a derived type containing one
// must be refused rather than approximated with a structural copy.
#[derive(Clone)]
pub struct Holder {
    pub items: Vec<Custom>,
}

pub fn use_holder(x: u32) -> u32 {
    let holder = Holder { items: vec![Custom { value: x as u64 % 40 }] };
    let mut target = Holder { items: vec![] };
    target.clone_from(&holder);
    (target.items[0].value % 50) as u32
}
"""


def translate(temporary, source):
    crate = Path(temporary) / "crate"
    (crate / "src").mkdir(parents=True)
    (crate / "Cargo.toml").write_text(
        '[package]\nname = "clonetest"\nversion = "0.1.0"\nedition = "2021"\n'
    )
    (crate / "src/lib.rs").write_text(source)
    port = Path(temporary) / "port"
    subprocess.run(
        [*CLI, crate / "Cargo.toml", port],
        capture_output=True, text=True, check=True,
    )
    return port


class DerivedCloneRows(unittest.TestCase):
    def test_rows_dispatch_per_field(self):
        with tempfile.TemporaryDirectory() as temporary:
            port = translate(temporary, LIB)
            blood = (port / "port.blood").read_text()
            # Inert fields clone structurally; the custom field dispatches
            # to its own row so the +1 behavior is preserved.
            self.assertIn(
                "fn clone_op(arg0: Nested) -> Nested { Nested { custom: BaTrait_std_clone_Clone.clone_op(arg0.custom), plain: (arg0.plain).clone() } }",
                blood,
            )
            self.assertIn("impl BaTrait_std_clone_Clone for Bag {", blood)
            self.assertIn("impl BaTrait_std_clone_Clone for Choice {", blood)
            subprocess.run(
                ["blood", "check", "port.blood"], cwd=port,
                capture_output=True, text=True, check=True,
            )

    def test_native_execution_matches_oracle(self):
        with tempfile.TemporaryDirectory() as temporary:
            port = translate(temporary, LIB)
            lines = []
            for x in [0, 5, 120, 51]:
                lines.append(f"assert clone_bag({x}u32) == {(x % 97) % 50}u32")
            for x in [0, 5, 39]:
                # The handwritten clone adds one; a structural copy would
                # fail these assertions.
                lines.append(f"assert clone_nested({x}u32) == {(x % 40 + 1) % 50}u32")
            for x in [4, 5, 64]:
                expect = (x % 30 + 7) % 20 if x % 2 == 0 else (x % 30) % 20
                lines.append(f"assert clone_choice({x}u32) == {expect}u32")
            (port / "direct_test.blood").write_text(
                "namespace baport\n\ntest \"derived clone rows\" {\n    "
                + "\n    ".join(lines)
                + "\n}\n")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", Path(temporary) / "db"],
                cwd=port, capture_output=True, text=True,
            )
            self.assertEqual(
                result.returncode, 0, result.stdout + result.stderr)

    def test_container_over_custom_clone_refused(self):
        with tempfile.TemporaryDirectory() as temporary:
            port = translate(temporary, REFUSED)
            blood = (port / "port.blood").read_text()
            # No row may be minted for Holder: cloning Vec<Custom>
            # elementwise through the custom impl is user behavior a
            # structural row cannot represent. The dependent body falls with
            # it, so the port stays type-valid.
            self.assertNotIn("impl BaTrait_std_clone_Clone for Holder", blood)
            self.assertNotIn("pub fn use_holder", blood)
            subprocess.run(
                ["blood", "check", "port.blood"], cwd=port,
                capture_output=True, text=True, check=True,
            )


if __name__ == "__main__":
    unittest.main()
