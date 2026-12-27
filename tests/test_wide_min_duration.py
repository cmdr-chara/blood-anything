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
MASK = (1 << 64) - 1


def installed():
    return shutil.which("rustup") and shutil.which("blood") and shutil.which("cargo") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


def pair(value):
    value %= 1 << 128
    return f"({value & MASK}u64, {(value >> 64) & MASK}u64)"


MIN_SOURCE = r'''
pub fn min_u128(a: u128, b: u128) -> u128 { a.min(b) }
pub fn max_u128(a: u128, b: u128) -> u128 { a.max(b) }
pub fn min_i128(a: i128, b: i128) -> i128 { a.min(b) }
pub fn max_i128(a: i128, b: i128) -> i128 { a.max(b) }
'''

MIN_ORACLE = r'''
fn main() {
    let unsigned = [0u128, 1, u128::MAX, 1u128 << 64, (1u128 << 64) + 1, 1u128 << 127];
    for a in unsigned {
        for b in unsigned {
            println!("u {a} {b} {} {}", a.min(b), a.max(b));
        }
    }
    let signed = [0i128, 1, -1, i128::MAX, i128::MIN, 1i128 << 100, -(1i128 << 100), ((1i128 << 64) + 1), -((1i128 << 64) + 1)];
    for a in signed {
        for b in signed {
            println!("i {a} {b} {} {}", a.min(b), a.max(b));
        }
    }
}
'''


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class WideMinDuration(unittest.TestCase):
    def test_wide_min_max_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "minmax.rs"
            source.write_text(MIN_SOURCE)
            oracle = root / "oracle.rs"
            oracle.write_text(MIN_SOURCE + MIN_ORACLE)
            binary = root / "oracle"
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", oracle, "-O", "-o", binary],
                check=True,
                capture_output=True,
                text=True,
            )
            rows = subprocess.check_output([binary], text=True).splitlines()
            self.assertGreater(len(rows), 100)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            for item in report["functions"]:
                self.assertIsNone(item["todo"], item["name"])
            lines = ["namespace baport", "", 'test "wide min max" {']
            for row in rows:
                kind, a, b, minimum, maximum = row.split()
                prefix = "u" if kind == "u" else "i"
                a, b, minimum, maximum = map(int, [a, b, minimum, maximum])
                lines.append(f"    assert min_{prefix}128({pair(a)}, {pair(b)}) == {pair(minimum)}")
                lines.append(f"    assert max_{prefix}128({pair(a)}, {pair(b)}) == {pair(maximum)}")
            lines.append("}")
            test = port / "wide_minmax_test.blood"
            test.write_text("\n".join(lines) + "\n")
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
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "wide_minmax_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)

    @unittest.skipUnless(
        os.environ.get("BA_IMAGE_CHECKOUT") and Path(os.environ["BA_IMAGE_CHECKOUT"]).exists(),
        "requires BA_IMAGE_CHECKOUT",
    )
    def test_real_delay_from_saturating_duration_matches_rust(self):
        image = Path(os.environ["BA_IMAGE_CHECKOUT"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "oraclecrate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text(f'''
[package]
name = "delay-oracle"
version = "0.1.0"
edition = "2021"
[workspace]
[dependencies]
image = {{ path = "{image.as_posix()}", default-features = false }}
[profile.release]
overflow-checks = true
''')
            durations = [
                (0, 0),
                (0, 1),
                (0, 999_999),
                (0, 1_000_000),
                (1, 0),
                (1, 123_456_789),
                (4_294_967, 295_000_000),
                (4_294_968, 0),
                (u64 := (1 << 64) - 1, 999_999_999),
            ]
            calls = "\n".join(
                f"    print({secs}, {nanos});" for secs, nanos in durations
            )
            (crate / "src/main.rs").write_text(f'''
use image::Delay;
use std::time::Duration;
fn print(secs: u64, nanos: u32) {{
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {{
        let delay = Delay::from_saturating_duration(Duration::new(secs, nanos));
        delay.numer_denom_ms()
    }}));
    if let Ok((n, d)) = result {{
        println!("{{secs}} {{nanos}} {{n}} {{d}}");
    }} else {{
        println!("{{secs}} {{nanos}} panic");
    }}
}}
fn main() {{
{calls}
}}
''')
            oracle = subprocess.run(
                ["cargo", "run", "--quiet", "--release"], cwd=crate, capture_output=True, text=True
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            rows = [row.split() for row in oracle.stdout.splitlines()]
            self.assertEqual(len(rows), len(durations))
            self.assertTrue(any(len(row) == 4 for row in rows), rows)
            self.assertTrue(any(len(row) == 3 for row in rows), rows)

            port = root / "port"
            translated = subprocess.run(
                [*CLI, image / "Cargo.toml", port], capture_output=True, text=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            item = next(item for item in report["functions"] if item["rust"] == "animation::Delay::from_saturating_duration")
            self.assertIsNone(item["todo"])
            lines = ["namespace baport", "", 'test "delay saturating duration" {']
            panics = []
            for row in rows:
                secs, nanos = row[0], row[1]
                if len(row) == 3:
                    panics.append((secs, nanos))
                    continue
                numer, denom = row[2], row[3]
                lines.append(
                    f"    assert animation__Delay_numer_denom_ms(animation__Delay_from_saturating_duration(BaDuration {{ secs: {secs}u64, nanos: {nanos}u32 }})) == ({numer}u32, {denom}u32)"
                )
            lines.append("}")
            test = port / "delay_duration_test.blood"
            test.write_text("\n".join(lines) + "\n")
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
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "delay_duration_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("executed=1 passed=1 failed=0", native.stdout + native.stderr)
            negative = ["namespace baport", ""]
            for index, (secs, nanos) in enumerate(panics):
                negative.append(f'test "delay checked overflow {index}" {{')
                negative.append(
                    f"    let _ = animation__Delay_from_saturating_duration(BaDuration {{ secs: {secs}u64, nanos: {nanos}u32 }})"
                )
                negative.append("}")
            negative_path = port / "delay_duration_negative.blood"
            negative_path.write_text("\n".join(negative) + "\n")
            traps = subprocess.run(
                ["blood", "--db", str(root / "negative-db"), "test", "--engine", "native", "delay_duration_negative.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(traps.returncode, 0, traps.stdout + traps.stderr)
            self.assertIn(f"executed={len(panics)} passed=0 failed={len(panics)}", traps.stdout + traps.stderr)
