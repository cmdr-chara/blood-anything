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
#[derive(Clone, Copy)]
pub struct Pair<const N: u64> { pub left: i64, pub right: u32 }
pub trait Start {
    const START: Self;
    fn seed(x: u32) -> Self;
}
impl<const N: u64> Start for Pair<N> {
    const START: Self = Self { right: 27, left: 39 };
    fn seed(x: u32) -> Self {
        let mut p = Self::START;
        p.right = p.right.wrapping_add(x);
        p
    }
}
pub fn direct<const N: u64>() -> Pair<N> { Pair::<N>::START }
pub fn specialized(x: u32) -> Pair<7> { Pair::<7>::seed(x) }
'''

ORACLE = r'''
fn main() {
    println!("namespace baport");
    for x in [0u32, 1, 200, 123456, u32::MAX] {
        println!("test \"generic record {x}\" {{");
        let p = Pair::<7>::seed(x);
        let start = direct::<7>();
        println!("    assert direct<BaConst_u64_7>().left == {}i64", start.left);
        println!("    assert direct<BaConst_u64_7>().right == {}u32", start.right);
        println!("    assert Pair_N__seed<BaConst_u64_7>({x}u32).left == {}i64", p.left);
        println!("    assert Pair_N__seed<BaConst_u64_7>({x}u32).right == {}u32", p.right);
        println!("    assert specialized({x}u32).left == {}i64", specialized(x).left);
        println!("    assert specialized({x}u32).right == {}u32", specialized(x).right);
        println!("}}");
    }
}
'''


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup") and TOOLCHAIN in
                     subprocess.check_output(["rustup", "toolchain", "list"], text=True),
                     "requires Blood and the pinned rustc-dev nightly")
class RecordConstants(unittest.TestCase):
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

    def test_reject_dependent_and_drop_initializers(self):
        report = self.translate(r'''
pub struct Pair<const N: u64> { pub left: i64, pub right: u32 }
pub trait Start { const START: Self; }
impl<const N: u64> Start for Pair<N> {
    const START: Self = Self { right: N as u32, left: 1 };
}
pub fn dynamic<const N: u64>() -> Pair<N> { Pair::<N>::START }

pub struct Dropped<const N: u64> { pub value: u32 }
impl<const N: u64> Drop for Dropped<N> { fn drop(&mut self) { self.value = 2; } }
impl<const N: u64> Start for Dropped<N> { const START: Self = Self { value: 1 }; }
pub fn dropped<const N: u64>() -> Dropped<N> { Dropped::<N>::START }
''')
        reasons = {f["name"]: f["todo"] for f in report["functions"]}
        self.assertIn("generic constant", reasons["dynamic"])
        self.assertTrue(reasons["dropped"])
