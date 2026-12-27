"""Differential proof for the handwritten JSON number hash body."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
JSON = Path(os.environ.get("BLOOD_ANYTHING_SERDE_JSON", ROOT.parent / "clones/json"))

U64MAX = (1 << 64) - 1
UINTS = [0, 5, U64MAX]
INTS = [-1, -7, -(1 << 63)]
FLOATS = [0.0, -0.0, 1.5, 5e-324]

PROBE = r"""
use std::hash::{Hash, Hasher};

#[derive(Default)]
struct Rec {
    unsigned: Vec<u64>,
    signed: Vec<i64>,
}
impl Hasher for Rec {
    fn finish(&self) -> u64 { 0 }
    fn write(&mut self, bytes: &[u8]) { panic!("unexpected bytes {bytes:?}") }
    fn write_u64(&mut self, value: u64) { self.unsigned.push(value) }
    fn write_i64(&mut self, value: i64) { self.signed.push(value) }
}
fn show(number: Number) {
    let mut rec = Rec::default();
    number.hash(&mut rec);
    match (rec.unsigned.as_slice(), rec.signed.as_slice()) {
        ([value], []) => println!("u{value}"),
        ([], [value]) => println!("i{value}"),
        other => panic!("unexpected events {other:?}"),
    }
}
#[doc(hidden)]
pub fn probe() {
    for value in [0u64, 5, u64::MAX] { show(Number::from(value)); }
    for value in [-1i64, -7, i64::MIN] { show(Number::from(value)); }
    for value in [0.0, -0.0, 1.5, 5e-324] { show(Number::from_f64(value).unwrap()); }
}
"""


def oracle(root):
    shutil.copytree(JSON / "src", root / "src")
    for name in ("Cargo.toml", "Cargo.lock", "build.rs"):
        if (JSON / name).is_file():
            shutil.copy2(JSON / name, root / name)
    with (root / "src/lib.rs").open("a") as lib:
        lib.write("\nuse serde_json::Number;\n" + PROBE)
    (root / "src/main.rs").write_text("fn main() { serde_json::probe(); }\n")
    return subprocess.check_output(
        ["cargo", "+nightly-2026-10-01", "run", "--quiet", "--bin", "serde_json"],
        cwd=root, text=True,
    ).splitlines()


@unittest.skipUnless((JSON / "Cargo.toml").is_file() and shutil.which("blood"),
                     "requires pinned serde_json and native Blood")
class JsonNumberHash(unittest.TestCase):
    def test_hash(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc",
                 JSON / "Cargo.toml", port], check=True, stdout=subprocess.PIPE,
            )
            expected = oracle(root)
            self.assertEqual(len(expected), len(UINTS) + len(INTS) + len(FLOATS))
            parts = ["""
namespace baport

struct Rec { unsigned: Option<u64>, signed: Option<i64> }
impl BaTrait_core_hash_Hasher for Rec {
    fn write_i64(mut arg0: Rec, arg1: i64) -> () { arg0.signed = .Some(arg1) }
    fn write_u64(mut arg0: Rec, arg1: u64) -> () { arg0.unsigned = .Some(arg1) }
}
struct Rec2 { unsigned: Option<u64>, signed: Option<i64> }
impl BaTrait_core_hash_Hasher for Rec2 {
    fn write_i64(mut arg0: Rec2, arg1: i64) -> () { arg0.signed = .Some(arg1) }
    fn write_u64(mut arg0: Rec2, arg1: u64) -> () { arg0.unsigned = .Some(arg1) }
}
"""]
            cases = []
            cases += [("pos", f"N.PosInt {{ field0: {v}u64 }}") for v in UINTS]
            cases += [("neg", f"N.NegInt {{ field0: {v}i64 }}") for v in INTS]
            cases += [("float", f"N.Float {{ field0: {v}f64 }}") for v in FLOATS]
            for index, ((kind, value), event) in enumerate(zip(cases, expected, strict=True)):
                channel, digits = event[0], event[1:]
                want_u = digits if channel == "u" else None
                want_i = digits if channel == "i" else None
                assert_u = f"assert h.unsigned == .Some({want_u}u64)" if want_u is not None else "assert h.unsigned == .None"
                assert_i = f"assert h.signed == .Some({want_i}i64)" if want_i is not None else "assert h.signed == .None"
                parts.append(f"""
test "number hash {index} {kind}" {{
    let h = Rec {{ unsigned: .None, signed: .None }}
    number__N_hash<Rec>({value}, mut h)
    {assert_u}
    {assert_i}
}}
test "number hash second witness {index} {kind}" {{
    let h = Rec2 {{ unsigned: .None, signed: .None }}
    number__N_hash<Rec2>({value}, mut h)
    {assert_u}
    {assert_i}
}}
""")
            (port / "number_hash_test.blood").write_text("\n".join(parts))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            output = ""
            for command in (["check", "--json", "--all-errors"], ["test", "--engine", "native"]):
                run = subprocess.run(["blood", *command], cwd=port, env=env,
                                     text=True, capture_output=True)
                output = run.stdout + run.stderr
                self.assertEqual(run.returncode, 0, output)
                if command[0] == "check":
                    self.assertTrue(json.loads(run.stdout)["ok"], output)
            count = 2 * len(cases)
            self.assertIn(f"executed={count} passed={count} failed=0", output, output)
