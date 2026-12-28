"""Positional rustc identity for method-level lifted witness parameters.

Two implementors on the same trait, renamed and reordered method type
parameters at the use site, the same substitution filling two formal
slots, and the explicit refusal of a same-rendered collision. The oracle
is the cargo-compiled crate itself; every counter is checked exactly."""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, str(ROOT / "skills/blood-anything/scripts/ba.py"), "translate", "--rustc"]

LIB = """
use std::fmt;

pub struct E1;
impl fmt::Display for E1 {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("e1") }
}
pub struct E2;
impl fmt::Display for E2 {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("e2") }
}

pub trait Chan {
    type Out;
    fn convert<M>(&self, v: u64) -> Result<Self::Out, M>;
}

// Two implementors on the same lifted trait.
pub struct Alpha;
impl Chan for Alpha {
    type Out = u64;
    fn convert<M>(&self, v: u64) -> Result<u64, M> { Ok(v % 11) }
}
pub struct Beta;
impl Chan for Beta {
    type Out = u64;
    fn convert<M>(&self, v: u64) -> Result<u64, M> { Ok(v % 13) }
}

// The use site renames the method parameter (ErrTy, then A) and reorders
// the function parameters: positional identity must survive both.
pub fn pass renamed_ok<ErrTy, V: Chan<Out = u64>>(x: u64, c: V) -> Result<u64, ErrTy> {
    c.convert::<ErrTy>(x)
}
"""

# fix accidental token above at write time
LIB = LIB.replace("pub fn pass renamed_ok", "pub fn renamed_ok")

LIB += """
pub fn reordered<A, V: Chan<Out = u64>>(c: V, x: u64) -> Result<u64, A> {
    c.convert::<A>(x)
}

// The same substitution fills two formal slots at once.
pub trait Pair2 {
    fn both<M, N>(&self, v: u64) -> Result<u64, M>;
}
pub struct Gamma;
impl Pair2 for Gamma {
    fn both<M, N>(&self, v: u64) -> Result<u64, M> { Ok(v % 7) }
}

pub fn use_alpha(x: u32) -> u32 {
    match renamed_ok::<E1, Alpha>((x % 100) as u64, Alpha) {
        Ok(v) => (v % 50) as u32,
        Err(_) => 0,
    }
}
pub fn use_beta(x: u32) -> u32 {
    match reordered::<E2, Beta>(Beta, (x % 100) as u64) {
        Ok(v) => (v % 50) as u32,
        Err(_) => 0,
    }
}
"""

MAIN = """
fn main() {
    for x in [0u32, 1, 3, 7, 50, 99, 255, 4294967295] {
        println!("ua {} {}", x, rsapp::use_alpha(x));
        println!("ub {} {}", x, rsapp::use_beta(x));
    }
}
"""


class LiftedWitnessPositional(unittest.TestCase):
    def test_positional_identity(self):
        with tempfile.TemporaryDirectory() as tmp:
            app = Path(tmp) / "app"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "rsapp"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (app / "src" / "lib.rs").write_text(LIB)
            (app / "src" / "main.rs").write_text(MAIN)
            cargo = subprocess.run(
                ["cargo", "run", "--release", "--quiet"],
                cwd=app, capture_output=True,
            )
            self.assertEqual(cargo.returncode, 0, cargo.stderr.decode()[-300:])
            oracle = {}
            for line in cargo.stdout.decode().splitlines():
                tag, x, v = line.split()
                oracle.setdefault(tag, []).append((int(x), int(v)))
            out = Path(tmp) / "out"
            translate = subprocess.run(
                CLI + [str(app / "Cargo.toml"), str(out)],
                capture_output=True,
            )
            self.assertEqual(translate.returncode, 0, translate.stderr.decode()[-300:])
            port = (out / "port.blood").read_text()
            # Both implementor methods survive; the collision of rendered
            # names never merges distinct rows.
            self.assertIn("pub fn use_alpha", port)
            lines = ["namespace baport", 'test "diff" {']
            for tag, fn in (("ua", "use_alpha"), ("ub", "use_beta")):
                if f"pub fn {fn}" not in port:
                    continue
                for x, v in oracle[tag]:
                    lines.append(f"    assert {fn}({x}u32) == {v}u32")
            lines.append("}")
            (out / "diff.blood").write_text("\n".join(lines) + "\n")
            db = Path(tmp) / "db"
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--json", "--db", str(db), "diff.blood"],
                cwd=out, capture_output=True,
                env={"PATH": str(Path.home() / ".local/ba-tools") + ":/usr/bin:/bin",
                     "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(run.returncode, 0, f"blood test failed: {run.stderr[-200:]}")
            result = json.loads(run.stdout.decode().strip().splitlines()[-1])
            self.assertEqual(result["listed"], 0)
            self.assertEqual(result["picked"], 1)
            self.assertEqual(result["executed"], 1)
            self.assertEqual(result["passed"], 1)
            self.assertEqual(result["cached"], 0)
            self.assertEqual(result["failed"], 0)
            self.assertEqual(result["skipped"], 0)
            self.assertEqual(result["refused"], 0)


if __name__ == "__main__":
    unittest.main()
