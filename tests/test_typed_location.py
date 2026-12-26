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


def blood_string(text: str) -> str:
    return '"' + text.replace('\\', '\\\\').replace('"', '\\"') + '"'


SOURCE = r'''
use std::panic::Location;

pub fn file(location: &Location<'_>) -> String { location.file().to_string() }
pub fn line(location: &Location<'_>) -> u32 { location.line() }
pub fn column(location: &Location<'_>) -> u32 { location.column() }
pub fn caller() -> &'static Location<'static> { Location::caller() }

#[track_caller]
pub fn tracked() -> &'static Location<'static> { Location::caller() }

pub fn direct() -> &'static Location<'static> { tracked() }

#[track_caller]
pub fn outer() -> &'static Location<'static> { tracked() }

pub fn direct_outer() -> &'static Location<'static> { outer() }

pub fn closure_boundary() -> &'static Location<'static> {
    let f = || tracked();
    f()
}

macro_rules! inner_call_tracked {
    () => { tracked() };
}

macro_rules! outer_call_tracked {
    () => { inner_call_tracked!() };
}

pub fn nested_macro() -> &'static Location<'static> {
    outer_call_tracked!()
}

pub fn unicode_column() -> &'static Location<'static> { /* 💥💥 */ tracked() }

#[track_caller]
pub fn tracked_generic<T>(_value: T) -> &'static Location<'static> {
    Location::caller()
}

pub fn direct_generic() -> &'static Location<'static> {
    tracked_generic(7u8)
}

pub struct Probe;

impl Probe {
    #[track_caller]
    pub fn associated() -> &'static Location<'static> { Location::caller() }

    pub fn direct_assoc() -> &'static Location<'static> { Self::associated() }

    #[track_caller]
    pub fn outer_assoc() -> &'static Location<'static> { Self::associated() }
}
'''

ORACLE_MAIN = r'''
fn print_location(label: &str, location: &Location<'_>) {
    println!("{}|{}|{}|{}", label, location.file(), location.line(), location.column());
}

fn main() {
    print_location("caller", caller());
    print_location("direct", direct());
    print_location("direct_outer", direct_outer());
    print_location("closure", closure_boundary());
    print_location("nested_macro", nested_macro());
    print_location("unicode", unicode_column());
    print_location("direct_generic", direct_generic());
    print_location("assoc_direct", Probe::direct_assoc());
}
'''

INDIRECT_SOURCE = r'''
use std::panic::Location;

#[track_caller]
pub fn tracked() -> &'static Location<'static> { Location::caller() }

pub fn as_value() -> &'static Location<'static> {
    let f: fn() -> &'static Location<'static> = tracked;
    f()
}

pub fn use_it(f: fn() -> &'static Location<'static>) -> &'static Location<'static> { f() }
pub fn pass() -> &'static Location<'static> { use_it(tracked) }
'''

TRAIT_SOURCE = r'''
use std::panic::Location;

pub trait TrackedLocation {
    #[track_caller]
    fn get(&self) -> &'static Location<'static>;
}

pub struct S;

impl TrackedLocation for S {
    #[track_caller]
    fn get(&self) -> &'static Location<'static> { Location::caller() }
}

pub fn generic<T: TrackedLocation>(x: &T) -> &'static Location<'static> { x.get() }
pub fn direct() -> &'static Location<'static> { generic(&S) }
'''


