"""Static trait methods used as function values."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_unsafe_function_bodies import CLI, TOOLCHAIN, installed


SOURCE = r'''
pub struct Owned { value: u8 }
pub trait Clamp<T> { fn clamp(x: T) -> Self; }
impl Clamp<i32> for u8 {
    fn clamp(x: i32) -> Self {
        if x < 0 { 0 } else if x > 255 { 255 } else { x as u8 }
    }
}
fn apply<S, F: FnMut(i32) -> S>(mut f: F) -> S { f(300) }
pub fn pass<S: Clamp<i32>>() -> S { apply(S::clamp) }
pub fn caller() -> u8 { pass::<u8>() }

pub fn map_values<From: Copy, Into: Copy + Clamp<From>>(input: &[From]) -> Vec<Into> {
    let f = <Into as Clamp<From>>::clamp;
    input.iter().copied().map(f).collect()
}
pub fn map_direct<From: Copy, Into: Copy + Clamp<From>>(input: &[From]) -> Vec<Into> {
    input.iter().copied().map(<Into as Clamp<From>>::clamp).collect()
}
pub fn caller_map() -> Vec<u8> { map_values::<i32, u8>(&[-1, 300, 7]) }

pub trait Eat { fn eat(x: Owned) -> Self; }
impl Eat for u8 {
    fn eat(x: Owned) -> Self { x.value }
}
fn apply_owned<S, F: FnMut(Owned) -> S>(mut f: F) -> S { f(Owned { value: 7 }) }
pub fn pass_owned<S: Eat>() -> S { apply_owned(S::eat) }
pub fn caller_owned() -> u8 { pass_owned::<u8>() }
'''

NEGATIVE = r'''
pub trait Choose { fn choose<T: Copy>(x: T) -> Self; }
impl Choose for u8 {
    fn choose<T: Copy>(_x: T) -> Self { 9 }
}
fn apply<S, F: FnMut(u8) -> S>(mut f: F) -> S { f(1) }
pub fn pass<S: Choose>() -> S { apply(S::choose) }
'''


@unittest.skipUnless(installed(), "requires Blood and pinned rustc")
class StaticTraitFunctionValue(unittest.TestCase):
    def translate(self, root, source):
        fixture = root / "fixture.rs"
        fixture.write_text(source)
        port = root / "port"
        subprocess.run([*CLI, fixture, port], check=True)
        return port, json.loads((port / "translation.json").read_text())

    def test_direct_generic_specialization_and_caller_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, report = self.translate(root, SOURCE)
            self.assertEqual(report["blocked"], 0, [f for f in report["functions"] if f["todo"]])
            oracle = root / "oracle.rs"
            oracle.write_text(SOURCE + r'''
fn main() {
    println!("clamp:{}", caller());
    println!("owned:{}", caller_owned());
    println!("map:{:?}", caller_map());
}
''')
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", oracle, "-o", root / "oracle"],
                check=True,
            )
            rows = dict(
                line.split(":", 1)
                for line in subprocess.check_output([root / "oracle"], text=True).splitlines()
            )
            mapped = ", ".join(
                f"{value}u8" for value in rows["map"].strip("[]").split(", ")
            )
            # Clamp has an extra trait type parameter. Like other generic
            # traits, this package supplies that concrete witness manually;
            # the non-generic Eat row is emitted by the translator.
            with (port / "port.blood").open("a") as output:
                output.write("""
impl BaTrait_Clamp<i32> for u8 {
    fn clamp_T(move x: i32) -> Self { u8_clamp(x) }
}
""")
            (port / "static_trait_test.blood").write_text(f"""namespace baport
test "static trait function values" {{
    assert pass<u8>() == {rows['clamp']}u8
    assert pass__u8() == {rows['clamp']}u8
    assert caller() == {rows['clamp']}u8
    assert pass_owned<u8>() == {rows['owned']}u8
    assert pass_owned__u8() == {rows['owned']}u8
    assert caller_owned() == {rows['owned']}u8
    assert map_values<i32,u8>([-1i32,300i32,7i32]) == [{mapped}]
    assert map_values__i32_u8([-1i32,300i32,7i32]) == [{mapped}]
    assert map_direct<i32,u8>([-1i32,300i32,7i32]) == [{mapped}]
    assert caller_map() == [{mapped}]
}}
""")
            env = dict(os.environ)
            env["BLOOD_NO_VERDICT_CACHE"] = "1"
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "static_trait_test.blood", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2000:])
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

    def test_generic_static_method_stays_conservative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            _, report = self.translate(root, NEGATIVE)
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["pass"]["todo"], "unsupported function callback")
