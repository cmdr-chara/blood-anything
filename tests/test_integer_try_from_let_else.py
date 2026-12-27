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
use std::convert::TryInto;
pub fn narrowing(x: usize) -> u32 {
    let Ok(y) = u32::try_from(x) else { return 999; };
    y
}
pub fn signed(x: i64) -> i8 {
    let Ok(y) = x.try_into() else { return 99; };
    let z: i8 = y;
    z
}
pub fn effect(count: &mut u64, x: usize) -> (u32, u64) {
    let Ok(y) = u32::try_from({ *count += 1; x }) else { return (999, *count); };
    (y, *count)
}
pub fn pair<T: Copy>(v: T, x: usize) -> (T, u32) { (v, narrowing(x)) }
pub fn pair_caller(x: usize) -> (u8, u32) { pair(3u8, x) }
pub fn caller(x: usize) -> u32 { narrowing(x) + signed(x as i64) as u32 }
'''

ORACLE_MAIN = r'''
fn main() {
    let mut wide_inputs = vec![0usize, 1, 127, 128, 255, 4_294_967_295, usize::MAX];
    if usize::BITS == 64 {
        wide_inputs.insert(6, 4_294_967_296u64 as usize);
    }
    for x in wide_inputs {
        let mut count = 10u64;
        let e = effect(&mut count, x);
        println!("u {x} {} {} {} {} {}", narrowing(x), count, e.0, e.1, pair_caller(x).1);
    }
    for x in [i64::MIN, -129, -128, -1, 0, 127, 128, i64::MAX] {
        println!("i {x} {}", signed(x));
    }
    for x in [0usize, 1, 127] {
        println!("c {x} {}", caller(x));
    }
}
'''

NEGATIVE_SOURCE = r'''
pub fn generic_source<T>(x: T) -> u32
where
    u32: TryFrom<T>,
{
    let Ok(y) = u32::try_from(x) else { return 999; };
    y
}
'''


def installed():
    return shutil.which("rustup") and shutil.which("blood") and shutil.which("cargo") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class IntegerTryFromLetElse(unittest.TestCase):
    def test_let_else_conversion_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "convert.rs"
            source.write_text(SOURCE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertGreaterEqual(len(rows), 18)

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            for item in report["functions"]:
                self.assertIsNone(item["todo"], item["rust"])

            lines = ["namespace baport", "", 'test "integer try-from let-else" {']
            for row in rows:
                parts = row.split()
                if parts[0] == "u":
                    _, x, narrowed, count, effected, effect_count, paired = parts
                    lines.append(f"    assert narrowing({x}u64) == {narrowed}u32")
                    lines.append(f"    let effect_count{x} = 10u64")
                    lines.append(f"    let effected{x} = effect(mut effect_count{x}, {x}u64)")
                    lines.append(f"    assert effected{x}.0 == {effected}u32")
                    lines.append(f"    assert effected{x}.1 == {effect_count}u64")
                    lines.append(f"    assert effect_count{x} == {count}u64")
                    lines.append(f"    let direct{x} = pair<u8>(4u8, {x}u64)")
                    lines.append(f"    assert direct{x}.0 == 4u8")
                    lines.append(f"    assert direct{x}.1 == {narrowed}u32")
                    lines.append(f"    let concrete{x} = pair__u8(5u8, {x}u64)")
                    lines.append(f"    assert concrete{x}.0 == 5u8")
                    lines.append(f"    assert concrete{x}.1 == {narrowed}u32")
                    lines.append(f"    assert pair_caller({x}u64).1 == {paired}u32")
                elif parts[0] == "i":
                    _, x, expected = parts
                    lines.append(f"    assert signed({x}) == {expected}")
                else:
                    _, x, expected = parts
                    lines.append(f"    assert caller({x}u64) == {expected}u32")
            lines.append("}")
            (port / "convert_test.blood").write_text("\n".join(lines) + "\n")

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
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "convert_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)

    def test_generic_source_stays_conservative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "negative.rs"
            source.write_text(NEGATIVE_SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            item = next(item for item in report["functions"] if item["rust"] == "generic_source")
            self.assertIsNotNone(item["todo"])
