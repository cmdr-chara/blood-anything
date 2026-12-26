import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest


SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]


SOURCE = r'''
pub trait IntoValue<T: Copy>: Copy {
    fn convert(self) -> T;
}
pub trait FromValue<U: Copy>: Copy {
    fn make(value: U) -> Self;
}
impl<T: Copy, U: IntoValue<T>> FromValue<U> for T {
    fn make(value: U) -> Self { value.convert() }
}
impl IntoValue<u64> for u32 {
    fn convert(self) -> u64 { self as u64 + 300 }
}
impl IntoValue<u32> for u64 {
    fn convert(self) -> u32 { (self as u32).wrapping_add(99) }
}
impl IntoValue<u32> for u32 {
    fn convert(self) -> u32 { self.wrapping_add(17) }
}
pub trait Format: Copy {
    type Word: Copy + FromValue<u32> + IntoValue<u32>;
}
impl Format for f32 { type Word = u32; }
impl Format for f64 { type Word = u64; }
pub fn widen<F: Format>(_v: F, x: u32) -> F::Word {
    F::Word::make(x)
}
pub fn narrow<F: Format>(_v: F, x: F::Word) -> u32 {
    u32::make(x)
}
pub fn first(x: u32) -> u32 { narrow(0f32, widen(0f32, x)) }
pub fn second(x: u32) -> u32 { narrow(0f64, widen(0f64, x)) }
'''

ORACLE = r'''
fn main() {
    println!("namespace baport");
    for x in [0u32, 1, 200, 123456, u32::MAX] {
        println!("test \"projected conversions {x}\" {{");
        println!("    assert widen<u32, f32>(move 0.0f32, {x}u32) == {}u32", widen(0f32, x));
        println!("    assert widen<u64, f64>(move 0.0f64, {x}u32) == {}u64", widen(0f64, x));
        println!("    assert narrow<u32, f32>(move 0.0f32, move {x}u32) == {}u32", narrow(0f32, x));
        let y = u64::MAX - x as u64;
        println!("    assert narrow<u64, f64>(move 0.0f64, move {y}u64) == {}u32", narrow(0f64, y));
        println!("    assert first({x}u32) == {}u32", first(x));
        println!("    assert second({x}u32) == {}u32", second(x));
        println!("}}");
    }
}
'''


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup") and TOOLCHAIN in
                     subprocess.check_output(["rustup", "toolchain", "list"], text=True),
                     "requires Blood and the pinned rustc-dev nightly")
class ProjectedStaticWitnesses(unittest.TestCase):
    def translate(self, code):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"
        source = self.root / "sample.rs"
        source.write_text(code)
        subprocess.run([*CLI, source, self.port], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        return json.loads((self.port / "translation.json").read_text())

    def test_rust_oracle(self):
        report = self.translate(SOURCE)
        self.assertEqual(report["blocked"], 0, report["functions"])
        source = self.root / "oracle.rs"
        source.write_text(SOURCE + ORACLE)
        exe = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", source,
                        "-o", exe], check=True)
        (self.port / "oracle_test.blood").write_bytes(subprocess.check_output([exe]))
        result = subprocess.check_output(["blood", "test"], cwd=self.port, text=True)
        self.assertIn("passed=5 failed=0 skipped=0 refused=0", result)

    def test_missing_specialization_cannot_use_another_conversion(self):
        # Keep the f32 calls, and generate only one direction for f64.
        source = SOURCE.split("pub fn second")[0] + r'''
pub fn one_way(x: u32) -> u64 { widen(0f64, x) }
'''
        self.translate(source)
        port = (self.port / "port.blood").read_text()
        self.assertIn("impl BaTrait_Format<u32> for f32", port)
        self.assertIn("T_make__u64_u32", port)
        self.assertNotIn("T_make__u32_u64", port)
        self.assertNotIn("impl BaTrait_Format<u64> for f64", port)
