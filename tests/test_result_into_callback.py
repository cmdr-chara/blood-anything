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
class ResultIntoCallback(unittest.TestCase):
    def test_map_into_conversion_identity_and_error(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "input.rs"
            source.write_text(r"""pub enum A { X(u64), Y(String) }
pub enum B { X(u64), Y(String) }
impl From<A> for B {
    fn from(value: A) -> Self {
        match value { A::X(x) => B::X(x), A::Y(y) => B::Y(y) }
    }
}
pub fn convert(r: Result<A, u32>) -> Result<B, u32> {
    r.map(Into::into)
}
pub fn identity(r: Result<Vec<String>, u32>) -> Result<Vec<String>, u32> {
    r.map(Into::into)
}
pub fn generic<T, U>(r: Result<T, u32>) -> Result<U, u32>
where
    U: From<T>,
{
    r.map(Into::into)
}
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["convert"]["todo"])
            self.assertIsNone(items["identity"]["todo"])
            self.assertEqual(items["generic"]["todo"], "iterator callback is not a closure")

            (port / "direct_test.blood").write_text("""namespace baport

test "map into converts affine payload once" {
    assert match (try convert(std.Result<A, u32>.Ok(A.Y { field0: "keep" }))) {
        .Ok(.Y { field0: text }) => text == "keep",
        _ => false,
    }
    assert match (try convert(std.Result<A, u32>.Ok(A.X { field0: 7 }))) {
        .Ok(.X { field0: n }) => n == 7,
        _ => false,
    }
}

test "map into error passes through" {
    assert match (try convert(std.Result<A, u32>.Err(41u32))) {
        .Err(error) => error.value == 41,
        _ => false,
    }
}

test "reflexive map into is identity" {
    assert match (try identity(std.Result<Vec<str>, u32>.Ok(["a", "b"]))) {
        .Ok(values) => values.len() == 2 && values[0] == "a" && values[1] == "b",
        .Err(_) => false,
    }
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "direct_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=3", runtime.stdout + runtime.stderr)
            self.assertIn("passed=3", runtime.stdout + runtime.stderr)

            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + r"""
fn main() {
    println!("{:?}", convert(Ok(A::Y("keep".into()))).ok().map(|v| match v { B::X(n) => n.to_string(), B::Y(s) => s }));
    println!("{:?}", convert::<_, u32>(Err(41)).err());
    println!("{}", identity(Ok(vec!["a".into(), "b".into()])).unwrap().concat());
}
""")
            # enum debug is not derived; use explicit printable shapes instead.
            oracle.write_text(source.read_text() + r"""
fn main() {
    match convert(Ok(A::Y("keep".into()))) { Ok(B::Y(s)) => println!("ok {s}"), _ => println!("bad") }
    match convert(Err(41u32)) { Err(e) => println!("err {e}"), _ => println!("bad") }
    println!("{}", identity(Ok(vec!["a".into(), "b".into()])).unwrap().concat());
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            output = subprocess.check_output([binary], text=True)
            self.assertEqual(output, "ok keep\nerr 41\nab\n")
