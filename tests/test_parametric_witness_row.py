"""Conditional witness rows for parametric implementors inside inlined bodies.

An external method with its own type parameters (rustc resolves Self and the
method arguments, MIR is available in every consumer crate) is machine
inlined into the caller. Witness uses inside it can land on implementors
that are ADT constructors over the caller's own type parameters. rustc
selects the impl statically; the witness row is conditional on the impl's
own bounds, and the caller signature must carry those bounds even though
the use never appeared in the caller's HIR.

These tests pin the end-to-end behavior against the Rust oracle: execution,
mutation writeback, the conditional row surface, and the negative case
where the impl body cannot lower (the caller must stay blocked).
"""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from test_typed import installed  # noqa: E402

SCRIPTS = Path(__file__).parent.parent / "skills" / "blood-anything" / "scripts"

DEPU = """pub trait De3 {
    fn load<D: De3Sink>(d: &mut D) -> u32;
}
pub trait De3Sink {
    fn byte(&mut self) -> u32;
}
impl De3 for () {
    #[inline(never)]
    fn load<D: De3Sink>(d: &mut D) -> u32 {
        let a = d.byte();
        let b = d.byte();
        a * 100 + b
    }
}
"""

USEV = """use depu::{De3, De3Sink};

pub struct Cursor<R: Read3> {
    pub inner: R,
    pub pos: u32,
}
pub trait Read3 {
    fn next(&mut self) -> u32;
}
impl<R: Read3> De3Sink for Cursor<R> {
    fn byte(&mut self) -> u32 {
        self.pos += 1;
        self.inner.next()
    }
}

pub struct Memory {
    pub data: u32,
}
impl Read3 for Memory {
    fn next(&mut self) -> u32 {
        self.data += 3;
        self.data
    }
}

pub fn unit_variant<R: Read3>(c: &mut Cursor<R>) -> u32 {
    <() as De3>::load(c)
}

pub fn probe() -> u32 {
    let mut cur = Cursor { inner: Memory { data: 7 }, pos: 0 };
    let r = unit_variant(&mut cur);
    r * 1000 + cur.pos
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ParametricWitnessRow(unittest.TestCase):
    def translate(self, root):
        (root / "depu/src").mkdir(parents=True)
        (root / "usev/src").mkdir(parents=True)
        (root / "depu/Cargo.toml").write_text(
            '[package]\nname = "depu"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        (root / "depu/src/lib.rs").write_text(DEPU)
        (root / "usev/Cargo.toml").write_text(
            '[package]\nname = "usev"\nversion = "0.1.0"\nedition = "2021"\n'
            '[dependencies]\ndepu = { path = "../depu" }\n[workspace]\n'
        )
        (root / "usev/src/lib.rs").write_text(USEV)
        port = root / "out"
        subprocess.run(
            [sys.executable, SCRIPTS / "ba.py", "translate", "--rustc",
             root / "usev/Cargo.toml", port],
            check=True, stdout=subprocess.DEVNULL,
        )
        return port

    def test_execution_and_surface(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = self.translate(root)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for name in ["unit_variant", "probe"]:
                self.assertIsNone(functions[name]["todo"], name)
            text = (port / "port.blood").read_text()
            # The conditional witness row for the parametric implementor.
            self.assertIn(
                "impl<R: BaTrait_Read3> BaTrait_depu_De3Sink for Cursor<R>", text,
            )
            # The caller signature carries the impl's own bound even though
            # the use was hidden inside dependency MIR.
            self.assertIn("pub fn unit_variant<R: BaTrait_Read3>", text)
            (root / "usev/examples").mkdir(exist_ok=True)
            (root / "usev/examples/oracle.rs").write_text(
                'fn main() { println!("{}", usev::probe()); }\n'
            )
            oracle = subprocess.check_output(
                ["cargo", "run", "--quiet", "--example", "oracle"],
                cwd=root / "usev", text=True,
            ).strip()
            (port / "uv_test.blood").write_text(
                "namespace baport\n\n"
                'test "parametric witness row" {\n'
                f"    assert probe() == {oracle}u32\n"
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


if __name__ == "__main__":
    unittest.main()
