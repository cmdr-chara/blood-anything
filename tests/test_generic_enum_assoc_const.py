import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class GenericEnumAssocConst(unittest.TestCase):
    def test_unit_variant_constant_independent_of_generic_self(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        source = root / "constants.rs"
        source.write_text(r"""
pub enum Color { A, B }
pub enum Payload { A(u8), B, Record { value: u8 } }
pub struct Pair(pub u64, pub u64);
pub struct Rgb<T>(pub T);

pub trait Pix {
    const COLOR: Color;
    const PAYLOAD: Payload;
    const SELECT: Color;
    const RECORD: Payload;
}

impl<T> Pix for Rgb<T> {
    const COLOR: Color = Color::A;
    const PAYLOAD: Payload = Payload::A(7);
    const RECORD: Payload = Payload::Record { value: 1 };
    const SELECT: Color = if size_of::<T>() == 1 { Color::A } else { Color::B };
}

pub fn color<T>() -> Color { <Rgb<T> as Pix>::COLOR }
pub fn payload<T>() -> Payload { <Rgb<T> as Pix>::PAYLOAD }
pub fn record<T>() -> Payload { <Rgb<T> as Pix>::RECORD }
pub fn selective<T>() -> Color { <Rgb<T> as Pix>::SELECT }
pub fn color_u8() -> Color { color::<u8>() }
pub fn color_pair() -> Color { color::<Pair>() }
pub fn caller() -> Color { color_u8() }
""")
        port = root / "port"
        subprocess.run([*CLI, source, port], check=True)
        report = json.loads((port / "translation.json").read_text())
        functions = {item["name"]: item for item in report["functions"]}
        self.assertIsNone(functions["color"]["todo"])
        self.assertIsNone(functions["color_u8"]["todo"])
        self.assertIsNone(functions["caller"]["todo"])
        self.assertEqual(functions["payload"]["todo"], "generic constant Pix::PAYLOAD")
        self.assertEqual(functions["record"]["todo"], "generic constant Pix::RECORD")
        self.assertEqual(functions["selective"]["todo"], "generic constant Pix::SELECT")

        oracle = root / "oracle.rs"
        oracle.write_text(source.read_text() + r"""
fn bit(value: Color) -> u8 { match value { Color::A => 0, Color::B => 1 } }
fn main() {
    for value in [color::<u8>(), color::<u64>(), color::<Pair>(), color_u8(), color_pair(), caller()] {
        println!("{}", bit(value));
    }
}
""")
        subprocess.run(
            ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", oracle, "-o", root / "oracle"],
            check=True,
        )
        rows = subprocess.check_output([root / "oracle"], text=True).splitlines()
        self.assertEqual(rows, ["0"] * 6)

        test = [
            "namespace baport",
            'test "generic associated enum constant" {',
            "    assert match color<u8>() { .A => true, _ => false }",
            "    assert match color<u64>() { .A => true, _ => false }",
            "    assert match color<Pair>() { .A => true, _ => false }",
            "    assert match color__u8() { .A => true, _ => false }",
            "    assert match color_u8() { .A => true, _ => false }",
            "    assert match color_pair() { .A => true, _ => false }",
            "    assert match caller() { .A => true, _ => false }",
            "}",
        ]
        (port / "generic_enum_assoc_const_test.blood").write_text("\n".join(test) + "\n")

        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
            cwd=port, env=env, capture_output=True, text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
        native = subprocess.run(
            ["blood", "test", "generic_enum_assoc_const_test.blood", "--engine", "native", "--db", root / "native.db"],
            cwd=port, env=env, capture_output=True, text=True,
        )
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        self.assertIn(
            "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
            native.stdout,
        )


if __name__ == "__main__":
    unittest.main()
