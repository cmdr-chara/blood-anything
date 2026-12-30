"""Dynamic enum Display delegation with control-flow variant constraints."""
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

DEP = r'''
use core::fmt;
#[derive(Clone,Copy)]
pub enum U { B(bool), N(u64), F(f64), Unit, Other(&'static str) }
impl fmt::Display for U {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            U::B(x) => write!(f, "bool{}", x),
            U::N(x) => write!(f, "num{}", x),
            U::F(x) => write!(f, "float{}", x),
            U::Unit => f.write_str("unit"),
            U::Other(s) => f.write_str(s),
        }
    }
}

pub trait Expected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result;
}
impl Expected for &str {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(self) }
}
impl fmt::Display for dyn Expected + '_ {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { Expected::fmt(self, f) }
}
pub trait MakeErr: Sized {
    fn custom<T: fmt::Display>(msg: T) -> Self;
    fn invalid(unexp: U, exp: &dyn Expected) -> Self;
}
'''

LIB = r'''
use core::fmt;
pub struct L(pub dynruledep::U);
impl fmt::Display for L {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            dynruledep::U::F(_x) => f.write_str("captured float"),
            dynruledep::U::Unit => f.write_str("null"),
            unexp => fmt::Display::fmt(&unexp, f),
        }
    }
}
pub struct H(pub dynruledep::U);
impl fmt::Display for H {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            dynruledep::U::F(x) if x > 0.0 => f.write_str("positive"),
            unexp => fmt::Display::fmt(&unexp, f),
        }
    }
}
pub fn render_bool(x: bool) -> String { format!("{}", L(dynruledep::U::B(x))) }
pub fn render_num(x: u64) -> String { format!("{}", L(dynruledep::U::N(x))) }
pub fn render_other() -> String { format!("{}", L(dynruledep::U::Other("fixed"))) }
pub fn render_guarded(e: dynruledep::U) -> String { format!("{}", H(e)) }

pub struct M(pub dynruledep::U);
impl fmt::Display for M {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            dynruledep::U::Unit => f.write_str("null"),
            dynruledep::U::F(x) => write!(f, "float{}", zmij::Buffer::new().format(x)),
            unexp => fmt::Display::fmt(&unexp, f),
        }
    }
}
pub struct E(pub String);
fn make_error(msg: String) -> E { E(msg) }
impl dynruledep::MakeErr for E {
    fn custom<T: fmt::Display>(msg: T) -> E { make_error(msg.to_string()) }
    fn invalid(unexp: dynruledep::U, exp: &dyn dynruledep::Expected) -> E {
        <E as dynruledep::MakeErr>::custom(format_args!(
            "invalid type: {}, expected {}", M(unexp), exp,
        ))
    }
}
pub fn render_invalid_bool(x: bool) -> String {
    <E as dynruledep::MakeErr>::invalid(dynruledep::U::B(x), &"tuple variant").0
}
pub fn render_invalid_num(x: u64) -> String {
    <E as dynruledep::MakeErr>::invalid(dynruledep::U::N(x), &"tuple variant").0
}
pub fn render_invalid_float(x: f64) -> String {
    <E as dynruledep::MakeErr>::invalid(dynruledep::U::F(x), &"tuple variant").0
}
pub fn render_invalid_other() -> String {
    <E as dynruledep::MakeErr>::invalid(dynruledep::U::Other("fixed"), &"tuple variant").0
}
pub fn invalid_dynamic(unexp: dynruledep::U, exp: &dyn dynruledep::Expected) -> String {
    <E as dynruledep::MakeErr>::invalid(unexp, exp).0
}
'''

MAIN = r'''
fn main() {
    println!("{}", dynprobe::L(dynruledep::U::B(true)));
    println!("{}", dynprobe::L(dynruledep::U::B(false)));
    println!("{}", dynprobe::L(dynruledep::U::N(42)));
    println!("{}", dynprobe::L(dynruledep::U::F(2.5)));
    println!("{}", dynprobe::L(dynruledep::U::Unit));
    println!("{}", dynprobe::L(dynruledep::U::Other("abc")));
    println!("{}", dynprobe::render_bool(true));
    println!("{}", dynprobe::render_num(u64::MAX));
    println!("{}", dynprobe::render_other());
    println!("{}", dynprobe::render_invalid_bool(true));
    println!("{}", dynprobe::render_invalid_num(42));
    println!("{}", dynprobe::render_invalid_float(2.5));
    println!("{}", dynprobe::render_invalid_other());
    println!("{}", dynprobe::invalid_dynamic(dynruledep::U::Unit, &"una città"));
    println!("{}", dynprobe::invalid_dynamic(dynruledep::U::F(2.5), &"numero"));
}
'''


