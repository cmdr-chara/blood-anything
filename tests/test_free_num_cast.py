import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
use num::{cast, NumCast};

pub fn generic<T: NumCast>(x: usize) -> Option<T> { cast(x) }
pub fn associated<T: NumCast>(x: usize) -> Option<T> { T::from(x) }
pub fn signed(x: usize) -> Option<i32> { cast(x) }
pub fn unsigned(x: usize) -> Option<u32> { cast(x) }
pub fn once(mut i: usize) -> (Option<u8>, usize) {
    let result = cast({ i += 1; i });
    (result, i)
}
pub fn caller<T: NumCast>(x: usize) -> Option<T> { generic(x) }
pub fn concrete_caller(x: usize) -> Option<i32> { generic(x) }
pub fn to_usize<T: NumCast>(x: T) -> Option<usize> { cast(x) }
pub fn usize_caller<T: NumCast>(x: T) -> Option<usize> { to_usize(x) }
pub fn concrete_to_usize(x: u8) -> Option<usize> { cast(x) }
"""

ORACLE = r"""
use freecasts::*;

fn check<T: std::fmt::Display>(call: &str, value: Option<T>, suffix: &str) {
    match value {
        Some(n) => println!("    assert match {call} {{ .Some(v) => v == {n}{suffix}, .None => false }}"),
        None => println!("    assert {call}.is_none()"),
    }
}