@unittest.skipUnless(installed(), "pinned rust toolchain or blood is unavailable")
class TypedLocation(unittest.TestCase):
    def translate(self, root: Path, source: str, name: str = "location.rs"):
        src = root / name
        src.write_text(source)
        port = root / (src.stem + "-port")
        subprocess.run([*CLI, src, port], check=True)
        report = json.loads((port / "translation.json").read_text())
        return src, port, report

    def test_track_caller_locations_match_rust(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src, port, report = self.translate(root, SOURCE)
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "file",
                "line",
                "column",
                "caller",
                "tracked",
                "direct",
                "outer",
                "direct_outer",
                "closure_boundary",
                "nested_macro",
                "unicode_column",
                "tracked_generic",
                "direct_generic",
                "Probe_associated",
                "Probe_direct_assoc",
                "Probe_outer_assoc",
            ]:
                self.assertIsNone(items[name]["todo"], (name, items[name]["todo"]))
            instances = {item["name"]: item for item in report["instances"]}
            self.assertIsNone(instances["tracked_generic__u8"]["todo"])

            checked = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertTrue(json.loads(checked.stdout)["ok"])
            self.assertEqual(json.loads(checked.stdout)["diagnostics"], [])

            # Compile the oracle from the same path after translating. Appending
            # main preserves every original line while making the rustc file!
            # string identical to the one embedded by the translator.
            src.write_text(SOURCE + ORACLE_MAIN)
            oracle_bin = root / "oracle-bin"
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", src, "-o", oracle_bin],
                check=True,
            )
            oracle = subprocess.run([oracle_bin], check=True, capture_output=True, text=True).stdout
            values = {}
            for output_line in oracle.strip().splitlines():
                label, file, line_no, column = output_line.rsplit("|", 3)
                values[label] = (file, line_no, column)
            self.assertEqual(values["caller"][0], str(src))

            assertions = []
            for label, function in [
                ("caller", "caller()"),
                ("direct", "direct()"),
                ("direct_outer", "direct_outer()"),
                ("closure", "closure_boundary()"),
                ("nested_macro", "nested_macro()"),
                ("unicode", "unicode_column()"),
                ("direct_generic", "direct_generic()"),
                ("assoc_direct", "Probe_direct_assoc()"),
            ]:
                file, line_no, column = values[label]
                literal = blood_string(file)
                assertions.extend([
                    f"    assert file({function}) == {literal}",
                    f"    assert line({function}) == {line_no}u32",
                    f"    assert column({function}) == {column}u32",
                ])
            assertions.extend([
                '    let marker = BaLocation { file: "explicit.rs", line: 123u32, column: 45u32 }',
                '    let propagated = outer(marker)',
                '    assert file(propagated) == "explicit.rs"',
                '    assert line(propagated) == 123u32',
                '    assert column(propagated) == 45u32',
                '    let boundary = tracked(marker)',
                '    assert file(boundary) == "explicit.rs"',
                '    assert line(boundary) == 123u32',
                '    assert column(boundary) == 45u32',
                '    let generic = tracked_generic<u8>(move 9u8, marker)',
                '    assert file(generic) == "explicit.rs"',
                '    assert line(generic) == 123u32',
                '    assert column(generic) == 45u32',
                '    let associated = Probe_outer_assoc(marker)',
                '    assert file(associated) == "explicit.rs"',
                '    assert line(associated) == 123u32',
                '    assert column(associated) == 45u32',
            ])
            (port / "behavior.blood").write_text(
                "namespace baport\n\n"
                + 'test "track caller locations match Rust" {\n'
                + "\n".join(assertions)
                + "\n}\n"
            )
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

    def test_indirect_tracked_function_is_conservative(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _, _, report = self.translate(root, INDIRECT_SOURCE, "indirect.rs")
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["tracked"]["todo"])
            self.assertIsNone(items["use_it"]["todo"])
            self.assertIsNotNone(items["as_value"]["todo"])
            self.assertEqual(items["pass"]["todo"], "unsupported function callback")

    def test_tracked_trait_operation_is_conservative(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _, _, report = self.translate(root, TRAIT_SOURCE, "trait.rs")
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["S_get"]["todo"], "track_caller trait operation")
            self.assertEqual(items["generic"]["todo"], "track_caller trait operation")
            self.assertIsNotNone(items["direct"]["todo"])


if __name__ == "__main__":
    unittest.main()
