import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

POSITIVE = r"""
#[derive(Copy)]
pub struct Stamp { pub n: u64 }
impl Clone for Stamp {
    fn clone(&self) -> Self {
        Stamp { n: self.n + 1 }
    }
}
pub struct Token { pub n: u64 }
impl Clone for Token {
    fn clone(&self) -> Self {
        Token { n: self.n + 2 }
    }
}
pub fn cloned_values<T: Clone>(xs: &[T]) -> Vec<T> { xs.iter().cloned().collect() }
pub fn copied_values<T: Copy>(xs: &[T]) -> Vec<T> { xs.iter().cloned().collect() }
pub fn use_stamp(xs: &[Stamp]) -> Vec<Stamp> { copied_values(xs) }
pub fn concrete_stamps(xs: &[Stamp]) -> Vec<Stamp> { xs.iter().cloned().collect() }
"""


NESTED_REFS = r"""
#[derive(Copy)]
pub struct Stamp { pub n: u64 }
impl Clone for Stamp {
    fn clone(&self) -> Self { Stamp { n: self.n + 1 } }
}
pub fn cloned_values<T: Clone>(xs: &[T]) -> Vec<T> { xs.iter().cloned().collect() }
pub fn nested_sum(xs: &[&Stamp]) -> u64 {
    let mut out = 0;
    for r in xs.iter().cloned() { out += r.n; }
    out
}
pub fn nested_specialized(xs: &[&Stamp]) -> u64 {
    let mut out = 0;
    for r in cloned_values(xs) { out += r.n; }
    out
}
"""

NEGATIVE = r"""
pub struct Bad { pub n: u64 }
impl Clone for Bad {
    fn clone(&self) -> Self {
        let _ = std::process::id();
        Bad { n: self.n + 1 }
    }
}
pub fn cloned_values<T: Clone>(xs: &[T]) -> Vec<T> { xs.iter().cloned().collect() }
pub fn use_bad(xs: &[Bad]) -> Vec<Bad> { cloned_values(xs) }
pub fn concrete_bad(xs: &[Bad]) -> Vec<Bad> { xs.iter().cloned().collect() }
"""


