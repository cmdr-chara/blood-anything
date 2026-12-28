"""Two-crate append-only formatting through a cross-crate trait object.

serde's exact error shape: a dependency defines `Expected` as a blanket over
a visitor trait, builds errors through `format_args!` deferred Display, and
takes `&dyn Expected` across the crate boundary. The consumer crate only ever
coerces a concrete visitor, so machine inlining dissolves the trait object
and the append-only writes become plain byte construction. Native execution
must match the cargo oracle bit for bit, including the first-error text.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = "nightly-2026-10-01"

DEP = r'''
use core::fmt;

pub trait Visitor {
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result;
}

pub trait Expected {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result;
}

impl<T> Expected for T
where
    T: Visitor,
{
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.expecting(f)
    }
}

impl Expected for &str {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self)
    }
}

impl<'a> fmt::Display for dyn Expected + 'a {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        Expected::fmt(self, f)
    }
}

#[derive(Debug)]
pub struct Error(pub String);

impl Error {
    pub fn custom<T: fmt::Display>(msg: T) -> Self {
        Error(msg.to_string())
    }
    pub fn invalid_type(exp: &dyn Expected) -> Self {
        Error::custom(format_args!("invalid type, expected {}", exp))
    }
}

pub fn parse_with(unexp_bad: bool, exp: &dyn Expected) -> Result<u32, Error> {
    if unexp_bad {
        Err(Error::invalid_type(exp))
    } else {
        Ok(42)
    }
}
'''

LIB = r'''
use core::fmt;
use dep::{Error, Visitor};

pub struct NumberVisitor(pub u32);

impl Visitor for NumberVisitor {
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "number {}", self.0)
    }
}

pub struct SecondVisitor(pub u32);

impl Visitor for SecondVisitor {
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "other {}", self.0 * 10)
    }
}

pub fn deserialize_ok() -> u32 {
    dep::parse_with(false, &NumberVisitor(7)).unwrap_or(0)
}

pub fn deserialize_err() -> String {
    match dep::parse_with(true, &NumberVisitor(7)) {
        Ok(_) => "no error".to_string(),
        Err(Error(msg)) => msg,
    }
}

pub fn deserialize_err_second() -> String {
    match dep::parse_with(true, &SecondVisitor(5)) {
        Ok(_) => "no error".to_string(),
        Err(Error(msg)) => msg,
    }
}
'''

MAIN = r'''
fn main() {
    println!("{}", user::deserialize_ok());
    println!("{}", user::deserialize_err());
    println!("{}", user::deserialize_err_second());
}
'''


def installed():
    if not shutil.which("rustup") or not shutil.which("blood") or not shutil.which("cargo"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class FormatCrossCrateAppendOnly(unittest.TestCase):
    def test_deferred_display_error_text_matches_oracle(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            dep = root / "dep"
            use = root / "use"
            (dep / "src").mkdir(parents=True)
            (use / "src").mkdir(parents=True)
            (use / "examples").mkdir()
            (dep / "Cargo.toml").write_text(
                '[package]\nname="dep"\nversion="0.1.0"\nedition="2021"\n'
            )
            (dep / "src/lib.rs").write_text(DEP)
            (use / "Cargo.toml").write_text(
                '[package]\nname="user"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\ndep={path="../dep"}\n[workspace]\n'
            )
            (use / "src/lib.rs").write_text(LIB)
            (use / "examples/oracle.rs").write_text(MAIN)
            oracle = subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet", "--example", "oracle"],
                cwd=use, text=True,
            ).splitlines()
            self.assertEqual(len(oracle), 3)
            self.assertEqual(oracle[0], "42")
            self.assertEqual(oracle[1], "invalid type, expected number 7")
            self.assertEqual(oracle[2], "invalid type, expected other 50")

            port = root / "port"
            translated = subprocess.run(
                [*CLI, use / "Cargo.toml", port], text=True, capture_output=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f for f in report["functions"]}
            self.assertIsNone(functions["deserialize_ok"]["todo"], translated.stderr)
            self.assertIsNone(functions["deserialize_err"]["todo"])
            self.assertIsNone(functions["deserialize_err_second"]["todo"])

            (port / "fmt_test.blood").write_text(
                "namespace baport\n\n"
                'test "cross-crate append-only error text" {\n'
                "    assert deserialize_ok() == 42u32\n"
                "    assert deserialize_err() == " + json.dumps(oracle[1]) + "\n"
                "    assert deserialize_err_second() == " + json.dumps(oracle[2]) + "\n"
                "}\n"
            )
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port, env=env, text=True, capture_output=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, text=True, capture_output=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout)


if __name__ == "__main__":
    unittest.main()
