import json
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ArrayLengths(unittest.TestCase):
    def test_shared_const_array_views(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, port = root / "views.rs", root / "port"
            source.write_text("""
pub fn inspect<T: AsRef<[u8]>>(src: &T) -> u32 {
    let bytes = src.as_ref();
    if bytes.is_empty() { 0 } else { bytes[0] as u32 + bytes.len() as u32 }
}
pub fn nested<const N: usize>(a: &mut &[u8; N]) -> u32 { inspect(a) }
pub fn plain<const N: usize>(a: &mut [u8; N]) -> u32 { inspect(a) }
pub fn shared<const N: usize>(a: &&[u8; N]) -> u32 { N as u32 + a.len() as u32 }
pub fn probe(x: u32) -> u32 {
    let mut count = 0;
    let a = [{ count += 1; x as u8 }, 2, 3];
    let mut b = [x as u8; 2];
    nested(&mut &a) + shared(&&a) + plain(&mut b) + count
}
pub fn rebind<'a, const N: usize>(a: &mut &'a [u8; N], b: &'a [u8; N]) { *a = b; }
pub fn writable<const N: usize>(a: &mut &mut [u8; N]) { a[0] = 9; }
pub fn storage<const N: usize>() -> [u8; N] { [1; N] }
pub fn layout<T: AsRef<[u8]>>(src: &T) -> usize {
    src.as_ref().len() + std::mem::size_of::<T>()
}
pub fn observes_layout<const N: usize>(a: &[u8; N]) -> usize { layout(a) }
""")
            subprocess.run([*CLI, source, port, "--verify", "--edges"], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_symbols"], ["probe"])
            self.assertEqual(report["verified_samples"], 32)
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("nested", "plain", "shared", "inspect"):
                self.assertIsNone(todos[name], name)
            for name in ("rebind", "writable", "storage"):
                self.assertEqual(todos[name], "unevaluated array length")
            self.assertEqual(todos["observes_layout"], "unresolved trait argument")
            (port / "direct_test.blood").write_text("""namespace baport
struct Three {}
impl BaConst_usize for Three { fn value() -> u64 { 3 } }
struct Packet { bytes: [u8; 3] }
impl BaTrait_std_convert_AsRef for Packet {
    fn as_ref__u8_(arg0: Self) -> [u8] { arg0.bytes[..] }
}
test "generic const array views" {
    let a: [u8; 3] = [41, 2, 3]
    assert inspect<Packet>(Packet { bytes: a }) == 44
    assert nested<Three>(mut a) == 44
    assert plain<Three>(mut a) == 44
    assert shared<Three>(a) == 6
    assert a[0] == 41
}
""")
            subprocess.run(["blood", "test"], cwd=port, check=True)
