import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from test_typed import installed

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "skills/blood-anything/scripts"

DEPM = """
pub trait ErrT { fn describe(&self) -> u64; }
pub trait Multi { type Err; fn grab(self) -> u64; }
pub struct Hold<E> { pub value: u64, pub marker: core::marker::PhantomData<E> }
impl<E: ErrT> Multi for Hold<E> {
    type Err = E;
    fn grab(self) -> u64 { self.value }
}
pub trait MultiBad { type Err; fn grab(self) -> u64; }
pub struct HoldBad<E> { pub value: u64, pub marker: core::marker::PhantomData<E> }
impl<E: ErrT> MultiBad for HoldBad<E> {
    type Err = E;
    fn grab(self) -> u64 { std::process::id() as u64 + self.value }
}
"""

USEM_HEAD = """use depm::{ErrT, Multi, Hold, MultiBad, HoldBad};
pub struct MyErr;
impl ErrT for MyErr { fn describe(&self) -> u64 { 7 } }
pub fn use_multi<D: Multi>(d: D) -> u64 { d.grab() }
pub fn use_bad<D: MultiBad>(d: D) -> u64 { d.grab() }
"""

USEM_TAIL = """
pub fn caller_bad<E: ErrT>(x: u64) -> u64 {
    use_bad(HoldBad::<E> { value: x, marker: core::marker::PhantomData })
}
pub fn concrete_bad() -> u64 { caller_bad::<MyErr>(5) }
"""

ONE = """pub fn caller_one<E: ErrT>(x: u64) -> u64 {
    use_multi(Hold::<E> { value: x, marker: core::marker::PhantomData })
}
pub fn concrete_one() -> u64 { caller_one::<MyErr>(10) }
"""

TWO = """pub fn caller_two<E: ErrT>(x: u64) -> u64 {
    use_multi(Hold::<E> { value: x + 1, marker: core::marker::PhantomData })
}
pub fn concrete_two() -> u64 { caller_two::<MyErr>(10) }
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ExternalMirCascade(unittest.TestCase):
    def translate(self, root, callers):
        (root / "depm/src").mkdir(parents=True)
        (root / "usem/src").mkdir(parents=True)
        (root / "depm/Cargo.toml").write_text(
            '[package]\nname = "depm"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        (root / "depm/src/lib.rs").write_text(DEPM)
        (root / "usem/Cargo.toml").write_text(
            '[package]\nname = "usem"\nversion = "0.1.0"\nedition = "2021"\n'
            '[dependencies]\ndepm = { path = "../depm" }\n[workspace]\n'
        )
        (root / "usem/src/lib.rs").write_text(USEM_HEAD + callers + USEM_TAIL)
        port = root / "out"
        subprocess.run(
            [sys.executable, SCRIPTS / "ba.py", "translate", "--rustc",
             root / "usem/Cargo.toml", port],
            check=True, stdout=subprocess.DEVNULL,
        )
        return port

    def verify_outcome(self, port):
        report = json.loads((port / "translation.json").read_text())
        functions = {item["rust"]: item for item in report["functions"]}
        # Both callers of the same conditional impl translate, whichever one
        # the cascade reaches first.
        for name in ["caller_one", "caller_two", "concrete_one", "concrete_two"]:
            self.assertIsNone(functions[name]["todo"], name)
        # The sibling impl whose external method cannot lower never becomes
        # ready, so neither of its callers is reactivated.
        self.assertIsNotNone(functions["caller_bad"]["todo"])
        self.assertIsNotNone(functions["concrete_bad"]["todo"])
        # The dependency MIR bodies are internal support, not inventory.
        self.assertNotIn("<depm::Hold<E> as depm::Multi>::grab", functions)
        derived = [item["rust"] for item in report.get("derived", [])]
        self.assertIn("<depm::Hold<E> as depm::Multi>::grab", derived)

    def test_two_callers_same_impl_both_orders(self):
        outcomes = []
        for callers in [ONE + TWO, TWO + ONE]:
            with tempfile.TemporaryDirectory() as tmp:
                port = self.translate(Path(tmp), callers)
                self.verify_outcome(port)
                report = json.loads((port / "translation.json").read_text())
                outcomes.append(
                    {
                        item["rust"]: bool(item["todo"])
                        for item in report["functions"]
                    }
                )
        self.assertEqual(outcomes[0], outcomes[1])

    def test_execution_matches_rust(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = self.translate(root, ONE + TWO)
            (root / "usem/examples").mkdir(exist_ok=True)
            (root / "usem/examples/oracle.rs").write_text(
                "fn main() { println!(\"{} {}\", usem::concrete_one(), usem::concrete_two()); }\n"
            )
            oracle = subprocess.check_output(
                ["cargo", "run", "--quiet", "--example", "oracle"],
                cwd=root / "usem", text=True,
            ).split()
            test = (
                "namespace baport\n\ntest \"cascade execution\" {\n"
                f"    assert concrete_one() == {oracle[0]}u64\n"
                f"    assert concrete_two() == {oracle[1]}u64\n"
                "}\n"
            )
            (port / "cascade_test.blood").write_text(test)
            subprocess.run(["blood", "check", "--db", root / "check"], cwd=port, check=True)
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native"],
                cwd=port, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("passed=1", result.stdout)
            self.assertIn("failed=0", result.stdout)


if __name__ == "__main__":
    unittest.main()
