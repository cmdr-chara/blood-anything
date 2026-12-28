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
pub trait DeLike2 { type Err; fn get(self) -> u64; }
pub struct Wrap2<E> { pub value: u64, pub marker: core::marker::PhantomData<E> }
impl<E: ErrT> DeLike2 for Wrap2<E> {
    type Err = E;
    // The untranslatable process call keeps this method out of the workspace
    // interface, so no conditional witness can forward to it.
    fn get(self) -> u64 { std::process::id() as u64 + self.value }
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
use depa::{DeLike2, Wrap2};
pub fn deserialize2<D: DeLike2>(d: D) -> u64 {
    let mut acc = d.get();
    ACC_LINES
    acc
}
pub fn visit2<E: ErrT>(x: u64) -> u64 {
    let w = Wrap2::<E> { value: x, marker: core::marker::PhantomData };
    deserialize2(w)
}
pub fn concrete2() -> u64 { visit2::<MyErr>(5) }
"""

ORACLE = r'''
use depa::{DeLike, Wrap};
fn main() {
    println!("namespace baport\ntest \"cross crate witness\" {{");
    println!("    assert ba_useb.concrete() == {}u64", useb::concrete());
    println!("    assert ba_useb.visit__MyErr(30u64) == {}u64", useb::visit::<useb::MyErr>(30));
    println!("    assert ba_useb.visit__MyErr(0u64) == {}u64", useb::visit::<useb::MyErr>(0));
    println!("    assert ba_useb.visit__MyErr(18446744073709551615u64) == {}u64", useb::visit::<useb::MyErr>(u64::MAX));
    println!("    assert ba_useb.visit<ba_useb.MyErr>(30u64) == {}u64", useb::visit::<useb::MyErr>(30));
    println!("    assert ba_useb.visit<ba_useb.MyErr>(0u64) == {}u64", useb::visit::<useb::MyErr>(0));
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
            # The parametric impl covers the concrete instantiation, so no
            # overlapping concrete row is emitted.
            self.assertNotIn("impl BaTrait_depa_DeLike<MyErr>", module)
            self.assertIn("ba_depa.Wrap_E__get(move arg0)", module)

            # The parametric caller is translated as well: the conditional
            # witness is emitted generically and the caller signature carries
            # the propagated bound.
            self.assertIsNone(functions["visit"]["todo"])
            self.assertIn(
                "impl<E: BaTrait_depa_ErrT> BaTrait_depa_DeLike<E> for ba_depa.Wrap<E>",
                module,
            )
            self.assertIn("pub fn visit<E: BaTrait_depa_ErrT>", module)
            # The instantiation-time witness for the bound exists even though
            # no operation of the marker trait is ever called.
            self.assertIn("impl BaTrait_depa_ErrT for MyErr", module)

            # Deep negative: the sibling impl whose method cannot be exported
            # (untranslatable process call) yields no witness rows at all, and
            # every dependent — the parametric caller, the instance and the
            # concrete caller — keeps its TODO.
            self.assertNotIn("impl<E: BaTrait_depa_ErrT> BaTrait_depa_DeLike2", module)
            self.assertNotIn("impl BaTrait_depa_DeLike2", module)
            self.assertIsNotNone(functions["visit2"]["todo"])
            self.assertIsNotNone(functions["concrete2"]["todo"])
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIsNotNone(instances["ba_useb.visit2__MyErr"]["todo"])
            # The generic target itself is representable: only witness use is blocked.
            self.assertIsNone(functions["deserialize2"]["todo"])

            # Single-crate control: without workspace linking the dependency
            # impl methods lower on demand from their encoded MIR bodies, so
            # the same callers translate through the positional machine
            # evaluation; the untranslatable sibling stays blocked because its
            # external body cannot be lowered, keeping every dependent blocked.
            plain = root / "plain"
            subprocess.run(
                [sys.executable, SCRIPTS / "ba.py", "translate", "--rustc",
                 root / "useb/Cargo.toml", plain],
                check=True, stdout=subprocess.DEVNULL,
            )
            plain_report = json.loads((plain / "translation.json").read_text())
            plain_functions = {item["rust"]: item for item in plain_report["functions"]}
            self.assertIsNone(plain_functions["visit"]["todo"])
            self.assertIsNone(plain_functions["concrete"]["todo"])
            self.assertIsNotNone(plain_functions["visit2"]["todo"])
            self.assertIsNotNone(plain_functions["concrete2"]["todo"])
            plain_oracle = "\n".join(
                line.replace("ba_useb.", "")
                for line in oracle.splitlines()
                if "ba_depa" not in line and "visit<" not in line
            ) + "\n"
            (plain / "cross_test.blood").write_text(plain_oracle)
            subprocess.run(["blood", "check", "--db", root / "plain-check"], cwd=plain, check=True)
            plain_result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "plain-native"],
                cwd=plain, capture_output=True, text=True,
            )
            self.assertEqual(plain_result.returncode, 0, plain_result.stdout + plain_result.stderr)
            self.assertIn("passed=1", plain_result.stdout)
            self.assertIn("failed=0", plain_result.stdout)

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
