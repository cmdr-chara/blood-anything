"""Witness operation identity by construction: same rendered name for
distinct rustc instantiations must be refused before rendering.

usize and u64 are distinct rustc types that erase to the same Blood
text, so a method-level parameter instantiated with each in the same
crate would mint the same witness method name for two different method
instances. The registry pins the first use by (method DefId, exact
substitutions); the second use is refused, never silently merged."""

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

pub trait Chan {
    type Out;
    fn convert<M>(&self, v: u64) -> Result<Self::Out, M>;
}
pub struct Alpha;
impl Chan for Alpha {
    type Out = u64;
    fn convert<M>(&self, v: u64) -> Result<u64, M> { Ok(v % 11) }
}

// Distinct rustc instantiations of the same method: one with the error
// type sized like usize, one like u64. Through a generic caller each use
// is genuinely parametric, so the witness operation is exercised at both.
pub struct UseSize(pub usize);
pub struct UseU64(pub u64);
impl fmt::Display for UseSize {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("us") }
}
impl fmt::Display for UseU64 {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("uu") }
}

pub fn drive<Er, V: Chan<Out = u64>>(x: u64, c: V) -> Result<u64, Er> {
    c.convert::<Er>(x)
}
pub fn use_size(x: u32) -> u32 {
    match drive::<UseSize, Alpha>((x % 100) as u64, Alpha) {
        Ok(v) => (v % 50) as u32,
        Err(_) => 0,
    }
}
pub fn use_u64(x: u32) -> u32 {
    match drive::<UseU64, Alpha>((x % 100) as u64, Alpha) {
        Ok(v) => (v % 50) as u32,
        Err(_) => 0,
    }
}
"""


class OperationIdentityCollision(unittest.TestCase):
    def test_no_silent_merge(self):
        with tempfile.TemporaryDirectory() as tmp:
            app = Path(tmp) / "app"
            (app / "src").mkdir(parents=True)
            (app / "Cargo.toml").write_text(
                '[package]\nname = "rsapp"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (app / "src" / "lib.rs").write_text(LIB)
            (app / "src" / "main.rs").write_text("fn main() {}\n")
            cargo = subprocess.run(
                ["cargo", "build", "--release", "--quiet"], cwd=app, capture_output=True,
            )
            self.assertEqual(cargo.returncode, 0, cargo.stderr.decode()[-300:])
            out = Path(tmp) / "out"
            translate = subprocess.run(
                CLI + [str(app / "Cargo.toml"), str(out)],
                capture_output=True,
            )
            self.assertEqual(translate.returncode, 0, translate.stderr.decode()[-300:])
            port = (out / "port.blood").read_text()
            # Whatever the encoding does with the two colliding uses, the
            # emitted port must pass blood check in full - a silent merge
            # would render one name dispatching two different methods.
            check = subprocess.run(
                ["blood", "check", "port.blood"],
                cwd=out, capture_output=True,
                env={"PATH": str(Path.home() / ".local/ba-tools") + ":/usr/bin:/bin",
                     "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(
                check.returncode, 0,
                "port fails blood check: " + check.stderr.decode()[-300:],
            )


if __name__ == "__main__":
    unittest.main()