class IterClonedDispatch(unittest.TestCase):
    def translate(self, root, text):
        source = root / "input.rs"
        source.write_text(text)
        port = root / "port"
        subprocess.run([*CLI, source, port], check=True, capture_output=True)
        return port, json.loads((port / "translation.json").read_text())

    def test_observable_clone_dispatch_for_copy_and_affine_elements(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, report = self.translate(root, POSITIVE)
            items = {item["name"]: item for item in report["functions"]}
            for name in ("Stamp_clone", "Token_clone", "cloned_values", "copied_values", "use_stamp", "concrete_stamps"):
                self.assertIsNone(items[name]["todo"], name)
            generated = (port / "port.blood").read_text()
            self.assertIn("pub fn cloned_values<T: BaTrait_std_clone_Clone + std.Storable>", generated)
            self.assertIn("impl BaTrait_std_clone_Clone for Stamp", generated)
            self.assertIn("impl BaTrait_std_clone_Clone for Token", generated)
            self.assertIn("BaTrait_std_clone_Clone.clone_op(baItem", generated)
            self.assertIn("fn clone_op(this: Stamp) -> Stamp { Stamp_clone(this) }", generated)

            (port / "generic_test.blood").write_text(r"""namespace baport

test "iter cloned dispatches the real Clone implementation" {
    let source: [Stamp] = [Stamp { n: 9u64 }, Stamp { n: 1u64 }, Stamp { n: 4u64 }]
    let copy_out = copied_values<Stamp>(source)
    assert copy_out.len() == 3
    assert copy_out[0].n == 10u64
    assert copy_out[1].n == 2u64
    assert copy_out[2].n == 5u64
    assert source[0].n == 9u64
    assert source[1].n == 1u64
    assert source[2].n == 4u64
    let clone_out = cloned_values<Stamp>(source)
    assert clone_out[0].n == 10u64
    assert clone_out[2].n == 5u64
    let concrete = concrete_stamps(source)
    assert concrete[0].n == 10u64
    assert concrete[2].n == 5u64
    let affine: [Token] = [Token { n: 20u64 }, Token { n: 30u64 }]
    let affine_out = cloned_values<Token>(affine)
    assert affine_out[0].n == 22u64
    assert affine_out[1].n == 32u64
    assert affine[0].n == 20u64
    assert affine[1].n == 30u64
    let numbers: [u64] = [7u64, 8u64]
    let copied_numbers = copied_values<u64>(numbers)
    assert copied_numbers[0] == 7u64
    assert copied_numbers[1] == 8u64
    let cloned_numbers = cloned_values<u64>(numbers)
    assert cloned_numbers[0] == 7u64
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "native-db"), "test", "--engine", "native", "generic_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)

            oracle = root / "oracle.rs"
            oracle.write_text(POSITIVE + r"""
fn main() {
    let input = [Stamp { n: 9 }, Stamp { n: 1 }, Stamp { n: 4 }];
    let copy_out = copied_values(&input);
    let clone_out = cloned_values(&input);
    let concrete = concrete_stamps(&input);
    println!("{} {} {}", copy_out[0].n, copy_out[1].n, copy_out[2].n);
    println!("{} {}", clone_out[0].n, clone_out[2].n);
    println!("{} {}", concrete[0].n, concrete[2].n);
    println!("{} {} {}", input[0].n, input[1].n, input[2].n);
    let affine = [Token { n: 20 }, Token { n: 30 }];
    let affine_out = cloned_values(&affine);
    println!("{} {} {} {}", affine_out[0].n, affine_out[1].n, affine[0].n, affine[1].n);
    println!("{:?}", copied_values(&[7u64, 8]));
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            self.assertEqual(
                subprocess.check_output([binary], text=True),
                "10 2 5\n10 5\n10 5\n9 1 4\n22 32 20 30\n[7, 8]\n",
            )

            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors", "port.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


    def test_nested_reference_clone_copies_the_reference_not_the_pointee(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, report = self.translate(root, NESTED_REFS)
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["nested_sum"]["todo"])
            # The specialized T=&Stamp call cannot reuse the erased Clone
            # witness for Stamp: that would increment the pointee. Rejecting
            # it is the sound conservative result until references have a
            # distinct monomorphic representation.
            self.assertEqual(items["nested_specialized"]["todo"], "standard trait witness")
            generated = (port / "port.blood").read_text()
            nested = generated.split("pub fn nested_sum", 1)[1].split("// TODO", 1)[0]
            self.assertNotIn("clone_op", nested)

            (port / "nested_test.blood").write_text(r"""namespace baport

test "iter cloned over nested references does not clone the pointee" {
    let input: [Stamp] = [Stamp { n: 9u64 }, Stamp { n: 1u64 }, Stamp { n: 4u64 }]
    assert nested_sum(input) == 14u64
    assert input[0].n == 9u64
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "nested-native-db"), "test", "--engine", "native", "nested_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)

            oracle = root / "nested_oracle.rs"
            oracle.write_text(NESTED_REFS + r"""
fn main() {
    let a = Stamp { n: 9 };
    let b = Stamp { n: 1 };
    let c = Stamp { n: 4 };
    println!("{}", nested_sum(&[&a, &b, &c]));
}
""")
            binary = root / "nested-oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            self.assertEqual(subprocess.check_output([binary], text=True), "14\n")

    def test_untranslatable_clone_body_rejects_only_its_instantiations(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            _, report = self.translate(root, NEGATIVE)
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["Bad_clone"]["todo"], "call to std::process::id")
            self.assertIsNone(items["cloned_values"]["todo"])
            self.assertEqual(items["use_bad"]["todo"], "concrete trait witness")
            self.assertEqual(items["concrete_bad"]["todo"], "Clone witness implementation")


if __name__ == "__main__":
    unittest.main()