def blood_string(text):
    return json.dumps(text, ensure_ascii=False)


@unittest.skipUnless(shutil.which("blood") and shutil.which("cargo"), "requires cargo and Blood")
class FormatDynamicDisplay(unittest.TestCase):
    def test_enum_constraints_prune_impossible_display_branches(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dep = root / "dep"
            crate = root / "crate"
            (dep / "src").mkdir(parents=True)
            (crate / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text('[package]\nname="dynruledep"\nversion="0.1.0"\nedition="2024"\n')
            (dep / "src/lib.rs").write_text(DEP)
            (crate / "Cargo.toml").write_text(
                '[package]\nname="dynprobe"\nversion="0.1.0"\nedition="2024"\n'
                '[dependencies]\ndynruledep={path="../dep"}\nzmij="1.0.23"\n'
            )
            (crate / "src/lib.rs").write_text(LIB)
            (crate / "src/main.rs").write_text(MAIN)

            oracle = subprocess.check_output(
                ["cargo", "+nightly-2026-10-01", "run", "--quiet"], cwd=crate, text=True
            ).splitlines()
            self.assertEqual(len(oracle), 15)
            self.assertEqual(oracle[0], "booltrue")
            self.assertEqual(oracle[3], "captured float")
            self.assertEqual(oracle[4], "null")

            port = root / "port"
            subprocess.run([*CLI, crate / "Cargo.toml", port], check=True, stdout=subprocess.PIPE)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"] if f["todo"]}
            self.assertIn("L_fmt", report["symbols"])
            self.assertIn("render_bool", report["symbols"])
            self.assertIn("render_num", report["symbols"])
            self.assertIn("render_other", report["symbols"])
            self.assertIn("render_invalid_bool", report["symbols"])
            self.assertIn("render_invalid_num", report["symbols"])
            self.assertIn("render_invalid_float", report["symbols"])
            self.assertIn("render_invalid_other", report["symbols"])
            self.assertIn("invalid_dynamic", report["symbols"])
            # The guarded F arm does not prove exclusion: the delegated impl can
            # still receive F, whose standard float formatting is not yet proven.
            self.assertIsNotNone(todos.get("H_fmt"))
            self.assertIsNotNone(todos.get("render_guarded"))

            cases = [
                ('.B { field0: true }', oracle[0]),
                ('.B { field0: false }', oracle[1]),
                ('.N { field0: 42u64 }', oracle[2]),
                ('.F { field0: 2.5 }', oracle[3]),
                ('.Unit', oracle[4]),
                ('.Other { field0: "abc" }', oracle[5]),
            ]
            lines = ["namespace baport", 'test "dynamic display constraints" {']
            for variant, expected in cases:
                lines.append(
                    "    assert L_fmt(L { field0: " + variant + " }) == " + blood_string(expected)
                )
            lines.extend([
                "    assert render_bool(true) == " + blood_string(oracle[6]),
                "    assert render_num(18446744073709551615u64) == " + blood_string(oracle[7]),
                "    assert render_other() == " + blood_string(oracle[8]),
                "    assert render_invalid_bool(true) == " + blood_string(oracle[9]),
                "    assert render_invalid_num(42u64) == " + blood_string(oracle[10]),
                "    assert render_invalid_float(2.5) == " + blood_string(oracle[11]),
                "    assert render_invalid_other() == " + blood_string(oracle[12]),
                '    let calls = 0u32',
                '    assert invalid_dynamic(.Unit, { () -> str => { calls += 1u32; "una città".clone() } }) == '
                + blood_string(oracle[13]),
                '    assert invalid_dynamic(.F { field0: 2.5 }, { () -> str => { calls += 1u32; "numero".clone() } }) == '
                + blood_string(oracle[14]),
                "    assert calls == 2u32",
                "}",
            ])
            (port / "behavior.blood").write_text("\n".join(lines) + "\n")

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port, env=env, text=True, capture_output=True,
            )
            self.assertEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])
            tested = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db"],
                cwd=port, env=env, text=True, capture_output=True,
            )
            self.assertEqual(tested.returncode, 0, tested.stdout + tested.stderr)
            self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", tested.stdout)


if __name__ == "__main__":
    unittest.main()
