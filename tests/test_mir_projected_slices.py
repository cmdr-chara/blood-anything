import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


DEPENDENCY = r"""
pub trait Extra {}
impl Extra for u8 {}
impl Extra for u16 {}
pub trait Read {
    type Word;
    fn values(&self) -> &[Self::Word];
}
#[derive(Clone,Copy)]
pub struct Small<T>(pub [T; 2]);
impl<T: Extra> Read for Small<T> {
    type Word = T;
    fn values(&self) -> &[T] { &self.0 }
}
#[derive(Clone,Copy)]
pub struct Large<T> { pub extra: u32, pub data: [T; 4] }
impl<T: Extra> Read for Large<T> {
    type Word = T;
    fn values(&self) -> &[T] { &self.data }
}
"""

OTHER_IMPL = r"""
impl Read for Small<u64> {
    type Word = u64;
    fn values(&self) -> &[u64] { &self.0[1..] }
}
"""

APP = r"""
use viewdep::{Small, Large, Read};
pub fn head<T: Copy>(a: &Small<T>) -> T where Small<T>: Read<Word=T> {
    a.values()[0]
}
pub fn tail<T: Copy>(a: &Large<T>) -> T where Large<T>: Read<Word=T> {
    a.values()[3]
}
pub fn first(a: &Small<u8>) -> u8 { head(a) }
pub fn last(a: &Large<u16>) -> u16 { tail(a) }
"""

ORACLE = r"""
use viewapp::{first, last};
use viewdep::{Small, Large};
fn main() {
    let a = Small([201, 55]);
    let b = Large { extra: 123, data: [1, 900, 1000, 65535] };
    println!("{} {}", first(&a), last(&b));
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ProjectedSlices(unittest.TestCase):
    def translate(self, dependency):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        self.port = root / "port"
        self.app = root / "viewapp"
        for name, code in [("viewdep", dependency), ("viewapp", APP)]:
            crate = root / name
            (crate / "src").mkdir(parents=True)
            manifest = f'[package]\nname="{name}"\nversion="0.1.0"\nedition="2021"\n'
            if name == "viewapp":
                manifest += '[dependencies]\nviewdep={path="../viewdep"}\n'
            (crate / "Cargo.toml").write_text(manifest)
            (crate / "src/lib.rs").write_text(code)
        subprocess.run([*CLI, self.app / "Cargo.toml", self.port],
                       check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check", "--json", "--all-errors"], cwd=self.port,
                       check=True, stdout=subprocess.DEVNULL)
        report = json.loads((self.port / "translation.json").read_text())
        return [f["name"] for f in report["functions"] if f["todo"]]

    def test_shared_slice(self):
        self.assertEqual(self.translate(DEPENDENCY), [])
        (self.app / "src/main.rs").write_text(ORACLE)
        first, last = subprocess.check_output(
            ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet"],
            cwd=self.app, text=True,
        ).split()
        (self.port / "read_test.blood").write_text(f"""namespace baport
test "first value" {{
    let a = Ext_viewdep__Small<u8> {{ field0: [201, 55] }}
    assert head<u8>(a) == {first}u8
    assert head__u8(a) == {first}u8
    assert first(a) == {first}u8
}}
test "last value" {{
    let b = Ext_viewdep__Large<u16> {{ extra: 123, data: [1, 900, 1000, 65535] }}
    assert tail<u16>(b) == {last}u16
    assert tail__u16(b) == {last}u16
    assert last(b) == {last}u16
}}
""")
        result = subprocess.run(
            ["blood", "test", "--engine", "native"], cwd=self.port, text=True,
            env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True,
        )
        output = result.stdout + result.stderr
        self.assertEqual(result.returncode, 0, output)
        self.assertIn("executed=2 passed=2 failed=0 skipped=0 refused=0", output)

    def test_distinct_impl_for_same_wrapper(self):
        self.assertEqual(self.translate(DEPENDENCY + OTHER_IMPL), ["head"])
