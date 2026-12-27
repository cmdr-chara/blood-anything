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
use std::time::Duration;
pub fn seconds(v: u64) -> Duration { Duration::from_secs(v) }
pub fn millis(v: u64) -> Duration { Duration::from_millis(v) }
pub fn micros(v: u64) -> Duration { Duration::from_micros(v) }
pub fn nanos(v: u64) -> Duration { Duration::from_nanos(v) }
pub fn parts(d: Duration) -> (u64, u32) { (d.as_secs(), d.subsec_nanos()) }
pub fn generic_duration<T: Copy>(value: T, nanos: u64) -> (T, Duration) {
    (value, Duration::from_nanos(nanos))
}
pub fn caller(nanos: u64) -> (u8, Duration) { generic_duration(7u8, nanos) }
pub fn effectful(count: &mut u64, x: u64) -> (Duration, u64) {
    let duration = Duration::from_nanos({ *count += 1; x });
    (duration, *count)
}
'''

ORACLE_MAIN = r'''
fn print_result(kind: &str, input: u64, d: Duration) {
    println!("{kind} {input} {} {}", d.as_secs(), d.subsec_nanos());
}
fn main() {
    let values = [0u64, 1, 999, 1_000, 999_999, 1_000_000, 999_999_999, 1_000_000_000, u64::MAX - 999, u64::MAX];
    for v in values {
        print_result("secs", v, seconds(v));
        print_result("millis", v, millis(v));
        print_result("micros", v, micros(v));
        print_result("nanos", v, nanos(v));
        let generic = generic_duration(7u8, v);
        println!("generic {v} {} {}", generic.1.as_secs(), generic.1.subsec_nanos());
        let nested = caller(v);
        println!("caller {v} {} {}", nested.1.as_secs(), nested.1.subsec_nanos());
    }
    let mut count = 10u64;
    let effect = effectful(&mut count, 1_234_567_890);
    println!("effect 1234567890 {} {} {}", effect.0.as_secs(), effect.0.subsec_nanos(), effect.1);
}
'''

SHADOW_SOURCE = r'''
pub struct Duration;
impl Duration { pub fn from_nanos(_v: u64) -> Self { Duration } }
pub fn local(v: u64) -> Duration { Duration::from_nanos(v) }
'''


def installed():
    return shutil.which("rustup") and shutil.which("blood") and shutil.which("cargo") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


def blood_run(port, root, test_name):
    env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
    check = subprocess.run(
        ["blood", "--db", str(root / f"{test_name}-check-db"), "check", "--json", "--all-errors"],
        cwd=port,
        env=env,
        capture_output=True,
        text=True,
    )
    return check


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class DurationConstructors(unittest.TestCase):
    def test_std_duration_constructors_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "durations.rs"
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
            self.assertEqual(len(rows), 61)

            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            for item in report["functions"]:
                self.assertIsNone(item["todo"], item["rust"])

            lines = ["namespace baport", "", 'test "duration constructors" {']
            for row in rows:
                parts = row.split()
                kind, value, secs, nanos = parts[:4]
                expected = f"BaDuration {{ secs: {secs}u64, nanos: {nanos}u32 }}"
                if kind in {"secs", "millis", "micros", "nanos"}:
                    function = "seconds" if kind == "secs" else kind
                    lines.append(f"    assert {function}({value}u64) == {expected}")
                elif kind == "generic":
                    lines.append(f"    let direct{value} = generic_duration<u8>(7u8, {value}u64)")
                    lines.append(f"    assert direct{value}.0 == 7u8")
                    lines.append(f"    assert direct{value}.1 == {expected}")
                    lines.append(f"    let concrete{value} = generic_duration__u8(7u8, {value}u64)")
                    lines.append(f"    assert concrete{value}.0 == 7u8")
                    lines.append(f"    assert concrete{value}.1 == {expected}")
                elif kind == "caller":
                    lines.append(f"    let nested{value} = caller({value}u64)")
                    lines.append(f"    assert nested{value}.0 == 7u8")
                    lines.append(f"    assert nested{value}.1 == {expected}")
                elif kind == "effect":
                    lines.append("    let effect_count = 10u64")
                    lines.append(f"    let effected = effectful(mut effect_count, {value}u64)")
                    lines.append(f"    assert effected.0 == {expected}")
                    lines.append(f"    assert effected.1 == {parts[4] if len(parts) > 4 else '11'}u64")
                    lines.append("    assert effect_count == 11u64")
            lines.append("}")
            (port / "duration_constructors_test.blood").write_text("\n".join(lines) + "\n")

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
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "duration_constructors_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)

    def test_same_named_local_constructor_keeps_rust_identity(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "shadow.rs"
            source.write_text(SHADOW_SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            text = (port / "port.blood").read_text()
            self.assertIn("pub fn local(v: u64) -> Duration", text)
            self.assertIn("Duration_from_nanos(v)", text)
            self.assertNotIn("BaDuration", text)

    @unittest.skipUnless(
        os.environ.get("BA_IMAGE_CHECKOUT") and Path(os.environ["BA_IMAGE_CHECKOUT"]).exists(),
        "requires BA_IMAGE_CHECKOUT",
    )
    def test_real_delay_to_duration_matches_rust(self):
        image = Path(os.environ["BA_IMAGE_CHECKOUT"])
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "oraclecrate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text(f'''
[package]
name = "delay-duration-oracle"
version = "0.1.0"
edition = "2021"
[workspace]
[dependencies]
image = {{ path = "{image.as_posix()}", default-features = false }}
''')
            cases = [(0, 1), (1, 1), (999, 1000), (1000, 1), (3, 7), (1, u32_max := (1 << 32) - 1), (u32_max, u32_max), (u32_max, 1)]
            calls = "\n".join(f"    print({n}, {d});" for n, d in cases)
            (crate / "src/main.rs").write_text(f'''
use image::Delay;
use std::time::Duration;
fn print(numer: u32, denom: u32) {{
    let duration = Duration::from(Delay::from_numer_denom_ms(numer, denom));
    println!("{{numer}} {{denom}} {{}} {{}}", duration.as_secs(), duration.subsec_nanos());
}}
fn main() {{
{calls}
}}
''')
            oracle = subprocess.run(["cargo", "run", "--quiet"], cwd=crate, capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            rows = [row.split() for row in oracle.stdout.splitlines()]
            self.assertEqual(len(rows), len(cases))

            port = root / "port"
            translated = subprocess.run([*CLI, image / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            item = next(item for item in report["functions"] if item["rust"] == "animation::<impl std::convert::From<animation::Delay> for std::time::Duration>::from")
            self.assertIsNone(item["todo"])
            lines = ["namespace baport", "", 'test "delay to duration" {']
            for numer, denom, secs, nanos in rows:
                lines.append(
                    f"    assert std__time__Duration_from(animation__Delay_from_numer_denom_ms({numer}u32, {denom}u32)) == BaDuration {{ secs: {secs}u64, nanos: {nanos}u32 }}"
                )
            lines.append("}")
            (port / "delay_to_duration_test.blood").write_text("\n".join(lines) + "\n")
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
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", "delay_to_duration_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)
