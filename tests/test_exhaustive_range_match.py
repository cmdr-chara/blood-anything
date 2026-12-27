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

SOURCE = r'''
#[derive(Clone, Copy)]
pub enum Action { Idle, Stop, Set(u8) }
#[allow(unreachable_patterns)]
pub fn classify<T>(x: Action, a: T, b: T, c: T) -> T {
    match x {
        Action::Idle | Action::Stop => a,
        Action::Set(_) => b,
        _ => c,
    }
}
pub fn classify_caller(x: Action) -> u16 { classify(x, 11, 22, 33) }
pub fn guarded(x: Action, allow: bool) -> bool {
    matches!(x, Action::Idle | Action::Stop | Action::Set(_) if allow)
}
pub fn partial(x: Action) -> bool {
    matches!(x, Action::Idle | Action::Stop | Action::Set(0))
}
pub fn effectful() -> u8 {
    let mut n = 0;
    let ok = matches!({ n += 1; Action::Stop }, Action::Idle | Action::Stop | Action::Set(_));
    if ok { n } else { 99 }
}
pub fn choose<T>(x: u8, low: T, high: T) -> T {
    match x { 0..=LOW_BOUND => low, 4.. => high }
}
pub fn choose_caller(x: u8) -> u16 { choose(x, 0x1122, 0xffee) }
pub fn orientation(x: u8) -> u8 {
    match x {
        1 => 10,
        2 => 20,
        0 | 3.. => 30,
    }
}
pub fn signed(x: i8) -> i8 {
    match x {
        -5..=-1 => -1,
        0..=4 => 1,
        5.. | -128..=-6 => 2,
    }
}
pub fn wide(x: u64) -> u64 {
    match x {
        0 => 1,
        1..=17 => 2,
        18..=u64::MAX => 3,
    }
}
pub const LOW_BOUND: u8 = 3;
pub fn const_bound(x: u8) -> u8 {
    match x {
        0..=LOW_BOUND => 1,
        4..=255 => 2,
    }
}
pub fn all_chars(x: char) -> u8 {
    match x {
        '\u{0}'..='\u{10ffff}' => 1,
    }
}
pub fn caller(x: u8) -> u8 { orientation(x) + 1 }
'''

ORACLE_MAIN = r'''
fn main() {
    for x in [Action::Idle, Action::Stop, Action::Set(0), Action::Set(7)] {
        println!("e {} {} {} {}", classify_caller(x), guarded(x, false), guarded(x, true), partial(x));
    }
    println!("s {}", effectful());
    for x in [0u8, 3, 4, 255] {
        println!("g {x} {}", choose_caller(x));
    }
    for x in 0u8..=255 {
        println!("u {x} {} {}", orientation(x), caller(x));
    }
    for x in [-128i8, -127, -6, -5, -2, -1, 0, 1, 4, 5, 6, 126, 127] {
        println!("i {x} {}", signed(x));
    }
    for x in [0u64, 1, 17, 18, 19, u64::MAX - 1, u64::MAX] {
        println!("w {x} {}", wide(x));
    }
    for x in [0u8, 1, 3, 4, 255] {
        println!("k {x} {}", const_bound(x));
    }
    for x in ['\u{0}', 'a', '\u{d7ff}', '\u{e000}', '\u{10ffff}'] {
        println!("c {} {}", x as u32, all_chars(x));
    }
}
'''

NEGATIVE_SOURCE = r'''
pub fn float_range(x: f64) -> u8 {
    match x {
        0.0..=1.0 => 1,
        _ => 2,
    }
}
'''