fn main() {
    println!("namespace baport");
    println!("{}", r#"impl BaTrait_num_ToPrimitive for i32 { }
impl BaTrait_num_NumCast for i32 {
    fn baNumCastFromUsize(arg0: u64) -> Option<i32> {
        if arg0 < 2147483648u64 { Option<i32>.Some(arg0.to_i32()) } else { Option<i32>.None }
    }
    fn baNumCastToUsize(arg0: i32) -> Option<u64> {
        if arg0 >= 0i32 { Option<u64>.Some(arg0.to_u64()) } else { Option<u64>.None }
    }
}
impl BaTrait_num_NumCast for u8 {
    fn baNumCastFromUsize(arg0: u64) -> Option<u8> {
        if arg0 < 256u64 { Option<u8>.Some(arg0.to_u8()) } else { Option<u8>.None }
    }
    fn baNumCastToUsize(arg0: u8) -> Option<u64> { Option<u64>.Some(arg0.to_u64()) }
}
impl BaTrait_num_NumCast for u32 {
    fn baNumCastFromUsize(arg0: u64) -> Option<u32> {
        if arg0 < 4294967296u64 { Option<u32>.Some(arg0.to_u32()) } else { Option<u32>.None }
    }
    fn baNumCastToUsize(arg0: u32) -> Option<u64> { Option<u64>.Some(arg0.to_u64()) }
}
impl BaTrait_num_NumCast for u64 {
    fn baNumCastFromUsize(arg0: u64) -> Option<u64> { Option<u64>.Some(arg0) }
    fn baNumCastToUsize(arg0: u64) -> Option<u64> { Option<u64>.Some(arg0) }
}
"#);
    for x in [0usize, 1, 255, 256, 2_147_483_647, 2_147_483_648, 4_294_967_295, 4_294_967_296, usize::MAX] {
        println!(r#"test "free cast {x}" {{"#);
        check(&format!("generic<i32>({x}u64)"), generic::<i32>(x), "i32");
        check(&format!("associated<i32>({x}u64)"), associated::<i32>(x), "i32");
        check(&format!("caller<i32>({x}u64)"), caller::<i32>(x), "i32");
        check(&format!("generic<u8>({x}u64)"), generic::<u8>(x), "u8");
        check(&format!("generic<u32>({x}u64)"), generic::<u32>(x), "u32");
        check(&format!("generic<u64>({x}u64)"), generic::<usize>(x), "u64");
        check(&format!("signed({x}u64)"), signed(x), "i32");
        check(&format!("concrete_caller({x}u64)"), concrete_caller(x), "i32");
        check(&format!("unsigned({x}u64)"), unsigned(x), "u32");
        println!("}}");
    }
    println!(r#"test "generic input to usize" {{"#);
    for x in [0u8, 1, 255] {
        check(&format!("to_usize<u8>({x}u8)"), to_usize::<u8>(x), "u64");
        check(&format!("usize_caller<u8>({x}u8)"), usize_caller::<u8>(x), "u64");
        check(&format!("concrete_to_usize({x}u8)"), concrete_to_usize(x), "u64");
    }
    for x in [-1i32, 0, 1, 2_147_483_647] {
        check(&format!("to_usize<i32>({x}i32)"), to_usize::<i32>(x), "u64");
        check(&format!("usize_caller<i32>({x}i32)"), usize_caller::<i32>(x), "u64");
    }
    println!("}}");
    println!(r#"test "argument evaluated once" {{"#);
    for x in [0usize, 254, 255, 256] {
        let (result, counter) = once(x);
        println!("    let pair{x} = once({x}u64)");
        check(&format!("pair{x}.0"), result, "u8");
        println!("    assert pair{x}.1 == {counter}u64");
    }
    println!("}}");
}
"""

NEGATIVE = r"""
use num::{cast, NumCast};

#[derive(Clone, Copy)]
pub struct Special;
impl num::ToPrimitive for Special {
    fn to_i64(&self) -> Option<i64> { Some(-17) }
    fn to_u64(&self) -> Option<u64> { None }
}
impl NumCast for Special {
    fn from<T: num::ToPrimitive>(_: T) -> Option<Self> { None }
}
pub fn special(x: usize) -> Option<Special> { cast(x) }
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class FreeNumCast(unittest.TestCase):
    def translate(self, source):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        port = root / "port"
        (root / "Cargo.toml").write_text("""[package]
name = "freecasts"
version = "0.1.0"
edition = "2024"

[dependencies]
num = "=0.4.3"
""")
        (root / "src").mkdir()
        (root / "src/lib.rs").write_text(source)
        subprocess.run([*CLI, root / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
        return root, port, json.loads((port / "translation.json").read_text())

    def test_free_cast_matches_rust(self):
        root, port, report = self.translate(SOURCE)
        self.assertEqual(report["blocked"], 0, [f for f in report["functions"] if f["todo"]])
        (root / "src/main.rs").write_text(ORACLE)
        oracle = subprocess.run(
            ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
            cwd=root, capture_output=True, text=True,
        )
        self.assertEqual(oracle.returncode, 0, oracle.stderr)
        (port / "free_cast_test.blood").write_text(oracle.stdout)
        env = dict(os.environ)
        env["BLOOD_NO_VERDICT_CACHE"] = "1"
        check = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
            cwd=port, env=env, capture_output=True, text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
        native = subprocess.run(
            ["blood", "test", "free_cast_test.blood", "--engine", "native", "--db", root / "native.db"],
            cwd=port, env=env, capture_output=True, text=True,
        )
        output = native.stdout + native.stderr
        self.assertEqual(native.returncode, 0, output[-2500:])
        self.assertIn("passed=11 failed=0 skipped=0 refused=0", output)

    def test_custom_output_uses_custom_impl(self):
        root, port, report = self.translate(NEGATIVE)
        items = {item["name"]: item for item in report["functions"]}
        self.assertIsNone(items["special"]["todo"])
        (port / "custom_test.blood").write_text("""namespace baport
test "custom NumCast implementation is preserved" {
    assert special(0u64).is_none()
    assert special(255u64).is_none()
}
""")
        env = dict(os.environ)
        env["BLOOD_NO_VERDICT_CACHE"] = "1"
        native = subprocess.run(
            ["blood", "test", "custom_test.blood", "--engine", "native", "--db", root / "native.db"],
            cwd=port, env=env, capture_output=True, text=True,
        )
        output = native.stdout + native.stderr
        self.assertEqual(native.returncode, 0, output)
        self.assertIn("passed=1 failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
