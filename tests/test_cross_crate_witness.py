import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from test_typed import installed

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "skills/blood-anything/scripts"

DEPA = """
pub trait ErrT { fn describe(&self) -> u64; }
pub trait DeLike { type Err; fn get(self) -> u64; }
pub struct Wrap<E> { pub value: u64, pub marker: core::marker::PhantomData<E> }
impl<E: ErrT> DeLike for Wrap<E> {
    type Err = E;
    fn get(self) -> u64 { self.value }
}
"""

USEB = """
use depa::{DeLike, ErrT, Wrap};
pub struct MyErr;
impl ErrT for MyErr { fn describe(&self) -> u64 { 7 } }
pub fn deserialize<D: DeLike>(d: D) -> u64 {
    let mut acc = d.get();
    ACC_LINES
    acc
}
pub fn visit<E: ErrT>(x: u64) -> u64 {
    let w = Wrap::<E> { value: x, marker: core::marker::PhantomData };
    deserialize(w)
}
pub fn concrete() -> u64 { visit::<MyErr>(30) }
"""

ORACLE = r'''
use depa::{DeLike, Wrap};
fn main() {
    println!("namespace baport\ntest \"cross crate witness\" {{");
    println!("    assert ba_useb.concrete() == {}u64", useb::concrete());
    println!("    assert ba_useb.visit__MyErr(30u64) == {}u64", useb::visit::<useb::MyErr>(30));
    println!("    assert ba_useb.visit__MyErr(0u64) == {}u64", useb::visit::<useb::MyErr>(0));
    println!("    assert ba_useb.visit__MyErr(18446744073709551615u64) == {}u64", useb::visit::<useb::MyErr>(u64::MAX));
    for value in [5u64, 1, 1000] {
        let w = Wrap::<useb::MyErr> { value, marker: core::marker::PhantomData };
        println!(
            "    assert ba_useb.deserialize<ba_useb.MyErr, ba_depa.Wrap<ba_useb.MyErr>>(move ba_depa.Wrap<ba_useb.MyErr> {{ value: {value}u64, marker: () }}) == {}u64",
            useb::deserialize(w)
        );
    }
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class CrossCrateWitness(unittest.TestCase):
    def translate(self, root):
        manifest = root / "Cargo.toml"
        manifest.write_text('[workspace]\nmembers = ["depa", "useb"]\nresolver = "2"\n')
        lines = "\n    ".join(
            f"acc = acc.wrapping_mul(31).wrapping_add({i}u64);" for i in range(120)
        )
        for name, code, dep in [
            ("depa", DEPA, ""),
            ("useb", USEB.replace("ACC_LINES", lines), 'depa = { path = "../depa" }'),
        ]:
            package = root / name
            (package / "src").mkdir(parents=True)
            (package / "Cargo.toml").write_text(
                f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n'
                f'[dependencies]\n{dep}\n'
            )
            (package / "src/lib.rs").write_text(code)
        (root / "useb/src/main.rs").write_text(ORACLE)
        oracle = subprocess.check_output(
            ["cargo", "run", "--quiet", "-p", "useb"], cwd=root, text=True,
        )
        port = root / "out"
        subprocess.run(
            [sys.executable, SCRIPTS / "ba.py", "translate", "--rustc", "--workspace", manifest, port],
            check=True, stdout=subprocess.DEVNULL,
        )
        return port, oracle

    def test_concrete_witness_forwarding(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port, oracle = self.translate(root)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            instances = {item["name"]: item for item in report["instances"]}

            # The concrete instantiation is fully translated: the witness impl
            # lives in the dependency crate and forwards to its exported method.
            self.assertIsNone(instances["ba_useb.visit__MyErr"]["todo"])
            self.assertIsNone(functions["concrete"]["todo"])
            self.assertIsNone(functions["deserialize"]["todo"])
            module = (port / "useb/mod.blood").read_text()
            self.assertIn(
                "impl BaTrait_depa_DeLike<MyErr> for ba_depa.Wrap<MyErr>", module
            )
            self.assertIn("ba_depa.Wrap_E__get(move arg0)", module)

            # The parametric caller still cannot name its conditional witness:
            # the generic impl emission is not implemented yet.
            self.assertIn("unresolved trait argument", functions["visit"]["todo"])

            (port / "cross_test.blood").write_text(oracle)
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