def installed():
    return shutil.which("rustup") and shutil.which("blood") and shutil.which("cargo") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class ExhaustiveRangeMatch(unittest.TestCase):
    def test_rustc_exhaustive_ranges_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "ranges.rs"
            source.write_text(SOURCE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertEqual(len(rows), 295)

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            for item in report["functions"]:
                self.assertIsNone(item["todo"], item["rust"])

            lines = ["namespace baport", "", 'test "exhaustive ranges" {']
            actions = iter([".Idle", ".Stop", ".Set { field0: 0 }", ".Set { field0: 7 }"])
            for row in rows:
                parts = row.split()
                if parts[0] == "e":
                    _, expected, denied, accepted, partial = parts
                    action = next(actions)
                    lines.append(f"    assert classify<u16>({action}, 11, 22, 33) == {expected}")
                    lines.append(f"    assert classify__u16({action}, 11, 22, 33) == {expected}")
                    lines.append(f"    assert classify_caller({action}) == {expected}")
                    lines.append(f"    assert guarded({action}, false) == {denied}")
                    lines.append(f"    assert guarded({action}, true) == {accepted}")
                    lines.append(f"    assert partial({action}) == {partial}")
                elif parts[0] == "s":
                    lines.append(f"    assert effectful() == {parts[1]}")
                elif parts[0] == "g":
                    _, x, expected = parts
                    lines.append(f"    assert choose<u16>({x}u8, 4386u16, 65518u16) == {expected}u16")
                    lines.append(f"    assert choose__u16({x}u8, 4386u16, 65518u16) == {expected}u16")
                    lines.append(f"    assert choose_caller({x}u8) == {expected}u16")
                elif parts[0] == "u":
                    _, x, direct, nested = parts
                    lines.append(f"    assert orientation({x}u8) == {direct}u8")
                    lines.append(f"    assert caller({x}u8) == {nested}u8")
                elif parts[0] == "i":
                    _, x, expected = parts
                    lines.append(f"    assert signed({x}) == {expected}")
                elif parts[0] == "w":
                    _, x, expected = parts
                    lines.append(f"    assert wide({x}u64) == {expected}u64")
                elif parts[0] == "k":
                    _, x, expected = parts
                    lines.append(f"    assert const_bound({x}u8) == {expected}u8")
                else:
                    _, x, expected = parts
                    lines.append(f"    assert all_chars({x}) == {expected}u8")
            lines.append("}")
            (port / "range_test.blood").write_text("\n".join(lines) + "\n")

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "range_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)

    def test_float_range_stays_conservative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "negative.rs"
            source.write_text(NEGATIVE_SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            item = next(item for item in report["functions"] if item["rust"] == "float_range")
            self.assertIsNotNone(item["todo"])

    @unittest.skipUnless(
        os.environ.get("BA_IMAGE_CHECKOUT") and Path(os.environ["BA_IMAGE_CHECKOUT"]).exists(),
        "requires BA_IMAGE_CHECKOUT",
    )
    def test_real_orientation_roundtrip_matches_rust(self):
        image = Path(os.environ["BA_IMAGE_CHECKOUT"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "oraclecrate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text(f'''
[package]
name = "orientation-oracle"
version = "0.1.0"
edition = "2021"
[workspace]
[dependencies]
image = {{ path = "{image.as_posix()}", default-features = false }}
''')
            (crate / "src/main.rs").write_text('''
use image::metadata::Orientation;
fn main() {
    for x in 0u8..=255 {
        let value = Orientation::from_exif(x).map(|o| o.to_exif()).unwrap_or(0);
        println!("{x} {value}");
    }
}
''')
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=crate, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            rows = [row.split() for row in oracle.stdout.splitlines()]
            self.assertEqual(len(rows), 256)

            port = root / "port"
            translated = subprocess.run([*CLI, image / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            item = next(item for item in report["functions"] if item["rust"] == "metadata::Orientation::from_exif")
            self.assertIsNone(item["todo"])
            lines = ["namespace baport", "", 'test "orientation exhaustive exif" {']
            for x, value in rows:
                if value == "0":
                    lines.append(f"    assert metadata__Orientation_from_exif({x}u8).is_none()")
                else:
                    lines.append(f"    let orientation{x} = metadata__Orientation_from_exif({x}u8)")
                    lines.append(f"    assert match orientation{x} {{ .Some(o) => metadata__Orientation_to_exif(o) == {value}u8, .None => false }}")
            lines.append("}")
            (port / "orientation_test.blood").write_text("\n".join(lines) + "\n")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "orientation_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)
