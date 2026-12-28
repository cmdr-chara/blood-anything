import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


LIB_RS = r"""
use num_traits::AsPrimitive;

#[derive(Copy, Clone)]
pub struct Measured(pub u8);

impl AsPrimitive<u32> for Measured {
    fn as_(self) -> u32 {
        self.0 as u32 + 7
    }
}

pub fn asp<T, F>(x: T) -> F
where
    T: Copy + AsPrimitive<F>,
    F: Copy + 'static,
{
    x.as_()
}

pub fn caller(x: u8) -> u32 {
    asp::<u8, u32>(x)
}

pub fn caller_wide(x: u8) -> u16 {
    asp::<u8, u16>(x)
}

pub fn custom(x: Measured) -> u32 {
    asp::<Measured, u32>(x)
}
"""

ORACLE = r"""
fn main() {
    assert_eq!(outprobe::asp::<u8, u32>(9), 9);
    assert_eq!(outprobe::asp::<u8, u16>(9), 9);
    assert_eq!(outprobe::asp::<outprobe::Measured, u32>(outprobe::Measured(9)), 16);
    assert_eq!(outprobe::caller(9), 9);
    assert_eq!(outprobe::caller_wide(9), 9);
    assert_eq!(outprobe::custom(outprobe::Measured(9)), 16);
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TraitOutputTypeParameter(unittest.TestCase):
    def test_output_parameter_virtual_and_resolved_instances_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text("""[package]
name = "outprobe"
version = "0.1.0"
edition = "2021"

[dependencies]
num-traits = "0.2.19"
""")
            (crate / "src/lib.rs").write_text(LIB_RS)
            (crate / "src/main.rs").write_text(ORACLE)
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
                cwd=crate, capture_output=True, text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            subprocess.run([*CLI, crate / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["asp", "caller", "caller_wide", "custom"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            implementation = next(item for item in report["functions"] if item["rust"] == "<Measured as num_traits::AsPrimitive<u32>>::as_")
            self.assertIsNone(implementation["todo"], implementation["todo"])
            blood = (port / "port.blood").read_text()
            self.assertIn("pub trait BaTrait_num_traits_AsPrimitive<T>", blood)
            self.assertIn("pub fn asp<T: Copy + BaTrait_num_traits_AsPrimitive<F>, F: Copy>", blood)

            # Blood 0.0.23 considers two impls on the same receiver
            # overlapping. Exercise both outputs in independent builds.
            for target in ("u16", "u32"):
                with self.subTest(target=target):
                    self.check_output(port, root, target)

    def check_output(self, port, root, target):
        program = '''namespace baport

impl BaTrait_num_traits_AsPrimitive<TARGET> for u8 {
    fn as__T(move arg0: u8) -> TARGET { (arg0).to_TARGET() }
}
impl BaTrait_num_traits_AsPrimitive<u32> for Measured {
    fn as__T(move arg0: Measured) -> u32 { (arg0.field0).to_u32() + 7u32 }
}

test "trait output type parameter" {
    assert asp<u8, TARGET>(9u8) == 9TARGET
    assert asp<Measured, u32>(Measured { field0: 9u8 }) == 16u32
    assert asp__u8_u32(9u8) == 9u32
    assert asp__u8_u16(9u8) == 9u16
    assert asp__Measured_u32(Measured { field0: 9u8 }) == 16u32
    assert caller(9u8) == 9u32
    assert caller_wide(9u8) == 9u16
    assert custom(Measured { field0: 9u8 }) == 16u32
}
'''.replace("TARGET", target)
        (port / "output_parameter_test.blood").write_text(program)
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", root / f"{target}-check.db", "."],
            cwd=port, env=env, capture_output=True, text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
        native = subprocess.run(
            ["blood", "test", "output_parameter_test.blood", "--engine", "native", "--db", root / f"{target}-native.db"],
            cwd=port, env=env, capture_output=True, text=True,
        )
        output = native.stdout + native.stderr
        self.assertEqual(native.returncode, 0, output)
        self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
