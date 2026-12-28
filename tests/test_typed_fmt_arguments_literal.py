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


SOURCE = r'''
use std::fmt;

pub fn lit() -> fmt::Arguments<'static> { format_args!("hité🦀") }
pub fn empty() -> fmt::Arguments<'static> { format_args!("") }
pub fn as_str<'a>(args: fmt::Arguments<'a>) -> Option<&'static str> { args.as_str() }
pub fn message<'a>(args: fmt::Arguments<'a>) -> String { format!("{}", args) }
pub fn padded<'a>(args: fmt::Arguments<'a>) -> String { format!("{:>12}", args) }
pub fn debug<'a>(args: fmt::Arguments<'a>) -> String { format!("{:?}", args) }

#[derive(Debug)]
pub struct Fields<'a> {
    pub message: fmt::Arguments<'a>,
    pub detail: Option<fmt::Arguments<'a>>,
}

pub fn dynamic_hole(x: u32) -> Option<&'static str> {
    format_args!("{}", x).as_str()
}

pub struct Loud;
impl fmt::Display for Loud {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str("loud") }
}
pub fn custom_hole() -> Option<&'static str> {
    format_args!("{}", Loud).as_str()
}
pub fn spec_hole(x: u32) -> Option<&'static str> {
    format_args!("{:03}", x).as_str()
}
'''

ORACLE = r'''
fn main() {
    println!("lit={:?}", as_str(lit()));
    println!("empty={:?}", as_str(empty()));
    println!("message={}", message(lit()));
    println!("padded={}", padded(lit()));
    println!("debug={}", debug(lit()));
    println!("fields={:?}", Fields { message: lit(), detail: Some(empty()) });
    let n = 17;
    println!("dynamic={:?}", Fields { message: format_args!("x={n}"), detail: None });
}
'''


