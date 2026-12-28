import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import installed

ROOT = Path(__file__).resolve().parents[1]

LIB_RS = r'''
pub struct Out<T>(pub Vec<T>);

impl From<u8> for Out<u8> {
    fn from(value: u8) -> Self {
        assert!(value < 250);
        Out(vec![value, value + 1])
    }
}

pub trait Consume<T> {
    fn consume(self) -> T;
}

impl Consume<Vec<u8>> for u8 {
    fn consume(self) -> Vec<u8> {
        assert!(self != 9);
        vec![self, self + 1]
    }
}

pub fn consume_into<T, I: Into<Out<T>>>(input: I) -> Out<T> {
    input.into()
}

pub fn consume_custom<T, I: Consume<Vec<T>>>(input: I) -> Vec<T> {
    input.consume()
}

pub fn consume_vec<T, I: Into<Vec<T>>>(input: I) -> Vec<T> {
    input.into()
}

pub fn caller(x: u8) -> u8 {
    consume_into::<u8, u8>(x).0[0]
}

pub fn custom_caller(x: u8) -> u8 {
    consume_custom::<u8, u8>(x)[0]
}

pub fn vec_caller(x: u8) -> u8 {
    consume_vec::<u8, Vec<u8>>(vec![x])[0]
}

pub fn consume_borrowed_ignore<'a, T: 'a, I: Consume<Vec<&'a T>>>(input: I) {
    let _ = input.consume();
}

pub fn consume_raw_ignore<T, I: Consume<Vec<*const T>>>(input: I) {
    let _ = input.consume();
}

pub struct Hidden<'a> {
    pub value: &'a u8,
}

pub fn consume_hidden_lifetime<'a, I: Consume<Vec<Hidden<'a>>>>(input: I) {
    let _ = input.consume();
}

pub struct Fixed<const N: usize>(pub [u8; N]);

pub fn consume_const_three<I: Consume<Vec<Fixed<3>>>>(input: I) {
    let _ = input.consume();
}

pub fn consume_const_four<I: Consume<Vec<Fixed<4>>>>(input: I) {
    let _ = input.consume();
}
'''

MAIN_RS = r'''
use nestedarg::{caller, consume_custom, consume_into, consume_vec, custom_caller, vec_caller};

fn main() {
    println!("test \"nested trait type arguments\" {{");
    for x in [0u8, 5, 249] {
        let direct = consume_into::<u8, u8>(x);
        println!("    assert consume_into<u8, u8>({x}u8).field0[0] == {}u8", direct.0[0]);
        println!("    assert consume_into<u8, u8>({x}u8).field0[1] == {}u8", direct.0[1]);
        println!("    assert consume_into__u8_u8({x}u8).field0[0] == {}u8", direct.0[0]);
        println!("    assert caller({x}u8) == {}u8", caller(x));
    }
    for x in [0u8, 5, 254] {
        let direct = consume_custom::<u8, u8>(x);
        println!("    assert consume_custom<u8, u8>({x}u8)[0] == {}u8", direct[0]);
        println!("    assert consume_custom<u8, u8>({x}u8)[1] == {}u8", direct[1]);
        println!("    assert consume_custom__u8_u8({x}u8)[0] == {}u8", direct[0]);
        println!("    assert custom_caller({x}u8) == {}u8", custom_caller(x));
    }
    for x in [0u8, 5, 254] {
        let direct = consume_vec::<u8, Vec<u8>>(vec![x]);
        println!("    assert consume_vec<u8, Vec<u8>>([{x}u8])[0] == {}u8", direct[0]);
        println!("    assert consume_vec__u8_std__vec__Vec_u8_([{x}u8])[0] == {}u8", direct[0]);
        println!("    assert vec_caller({x}u8) == {}u8", vec_caller(x));
    }
    println!("}}");
}
'''

CUSTOM_WITNESS = r'''namespace baport

impl BaTrait_Consume<Vec<u8>> for u8 {
    fn consume_T(move arg0: u8) -> Vec<u8> { u8_consume(arg0) }
}
impl BaTrait_std_convert_Into<Vec<u8>> for Vec<u8> {
    fn into_T(move arg0: Vec<u8>) -> Vec<u8> { arg0 }
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class NestedTraitTypeArgument(unittest.TestCase):
    def test_composite_trait_arguments_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text("""[package]
name = "nestedarg"
version = "0.1.0"
edition = "2021"
[workspace]
""")
            (crate / "src/lib.rs").write_text(LIB_RS)
            (crate / "src/main.rs").write_text(MAIN_RS)
            oracle = subprocess.run(
                ["cargo", "run", "--quiet"],
                cwd=crate, capture_output=True, text=True, timeout=300,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)

            port = root / "port"
            translated = subprocess.run(
                ["python3", "skills/blood-anything/scripts/ba.py", "translate",
                 str(crate / "Cargo.toml"), str(port), "--rustc"],
                cwd=ROOT, capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["name"]: item for item in report["functions"]}
            for name in ["consume_into", "consume_custom", "consume_vec", "caller", "custom_caller", "vec_caller"]:
                self.assertIsNone(functions[name]["todo"], (name, functions[name]["todo"]))
            self.assertIsNotNone(functions["consume_borrowed_ignore"]["todo"])
            self.assertIsNotNone(functions["consume_raw_ignore"]["todo"])
            self.assertIsNotNone(functions["consume_hidden_lifetime"]["todo"])
            self.assertIsNotNone(functions["consume_const_three"]["todo"])
            self.assertIsNotNone(functions["consume_const_four"]["todo"])

            blood = (port / "port.blood").read_text()
            self.assertIn("pub fn consume_into<T, I: BaTrait_std_convert_Into<Out<T>>>", blood)
            self.assertIn("pub fn consume_custom<T, I: BaTrait_Consume<Vec<T>>>", blood)
            self.assertIn("pub fn consume_vec<T, I: BaTrait_std_convert_Into<Vec<T>>>", blood)
            self.assertIn("impl BaTrait_std_convert_Into<Out<u8>> for u8", blood)
            (port / "nested_trait_test.blood").write_text(CUSTOM_WITNESS + oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            verdict = json.loads(check.stdout)
            self.assertTrue(verdict["ok"])
            self.assertEqual(verdict["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "nested_trait_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True, timeout=600,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

            traps = [
                ("into conversion panic", "consume_into<u8, u8>(250u8)"),
                ("custom conversion panic", "consume_custom<u8, u8>(9u8)"),
                ("custom conversion overflow", "consume_custom<u8, u8>(255u8)"),
            ]
            for index, (name, call) in enumerate(traps):
                with self.subTest(name=name):
                    traproot = root / f"trapdir{index}"
                    traproot.mkdir()
                    shutil.copy2(port / "port.blood", traproot / "port.blood")
                    shutil.copy2(port / "package.blood", traproot / "package.blood")
                    test = traproot / f"trap{index}.blood"
                    test.write_text(CUSTOM_WITNESS + f'''test "{name}" {{
    let _ = {call}
}}
''')
                    trapped = subprocess.run(
                        ["blood", "test", test.name, "--engine", "native", "--db", root / f"trap{index}.db"],
                        cwd=traproot, env=env, capture_output=True, text=True, timeout=600,
                    )
                    trap_output = trapped.stdout + trapped.stderr
                    self.assertNotEqual(trapped.returncode, 0, trap_output)
                    self.assertIn("blood trap:", trap_output)


if __name__ == "__main__":
    unittest.main()
