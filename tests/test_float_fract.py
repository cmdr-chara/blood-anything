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
pub struct Counter {
    value: u32,
}

fn source64(counter: &mut Counter, value: f64) -> f64 {
    counter.value += 1;
    value
}

fn source32(counter: &mut Counter, value: f32) -> f32 {
    counter.value += 10;
    value
}

pub fn fract64(value: f64) -> f64 {
    value.fract()
}

pub fn fract32(value: f32) -> f32 {
    value.fract()
}

pub fn associated64(value: f64) -> f64 {
    f64::fract(value)
}

pub fn effect64(counter: &mut Counter, value: f64) -> f64 {
    source64(counter, value).fract()
}

pub fn effect32(counter: &mut Counter, value: f32) -> f32 {
    source32(counter, value).fract()
}

pub fn java_whole(value: f64) -> bool {
    value.fract() == 0.0 && value.abs() < 10000000.0
}

pub struct Wrap(pub f64);

impl Wrap {
    pub fn fract(self) -> f64 {
        100.0
    }
}

pub fn wrapper_fract(value: Wrap) -> f64 {
    value.fract()
}
'''

ORACLE = SOURCE + r'''
fn emit64(name: &str, value: f64) {
    println!("f64 {name} {} {}", value.to_bits(), fract64(value).to_bits());
}

fn emit32(name: &str, value: f32) {
    println!("f32 {name} {} {}", value.to_bits(), fract32(value).to_bits());
}

fn main() {
    for (name, value) in [
        ("zero", 0.0),
        ("negzero", -0.0),
        ("half", 0.5),
        ("neghalf", -0.5),
        ("one", 1.0),
        ("negone", -1.0),
        ("frac", 1.25),
        ("negfrac", -1.25),
        ("maxfinite", f64::MAX),
        ("minpositive", f64::MIN_POSITIVE),
        ("subnormal", f64::from_bits(1)),
        ("inf", f64::INFINITY),
        ("neginf", f64::NEG_INFINITY),
        ("nan", f64::NAN),
        ("nanpayload", f64::from_bits(0x7ff8000000000001)),
    ] {
        emit64(name, value);
    }
    for (name, value) in [
        ("zero", 0.0f32),
        ("negzero", -0.0f32),
        ("frac", 3.75f32),
        ("negfrac", -3.75f32),
        ("maxfinite", f32::MAX),
        ("subnormal", f32::from_bits(1)),
        ("inf", f32::INFINITY),
        ("nanpayload", f32::from_bits(0x7fc00001)),
    ] {
        emit32(name, value);
    }
    println!("assoc {}", associated64(-12.75).to_bits());
    println!("whole {} {}", java_whole(12.0), java_whole(12.5));
    println!("wrap {}", wrapper_fract(Wrap(2.5)).to_bits());
    let mut counter = Counter { value: 0 };
    println!("effect64 {} {}", effect64(&mut counter, -2.25).to_bits(), counter.value);
    println!("effect32 {} {}", effect32(&mut counter, 4.5).to_bits(), counter.value);
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class FloatFract(unittest.TestCase):
    def test_fract_matches_rust_bits(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            compile_result = subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", root / "oracle-bin"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compile_result.returncode, 0, compile_result.stderr)
            run = subprocess.run([root / "oracle-bin"], check=True, capture_output=True, text=True)
            lines = run.stdout.strip().splitlines()
            self.assertEqual(len(lines), 28)

            input_rs = root / "input.rs"
            input_rs.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, input_rs, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual({f["rust"]: f["todo"] for f in report["functions"] if f["todo"]}, {})

            for line in lines:
                parts = line.split()
                if parts[0] == "assoc":
                    assoc = int(parts[1])
                elif parts[0] == "whole":
                    whole12, whole125 = parts[1], parts[2]
                elif parts[0] == "effect64":
                    effect64_bits, counter64 = int(parts[1]), int(parts[2])
                elif parts[0] == "effect32":
                    effect32_bits, counter32 = int(parts[1]), int(parts[2])
                elif parts[0] == "wrap":
                    wrap_bits = int(parts[1])
            assertions = []
            for line in lines:
                parts = line.split()
                if parts[0] == "f64":
                    _, name, input_bits, output_bits = parts
                    assertions.append(f'    assert fract64(f64.from_bits({input_bits}u64)).to_bits() == {output_bits}u64')
                elif parts[0] == "f32":
                    _, name, input_bits, output_bits = parts
                    assertions.append(f'    assert fract32(f32.from_bits({input_bits}u32)).to_bits() == {output_bits}u32')
            test = "namespace baport\ntest \"float fract rust bits\" {\n" + "\n".join(assertions) + f'''
    assert associated64(-12.75).to_bits() == {assoc}u64
    assert java_whole(12.0) == {whole12}
    assert java_whole(12.5) == {whole125}
    let counter = Counter {{ value: 0u32 }}
    assert effect64(mut counter, -2.25).to_bits() == {effect64_bits}u64
    assert counter.value == {counter64}u32
    assert effect32(mut counter, 4.5).to_bits() == {effect32_bits}u32
    assert counter.value == {counter32}u32
    assert wrapper_fract(Wrap {{ field0: 2.5 }}).to_bits() == {wrap_bits}u64
}}
'''
            (port / "fract_test.blood").write_text(test)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "fract_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("picked=1 executed=1 passed=1", native.stdout + native.stderr)
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()
