"""Statically resolved trait calls to concrete external impls.

A call like `<Gate as De3>::run(w, x)` names the trait method, but rustc
resolves the concrete impl statically. rustc encodes the impl method's MIR
in every consumer crate, so the body is available on demand exactly like
conditional-witness methods. These tests pin three behaviors:

- the positive case lowers, emits the witness row for the local implementor
  and executes with the same result and mutation writeback as Rust;
- an impl sibling whose body cannot lower keeps its callers blocked and
  leaves neither output nor a dangling call in the package;
- both orders of the two callers produce identical outcome maps.
"""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from test_typed import installed  # noqa: E402

SCRIPTS = Path(__file__).parent.parent / "skills" / "blood-anything" / "scripts"

DEPD = """pub trait Chan {
    fn recv(&mut self, x: u32) -> u32;
}
pub trait De3 {
    fn run<C: Chan>(c: &mut C, x: u32) -> u32;
}
pub struct Gate;
impl De3 for Gate {
    #[inline(never)]
    fn run<C: Chan>(c: &mut C, x: u32) -> u32 {
        let a = c.recv(x);
        let b = c.recv(x + 1);
        a * 100 + b
    }
}
pub struct Bad3;
impl De3 for Bad3 {
    #[inline(never)]
    fn run<C: Chan>(c: &mut C, x: u32) -> u32 {
        let _ = (c, x);
        std::process::id() as u32
    }
}
"""

USES = """use depd::{Chan, De3, Gate, Bad3};

pub struct Wire { pub base: u32 }
impl Chan for Wire {
    fn recv(&mut self, x: u32) -> u32 {
        let out = self.base + x;
        self.base += 1;
        out
    }
}

GATE
BAD
pub fn probe() -> u32 {
    let mut w = Wire { base: 7 };
    static_gate(&mut w, 10)
}
pub fn probe_mut() -> u32 {
    let mut w = Wire { base: 7 };
    let r = static_gate(&mut w, 10);
    r * 100 + w.base
}
"""

GATE = """pub fn static_gate(w: &mut Wire, x: u32) -> u32 {
    <Gate as De3>::run(w, x)
}
"""
BAD = """pub fn static_bad(w: &mut Wire, x: u32) -> u32 {
    <Bad3 as De3>::run(w, x)
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class StaticExternalDispatch(unittest.TestCase):
    def translate(self, root, middle):
        (root / "depd/src").mkdir(parents=True)
        (root / "uses/src").mkdir(parents=True)
        (root / "depd/Cargo.toml").write_text(
            '[package]\nname = "depd"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        (root / "depd/src/lib.rs").write_text(DEPD)
        (root / "uses/Cargo.toml").write_text(
            '[package]\nname = "uses"\nversion = "0.1.0"\nedition = "2021"\n'
            '[dependencies]\ndepd = { path = "../depd" }\n[workspace]\n'
        )
        (root / "uses/src/lib.rs").write_text(
            USES.replace("GATE", middle[0]).replace("BAD", middle[1])
        )
        port = root / "out"
        subprocess.run(
            [sys.executable, SCRIPTS / "ba.py", "translate", "--rustc",
             root / "uses/Cargo.toml", port],
            check=True, stdout=subprocess.DEVNULL,
        )
        return port

    def verify_outcome(self, port):
        report = json.loads((port / "translation.json").read_text())
        functions = {item["rust"]: item for item in report["functions"]}
        for name in ["static_gate", "probe", "probe_mut"]:
            self.assertIsNone(functions[name]["todo"], name)
        # The sibling impl whose body cannot lower never produces a callee:
        # its caller stays blocked without a dangling reference.
        self.assertIsNotNone(functions["static_bad"]["todo"])
        return functions

    def test_execution_matches_rust(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = self.translate(root, (GATE, BAD))
            self.verify_outcome(port)
            (root / "uses/examples").mkdir(exist_ok=True)
            (root / "uses/examples/oracle.rs").write_text(
                "fn main() {\n"
                "    let mut w = uses::Wire { base: 7 };\n"
                "    let r = uses::static_gate(&mut w, 10);\n"
                "    println!(\"{} {}\", r, w.base);\n"
                "    println!(\"{}\", uses::probe_mut());\n"
                "}\n"
            )
            oracle = subprocess.check_output(
                ["cargo", "run", "--quiet", "--example", "oracle"],
                cwd=root / "uses", text=True,
            ).split()
            test = (
                "namespace baport\n\ntest \"static external dispatch\" {\n"
                f"    assert probe() == {oracle[0]}u32\n"
                f"    assert probe_mut() == {oracle[2]}u32\n"
                "    let w: Wire = Wire { base: 7 }\n"
                f"    assert static_gate(mut w, 10) == {oracle[0]}u32\n"
                "}\n"
            )
            (port / "dispatch_test.blood").write_text(test)
            subprocess.run(["blood", "check", "--db", root / "check"], cwd=port, check=True)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native"],
                cwd=port, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("passed=1", result.stdout)
            self.assertIn("failed=0", result.stdout)
            # The witness row for the concrete local implementor is emitted.
            self.assertIn(
                "impl BaTrait_depd_Chan for Wire",
                (port / "port.blood").read_text(),
            )

    def test_caller_order_invariance(self):
        outcomes = []
        for middle in [(GATE, BAD), (BAD, GATE)]:
            with tempfile.TemporaryDirectory() as tmp:
                port = self.translate(Path(tmp), middle)
                report = json.loads((port / "translation.json").read_text())
                outcomes.append(
                    {item["rust"]: bool(item["todo"]) for item in report["functions"]}
                )
        self.assertEqual(outcomes[0], outcomes[1])


if __name__ == "__main__":
    unittest.main()
