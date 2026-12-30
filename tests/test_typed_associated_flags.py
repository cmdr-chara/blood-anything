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
pub trait Channel: Copy { const MAX: Self; }
impl Channel for u8 { const MAX: Self = 255; }
impl Channel for u16 { const MAX: Self = 65535; }
pub trait Pixel {
    type Value: Channel;
    const HAS_ALPHA: bool;
    fn alpha(&self) -> Self::Value;
}
#[derive(Clone, Copy)]
pub struct Color<T: Channel>(pub T);
impl<T: Channel> Pixel for Color<T> {
    type Value = T;
    const HAS_ALPHA: bool = 0 > 0;
    fn alpha(&self) -> T {
        if Self::HAS_ALPHA {
            *std::slice::from_ref(&self.0).last().unwrap()
        } else {
            T::MAX
        }
    }
}
#[derive(Clone, Copy)]
pub struct Gray<T: Channel>(pub T);
impl<T: Channel> Pixel for Gray<T> {
    type Value = T;
    const HAS_ALPHA: bool = 1 > 0;
    fn alpha(&self) -> T {
        if Self::HAS_ALPHA { self.0 } else { T::MAX }
    }
}
pub fn flags<T: Channel>() -> bool { Gray::<T>::HAS_ALPHA && !Color::<T>::HAS_ALPHA }
pub fn actual(x: u8) -> u8 { Gray(x).alpha() }
'''

ORACLE = r'''
fn main() {
    println!("namespace baport");
    for x in [0u8, 1, 127, 200, u8::MAX] {
        println!("test \"generic flag {x}\" {{");
        println!("    assert flags<u8>() == {}", flags::<u8>());
        println!("    assert flags<u16>() == {}", flags::<u16>());
        println!("    assert Color_T__alpha<u8>(Color<u8> {{ field0: {x}u8 }}) == {}u8", Color(x).alpha());
        println!("    assert Color_T__alpha<u16>(Color<u16> {{ field0: {x}u16 }}) == {}u16", Color(x as u16).alpha());
        println!("    assert Gray_T__alpha<u8>(Gray<u8> {{ field0: {x}u8 }}) == {}u8", Gray(x).alpha());
        println!("    assert actual({x}u8) == {}u8", actual(x));
        println!("}}");
    }
}
'''


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup") and TOOLCHAIN in
                     subprocess.check_output(["rustup", "toolchain", "list"], text=True),
                     "requires Blood and the pinned rustc-dev nightly")
class AssociatedFlags(unittest.TestCase):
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

    def test_reject_type_dependent_flag(self):
        report = self.translate(r'''
pub struct Mark<T>(pub T);
pub trait Size { const SMALL: bool; }
impl<T> Size for Mark<T> {
    const SMALL: bool = std::mem::size_of::<T>() == 1;
}
pub fn size_flag<T>() -> bool { Mark::<T>::SMALL }
pub fn which<T>() -> u32 { if Mark::<T>::SMALL { 42 } else { 99 } }
''')
        reasons = {f["name"]: f["todo"] for f in report["functions"]}
        for name in ("size_flag", "which"):
            self.assertIn("generic constant", reasons[name])
