"""A closed tag can exclude an unsupported formatter in a different arm."""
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

DEPENDENCY = """
use std::fmt::{self, Display, Formatter};
pub trait Hint {
    fn explain(&self, out: &mut Formatter) -> fmt::Result;
}
impl Hint for &str {
    fn explain(&self, out: &mut Formatter) -> fmt::Result { out.write_str(self) }
}
impl Display for dyn Hint + '_ {
    fn fmt(&self, out: &mut Formatter) -> fmt::Result { Hint::explain(self, out) }
}
#[repr(i16)]
#[derive(Clone, Copy)]
pub enum Tag { Text = -7, Empty = 81, Trap = 123, Decimal(f64) }
impl Display for Tag {
    fn fmt(&self, out: &mut Formatter) -> fmt::Result {
        match *self {
            Self::Text => out.write_str("words"),
            Self::Empty => out.write_str("empty"),
            Self::Trap => panic!("observable"),
            Self::Decimal(n) => write!(out, "{n}"),
        }
    }
}
"""

SOURCE = """
use std::fmt::{self, Display, Formatter};
use evidence::{Tag, Hint};
struct Label(Tag);
impl Display for Label {
    fn fmt(&self, out: &mut Formatter) -> fmt::Result {
        match self.0 {
            Tag::Empty => out.write_str("none"),
            Tag::Decimal(n) => write!(out, "{n:.8}"),
            other => Display::fmt(&other, out),
        }
    }
}
fn finish(mut text: String) -> String {
    text.push_str("!");
    text
}
pub fn emit<T: Display>(value: T) -> String { finish(value.to_string()) }
pub fn direct() -> String { emit("plain") }
fn describe(tag: Tag, hint: &dyn Hint) -> String {
    emit(format_args!("{} / {}", Label(tag), hint))
}
pub fn delegated() -> String { describe(Tag::Text, &"α") }
pub fn overridden() -> String { describe(Tag::Empty, &"β") }
pub fn caller() -> String { delegated() }
pub fn dynamic(tag: Tag) -> String { describe(tag, &"δ") }
pub fn decimal() -> String { describe(Tag::Decimal(0.125), &"δ") }
pub fn trap() -> String { describe(Tag::Trap, &"δ") }
pub fn effectful() -> String {
    describe(Tag::Text, &{ let _ = std::process::id(); "effect" })
}
"""


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup"), "requires native Blood")
class MirVariantDisplay(unittest.TestCase):
    def test_closed_discriminant(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name, source in (("evidence", DEPENDENCY), ("app", SOURCE)):
                dest = root / name
                (dest / "src").mkdir(parents=True)
                (dest / "src/lib.rs").write_text(source)
                manifest = f'[package]\nname="{name}"\nversion="0.1.0"\nedition="2021"\n'
                if name == "app":
                    manifest += '[dependencies]\nevidence={path="../evidence"}\n'
                (dest / "Cargo.toml").write_text(manifest)
            app = root / "app"
            port = root / "port"
            subprocess.run([*CLI, app / "Cargo.toml", port], check=True, stdout=subprocess.PIPE)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("delegated", "overridden", "caller"):
                self.assertIsNone(todos[name], name)
            for name in ("dynamic", "decimal", "trap", "effectful"):
                self.assertTrue(todos[name], name)

            (app / "src/main.rs").write_text("""
fn main() {
    println!("{}", app::emit("plain"));
    for case in [app::direct, app::delegated, app::overridden, app::caller] {
        println!("{}", case());
    }
}
""")
            lines = subprocess.check_output(
                ["cargo", "+nightly-2026-10-01", "run", "--quiet"], cwd=app, text=True,
            ).splitlines()
            tests = ["namespace baport"]
            calls = ('emit<str>(move "plain")', "direct()", "delegated()", "overridden()", "caller()")
            for i, (call, expected) in enumerate(zip(calls, lines, strict=True)):
                tests.append(f'test "display {i}" {{ assert {call} == "{expected}" }}')
            (port / "tag_test.blood").write_text("\n".join(tests))
            native = subprocess.run(
                ["blood", "test", "--engine", "native"], cwd=port,
                env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), text=True, capture_output=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output)
            self.assertIn("executed=5 passed=5 failed=0", output, output)
