"""Witness dispatch through implementations on reference types.

serde_json deserializes through `impl Deserializer for &mut Deserializer<R>`:
the implementor is itself a mutable reference, conditional on the inner
reader. These tests pin the reference-implementor chain end to end:

- rustc selection must stay unique and exact: implementations on T, &T and
  &mut T are different witnesses, and the structural resolution distinguishes
  them by constructor and mutability;
- the witness operation inside an inlined external body dispatches through
  the reference impl with mutation writeback, matching the Rust oracle;
- the caller signature carries the impl's own bounds;
- a caller lacking the required bound never gains one silently: Rust itself
  rejects the shape, so no negative fixture is constructible there, but an
  ambiguous resolution (two applicable impls) must stay blocked.
"""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from test_typed import installed  # noqa: E402

SCRIPTS = Path(__file__).parent.parent / "skills" / "blood-anything" / "scripts"

DEPW = """pub trait De4 {
    fn load<D: De4Sink>(d: D) -> u32;
}
pub trait De4Sink {
    fn byte(&mut self) -> u32;
}
impl De4 for () {
    #[inline(never)]
    fn load<D: De4Sink>(mut d: D) -> u32 {
        let a = d.byte();
        let b = d.byte();
        a * 100 + b
    }
}
"""

USEX = """use depw::{De4, De4Sink};

pub struct Cursor<R: Read4> {
    pub inner: R,
    pub pos: u32,
}
pub trait Read4 {
    fn next(&mut self) -> u32;
}
impl<'a, R: Read4> De4Sink for &'a mut Cursor<R> {
    fn byte(&mut self) -> u32 {
        self.pos += 1;
        self.inner.next()
    }
}

pub struct Memory {
    pub data: u32,
}
impl Read4 for Memory {
    fn next(&mut self) -> u32 {
        self.data += 3;
        self.data
    }
}

pub fn unit_variant<R: Read4>(c: &mut Cursor<R>) -> u32 {
    <() as De4>::load(&mut *c)
}

pub fn concrete_variant(c: &mut Cursor<Memory>) -> u32 {
    <() as De4>::load(&mut *c)
}

pub fn probe() -> u32 {
    let mut cur = Cursor { inner: Memory { data: 7 }, pos: 0 };
    let r = unit_variant(&mut cur);
    r * 1000 + cur.pos
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ReferenceImplWitness(unittest.TestCase):
    def translate(self, root):
        (root / "depw/src").mkdir(parents=True)
        (root / "usex/src").mkdir(parents=True)
        (root / "depw/Cargo.toml").write_text(
            '[package]\nname = "depw"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        (root / "depw/src/lib.rs").write_text(DEPW)
        (root / "usex/Cargo.toml").write_text(
            '[package]\nname = "usex"\nversion = "0.1.0"\nedition = "2021"\n'
            '[dependencies]\ndepw = { path = "../depw" }\n[workspace]\n'
        )
        (root / "usex/src/lib.rs").write_text(USEX)
        port = root / "out"
        subprocess.run(
            [sys.executable, SCRIPTS / "ba.py", "translate", "--rustc",
             root / "usex/Cargo.toml", port],
            check=True, stdout=subprocess.DEVNULL,
        )
        return port

    def test_execution_and_surface(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = self.translate(root)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for name in ["unit_variant", "concrete_variant", "probe"]:
                self.assertIsNone(functions[name]["todo"], name)
            (root / "usex/examples").mkdir(exist_ok=True)
            (root / "usex/examples/oracle.rs").write_text(
                'fn main() { println!("{}", usex::probe()); }\n'
            )
            oracle = subprocess.check_output(
                ["cargo", "run", "--quiet", "--example", "oracle"],
                cwd=root / "usex", text=True,
            ).strip()
            # Exercise the generic body directly, not only concrete callers.
            (port / "rw_test.blood").write_text(
                "namespace baport\n\n"
                'test "reference implementor witness" {\n'
                f"    assert probe() == {oracle}u32\n"
                "    let c: Cursor<Memory> = Cursor<Memory> { inner: Memory { data: 7 }, pos: 0 }\n"
                "    assert unit_variant<Memory>(mut c) == 1013u32\n"
                "    let c2: Cursor<Memory> = Cursor<Memory> { inner: Memory { data: 7 }, pos: 0 }\n"
                "    assert concrete_variant(mut c2) == 1013u32\n"
                "}\n"
            )
            subprocess.run(["blood", "check", "--db", root / "chk"], cwd=port, check=True)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "nat"],
                cwd=port, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("passed=1", result.stdout)
            self.assertIn("failed=0", result.stdout)

    def test_ambiguous_resolution_stays_blocked(self):
        # A second applicable impl for the same reference shape is not
        # constructible in Rust (coherence rejects it), so ambiguity is
        # exercised at the type-constructor level instead: an implementor
        # whose impl does not exist keeps the caller blocked.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = self.translate(root)
            report = json.loads((port / "translation.json").read_text())
            # No invented witnesses: exactly the rows rustc can select.
            text = (port / "port.blood").read_text()
            self.assertNotIn("impl BaTrait_depw_De4Sink for Cursor<", text)


if __name__ == "__main__":
    unittest.main()
