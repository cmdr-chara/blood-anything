import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class FunctionValues(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source: Path, output: Path, *flags):
        subprocess.run([*CLI, source, output, *flags], check=True)
        return json.loads((output / "translation.json").read_text())

    def test_fn_once_parameters_closures_captures_and_named_functions(self):
        source = self.root / "callbacks.rs"
        source.write_text("""
pub fn map_once<A, M, F>(x: A, f: F) -> M where F: FnOnce(A) -> M { f(x) }
pub fn call_ref<F>(x: u32, f: F) -> u32 where F: Fn(&u32) -> u32 { f(&x) }
fn double(x: u32) -> u32 { x.wrapping_mul(2) }
pub fn inline(x: u32) -> u32 { map_once(x, |v| v.wrapping_add(1)) }
pub fn captured(x: u32, base: u32) -> u32 { map_once(x, |v| v.wrapping_add(base)) }
pub fn named(x: u32) -> u32 { map_once(x, double) }
pub fn local(x: u32) -> u32 { let f = |v: u32| v.wrapping_add(3); map_once(x, f) }
pub fn reference(x: u32) -> u32 { call_ref(x, |v| v.wrapping_add(2)) }
pub fn tuple_output(x: u32) -> u32 {
    let pair: (u32, u32) = map_once(x, |v| (v, v.wrapping_add(4)));
    pair.0.wrapping_add(pair.1)
}
pub struct Token(pub u32);
fn token_value(token: Token) -> u32 { token.0 }
pub fn consume<T, F>(x: T, f: F) -> u32 where F: FnOnce(T) -> u32 { f(x) }
pub fn inline_token(token: Token) -> u32 { consume(token, |v| v.0) }
pub fn named_token(token: Token) -> u32 { consume(token, token_value) }
pub fn effect_index() -> u32 {
    let values = [10u32, 20u32];
    let mut i = 0usize;
    map_once(values[{ i += 1; i }], |v| v + i as u32)
}
""")
        out = self.root / "port"
        report = self.translate(source, out, "--verify", "--edges")
        items = {item["rust"]: item for item in report["functions"]}
        for name in ["map_once", "call_ref", "inline", "captured", "named", "local", "reference", "tuple_output", "consume", "inline_token", "named_token", "effect_index"]:
            self.assertIsNone(items[name]["todo"], name)
        self.assertCountEqual(
            report["verified_symbols"],
            ["inline", "captured", "named", "local", "reference", "tuple_output", "effect_index"],
        )
        self.assertEqual(report["verified_samples"], 224)
        (out / "function_test.blood").write_text("""
namespace baport
test "direct generic function values" {
    let base: u32 = 5
    assert map_once<u32, u32>(3u32, { (move x: u32) -> u32 => x + base }) == 8u32
    assert call_ref(4u32, { (x: u32) -> u32 => x * 2 }) == 8u32
    assert consume<Token>(Token { field0: 7u32 }, { (move v: Token) -> u32 => v.field0 }) == 7u32
    assert inline_token(Token { field0: 8u32 }) == 8u32
    assert named_token(Token { field0: 9u32 }) == 9u32
    assert effect_index() == 21u32
}
""")
        subprocess.run(["blood", "test"], cwd=out, check=True)

    def test_mutable_and_owned_closure_state(self):
        source = self.root / "limits.rs"
        source.write_text("""
pub fn map_once<A, M, F>(x: A, f: F) -> M where F: FnOnce(A) -> M { f(x) }
fn stateful(mut f: impl FnMut(i32) -> i32) -> i32 { f(1) + f(2) }
pub fn mutable_capture(x: u32) -> u32 {
    let mut n = 1u32;
    map_once(x, |v| { n = n.wrapping_add(v); n })
}
pub fn owned_capture(x: u32) -> u32 {
    let owned = vec![1u32, x];
    map_once(x, move |v| v.wrapping_add(owned[0]))
}
pub fn result_question(x: u32) -> Result<u32, u32> {
    map_once(x, |v| {
        let y = if v == 0 { Err(1u32) } else { Ok(v) }?;
        Ok(y.wrapping_add(1))
    })
}
""")
        report = self.translate(source, self.root / "limits_port", "--verify", "--edges")
        items = {item["rust"]: item for item in report["functions"]}
        self.assertIsNone(items["map_once"]["todo"])
        self.assertIsNone(items["stateful"]["todo"])
        self.assertIsNone(items["mutable_capture"]["todo"])
        self.assertIn("mutable_capture", report["verified_symbols"])
        self.assertIn("unsupported closure capture", items["owned_capture"]["todo"])
        self.assertIn("try operator in function closure", items["result_question"]["todo"])

    def test_result_returning_function_parameter(self):
        source = self.root / "fallible.rs"
        source.write_text("""
fn pick(n: u32) -> Result<u32, u32> { if n > 5 { Err(n) } else { Ok(n) } }
pub fn apply<F: Fn(u32) -> Result<u32, u32>>(f: F, x: u32) -> Result<u32, u32> { Ok(f(x)? + 1) }
pub fn results(x: u32) -> u32 { match apply(|v| pick(v), x) { Ok(v) => v, Err(e) => e } }
""")
        out = self.root / "fallible_port"
        report = self.translate(source, out, "--verify", "--edges")
        items = {item["rust"]: item for item in report["functions"]}
        self.assertIsNone(items["apply"]["todo"])
        self.assertIsNone(items["results"]["todo"])
        self.assertEqual(report["verified_symbols"], ["results"])
        self.assertEqual(report["verified_samples"], 32)
        (out / "fallible_test.blood").write_text("""
namespace baport
test "Fn returns a Result value before propagation" {
    let ok = try apply({ (x: u32) -> std.Result<u32, u32> => std.Result<u32, u32>.Ok(x) }, 5u32)
    assert match ok { .Ok(n) => n == 6u32, .Err(_) => false }
    let err = try apply({ (x: u32) -> std.Result<u32, u32> => std.Result<u32, u32>.Err(x) }, 6u32)
    assert match err { .Ok(_) => false, .Err(e) => e.value == 6u32 }
}
""")
        check = subprocess.check_output(
            ["blood", "check", "--json", "--all-errors", "--db", self.root / "check.db"], cwd=out,
        )
        self.assertEqual(json.loads(check)["diagnostics"], [])
        native = subprocess.check_output(
            ["blood", "test", "--engine", "native", "--db", self.root / "native.db"],
            cwd=out, text=True, stderr=subprocess.STDOUT,
            env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
        )
        self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native)