@unittest.skipUnless(installed(), "pinned rust toolchain or blood is unavailable")
class TypedFmtArgumentsLiteral(unittest.TestCase):
    def test_literal_arguments_as_str_and_display(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            oracle_src = root / "oracle.rs"
            oracle_src.write_text(SOURCE + ORACLE)
            oracle_bin = root / "oracle-bin"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle_src, "-o", oracle_bin],
                check=True,
            )
            oracle = subprocess.run([oracle_bin], check=True, capture_output=True, text=True).stdout
            values = dict(line.split("=", 1) for line in oracle.strip().splitlines())
            self.assertEqual(values["lit"], 'Some("hité🦀")')
            self.assertEqual(values["empty"], 'Some("")')
            self.assertEqual(values["message"], "hité🦀")
            self.assertEqual(values["padded"], "hité🦀")
            self.assertEqual(values["debug"], "hité🦀")

            src = root / "fmt_args.rs"
            src.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, src, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["lit", "empty", "as_str", "message", "padded", "debug"]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            for name in ["dynamic_hole", "custom_hole", "spec_hole"]:
                self.assertIsNotNone(items[name]["todo"], (name, items[name]["todo"]))

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])

            (port / "behavior.blood").write_text('''namespace baport

test "literal fmt arguments preserve as_str display and outer specs" {
    assert as_str(lit()) == Option<str>.Some("hité🦀")
    assert as_str(empty()) == Option<str>.Some("")
    assert message(lit()) == "hité🦀"
    assert padded(lit()) == "hité🦀"
    assert debug(lit()) == "hité🦀"
    let fields = Fields { message: lit(), detail: .Some(empty()) }
    assert Fields__a__fmt_debug(fields) == "EXPECTED_FIELDS"
    assert Fields__a__fmt_debug(fields) == "EXPECTED_FIELDS"
    let dynamic = Fields { message: BaFmtArguments { text: "x=17", literal: .None }, detail: .None }
    assert Fields__a__fmt_debug(dynamic) == "EXPECTED_DYNAMIC"
}
'''.replace("EXPECTED_FIELDS", values["fields"]).replace("EXPECTED_DYNAMIC", values["dynamic"]))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            self.assertIn("executed=1 passed=1", result.stdout + result.stderr)


    def test_external_dynamic_arguments_keep_none_literal_or_reject_as_str(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dep = root / "fmtdep"
            main = root / "fmtmain"
            (dep / "src").mkdir(parents=True)
            (main / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text('''[package]
name="fmtdep"
version="0.1.0"
edition="2021"
[lib]
path="src/lib.rs"
''')
            (dep / "src/lib.rs").write_text('''pub fn dynamic_as_str(len: usize) -> Option<&'static str> {
    format_args!("invalid {len}").as_str()
}
pub fn dynamic_text(len: usize) -> String {
    format_args!("invalid {len}").to_string()
}
''')
            (main / "Cargo.toml").write_text('''[package]
name="fmtmain"
version="0.1.0"
edition="2021"
[dependencies]
fmtdep={path="../fmtdep"}
[lib]
path="src/lib.rs"
''')
            (main / "src/lib.rs").write_text('''pub fn dyn_as(n: usize) -> Option<&'static str> { fmtdep::dynamic_as_str(n) }
pub fn dyn_text(n: usize) -> String { fmtdep::dynamic_text(n) }
''')
            (main / "src/main.rs").write_text('''fn main() {
    println!("as={:?}", fmtmain::dyn_as(7));
    println!("text={}", fmtmain::dyn_text(7));
}
''')
            oracle = subprocess.run(
                ["cargo", "+" + TOOLCHAIN, "run", "--offline", "--quiet", "--manifest-path", main / "Cargo.toml"],
                check=True,
                capture_output=True,
                text=True,
            ).stdout
            self.assertEqual(oracle, "as=None\ntext=invalid 7\n")

            port = root / "port"
            subprocess.run([*CLI, main / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["dyn_text"]["todo"])
            self.assertIsNotNone(items["dyn_as"]["todo"])
            blood = (port / "port.blood").read_text()
            self.assertIn("literal: Option<str>.None", blood)

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])

            (port / "behavior.blood").write_text('''namespace baport

test "external dynamic arguments render exact text" {
    assert dyn_text(7) == "invalid 7"
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            self.assertIn("executed=1 passed=1", result.stdout + result.stderr)


    def test_custom_fmt_write_piece_observation_is_a_rejected_counterexample(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dep = root / "fmtdep"
            main = root / "fmtmain"
            (dep / "src").mkdir(parents=True)
            (main / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text('''[package]
name="fmtdep"
version="0.1.0"
edition="2021"
[lib]
path="src/lib.rs"
''')
            (dep / "src/lib.rs").write_text('''use std::fmt;

pub struct Pieces { pub count: usize }
impl fmt::Write for Pieces {
    fn write_str(&mut self, _s: &str) -> fmt::Result {
        self.count += 1;
        Ok(())
    }
}
pub fn literal_pieces() -> usize {
    let mut w = Pieces { count: 0 };
    use std::fmt::Write as _;
    let _ = w.write_fmt(format_args!("abc"));
    w.count
}
pub fn dynamic_pieces(x: u32) -> usize {
    let mut w = Pieces { count: 0 };
    use std::fmt::Write as _;
    let _ = write!(w, "{}", format_args!("a{}b", x));
    w.count
}
''')
            (main / "Cargo.toml").write_text('''[package]
name="fmtmain"
version="0.1.0"
edition="2021"
[dependencies]
fmtdep={path="../fmtdep"}
[lib]
path="src/lib.rs"
''')
            (main / "src/lib.rs").write_text('''pub fn lit() -> usize { fmtdep::literal_pieces() }
pub fn dynp(x: u32) -> usize { fmtdep::dynamic_pieces(x) }
''')
            (main / "src/main.rs").write_text('''fn main() {
    println!("lit={} dyn={}", fmtmain::lit(), fmtmain::dynp(7));
}
''')
            oracle = subprocess.run(
                ["cargo", "+" + TOOLCHAIN, "run", "--offline", "--quiet", "--manifest-path", main / "Cargo.toml"],
                check=True,
                capture_output=True,
                text=True,
            ).stdout.strip()
            self.assertEqual(oracle, "lit=1 dyn=3")

            port = root / "port"
            subprocess.run([*CLI, main / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNotNone(items["lit"]["todo"])
            self.assertIsNotNone(items["dynp"]["todo"])
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])



    def test_repeated_observable_display_effects_are_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dep = root / "fmtdep"
            main = root / "fmtmain"
            (dep / "src").mkdir(parents=True)
            (main / "src").mkdir(parents=True)
            (dep / "Cargo.toml").write_text('''[package]
name="fmtdep"
version="0.1.0"
edition="2021"
[lib]
path="src/lib.rs"
''')
            (dep / "src/lib.rs").write_text('''use std::cell::Cell;
use std::fmt;

pub struct Pieces { pub count: usize }
impl fmt::Write for Pieces {
    fn write_str(&mut self, _s: &str) -> fmt::Result {
        self.count += 1;
        Ok(())
    }
}

pub struct Twice;
impl fmt::Display for Twice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("one")?;
        f.write_str("two")
    }
}
pub fn twice_pieces() -> usize {
    let mut w = Pieces { count: 0 };
    use std::fmt::Write as _;
    let _ = write!(w, "{}", Twice);
    w.count
}

pub struct Flip { pub hits: Cell<usize> }
impl fmt::Display for Flip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let hit = self.hits.get();
        self.hits.set(hit + 1);
        f.write_str(if hit == 0 { "first" } else { "later" })
    }
}
pub fn lazy_flip_twice() -> (usize, String, String) {
    let flip = Flip { hits: Cell::new(0) };
    let args = format_args!("{}", flip);
    let first = args.to_string();
    let second = args.to_string();
    (flip.hits.get(), first, second)
}
''')
            (main / "Cargo.toml").write_text('''[package]
name="fmtmain"
version="0.1.0"
edition="2021"
[dependencies]
fmtdep={path="../fmtdep"}
[lib]
path="src/lib.rs"
''')
            (main / "src/lib.rs").write_text('''pub fn pieces() -> usize { fmtdep::twice_pieces() }
pub fn lazy() -> (usize, String, String) { fmtdep::lazy_flip_twice() }
''')
            (main / "src/main.rs").write_text('''fn main() {
    println!("pieces={}", fmtmain::pieces());
    let (hits, first, second) = fmtmain::lazy();
    println!("lazy={hits},{first},{second}");
}
''')
            oracle = subprocess.run(
                ["cargo", "+" + TOOLCHAIN, "run", "--offline", "--quiet", "--manifest-path", main / "Cargo.toml"],
                check=True,
                capture_output=True,
                text=True,
            ).stdout
            self.assertEqual(oracle, "pieces=2\nlazy=2,first,later\n")

            port = root / "port"
            subprocess.run([*CLI, main / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNotNone(items["pieces"]["todo"])
            self.assertIsNotNone(items["lazy"]["todo"])
            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
