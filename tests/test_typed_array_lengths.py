import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, ROOT, TOOLCHAIN, installed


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
pub fn explicit<const N: usize>(a: &mut &[u8; N]) -> u32 { inspect(&**a) }
pub fn mixed<'a, const N: usize>(a: &mut &'a [u8; N], b: &'a [u8; N]) -> u32 {
    let value = inspect(&**a);
    *a = b;
    value
}
pub fn plain<const N: usize>(a: &mut [u8; N]) -> u32 { inspect(a) }
pub fn shared<const N: usize>(a: &&[u8; N]) -> u32 { N as u32 + a.len() as u32 }
pub fn probe(x: u32) -> u32 {
    let mut count = 0;
    let a = [{ count += 1; x as u8 }, 2, 3];
    let mut b = [x as u8; 2];
    nested(&mut &a) + explicit(&mut &a) + shared(&&a) + plain(&mut b) + count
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
            for name in ("nested", "explicit", "plain", "shared", "inspect"):
                self.assertIsNone(todos[name], name)
            for name in ("rebind", "writable", "mixed"):
                self.assertEqual(todos[name], "unevaluated array length")
            self.assertIsNone(todos["storage"])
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
    assert explicit<Three>(mut a) == 44
    assert plain<Three>(mut a) == 44
    assert shared<Three>(a) == 6
    assert a[0] == 41
    let stored = storage<Three>()
    assert stored.len() == 3
    assert stored[0] == 1
    assert stored[2] == 1
}
""")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                text=True, capture_output=True, check=True,
            )
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                          result.stdout + result.stderr)

    def test_owned_const_array_consumption(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, port = root / "owned.rs", root / "port"
            source.write_text("""
pub struct Item(pub u64);
pub struct Out(pub u64);
impl From<Item> for Out {
    fn from(item: Item) -> Out { Out(item.0 + 1) }
}
pub fn convert<T: Into<Out>, const N: usize>(array: [T; N]) -> Vec<Out> {
    array.into_iter().map(Into::into).collect()
}
pub fn direct() -> Vec<Out> { convert([Item(4), Item(5), Item(6)]) }
""")
            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + """
fn main() {
    let empty: Vec<Out> = convert::<Item, 0>([]);
    assert!(empty.is_empty());
    let values = direct();
    assert_eq!(values.len(), 3);
    assert_eq!(values[0].0, 5);
    assert_eq!(values[1].0, 6);
    assert_eq!(values[2].0, 7);
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition", "2024", oracle, "-o", binary], check=True)
            subprocess.run([binary], check=True)
            subprocess.run([*CLI, source, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(todos["convert"])
            self.assertIsNone(todos["direct"])
            text = (port / "port.blood").read_text()
            self.assertIn("assert array.len() == BaConst_usize.value<N>()", text)
            (port / "direct_test.blood").write_text("""namespace baport
struct Zero {}
impl BaConst_usize for Zero { fn value() -> u64 { 0 } }
struct Three {}
impl BaConst_usize for Three { fn value() -> u64 { 3 } }
test "owned const array converts in order" {
    let empty: Vec<Item> = []
    assert convert<Item, Zero>(move empty).len() == 0
    let input: Vec<Item> = [Item { field0: 4 }, Item { field0: 5 }, Item { field0: 6 }]
    let out = convert<Item, Three>(move input)
    assert out.len() == 3
    assert out[0].field0 == 5
    assert out[1].field0 == 6
    assert out[2].field0 == 7
    assert direct().len() == 3
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(["blood", "test", "--engine", "native", "--db", root / "native"],
                           cwd=port, check=True, env=env)
            wrong = root / "wrong"
            shutil.copytree(port, wrong)
            (wrong / "direct_test.blood").write_text("""namespace baport
struct Three {}
impl BaConst_usize for Three { fn value() -> u64 { 3 } }
test "wrong length is rejected" {
    let input: Vec<Item> = [Item { field0: 4 }, Item { field0: 5 }]
    let _ = convert<Item, Three>(move input)
}
""")
            result = subprocess.run(["blood", "test", "--engine", "native", "--db", root / "wrong-native"],
                                    cwd=wrong, capture_output=True, text=True, env=env)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("assertion_failed", result.stdout + result.stderr)

    @unittest.skipUnless(Path(os.environ.get("BLOOD_ANYTHING_SERDE_JSON", ROOT.parent / "clones" / "json"), "Cargo.toml").is_file(), "requires the pinned serde_json checkout")
    def test_serde_value_from_owned_array(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            serde_json = Path(os.environ.get("BLOOD_ANYTHING_SERDE_JSON", ROOT.parent / "clones" / "json"))
            (oracle / "Cargo.toml").write_text(f"""[package]
name = "owned-array-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
serde_json = {{ path = "{serde_json.as_posix()}" }}
""")
            (oracle / "src/main.rs").write_text("""use serde_json::Value;
fn main() {
    let converted = Value::from([true, false]);
    let values = converted.as_array().unwrap();
    assert_eq!(values.len(), 2);
    assert_eq!(values[0].as_bool(), Some(true));
    assert_eq!(values[1].as_bool(), Some(false));
    let empty = Value::from(<[bool; 0]>::default());
    assert_eq!(empty.as_array().unwrap().len(), 0);
}
""")
            subprocess.run(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet", "--offline", "--manifest-path", oracle / "Cargo.toml"],
                check=True,
            )
            port = root / "port"
            subprocess.run([*CLI, serde_json / "Cargo.toml", port], check=True)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(todos["value__Value_from_20"])
            (port / "array_test.blood").write_text("""namespace baport
pub struct N2 {}
impl BaConst_usize for N2 { fn value() -> u64 { 2 } }
test "serde Value array conversion direct generic" {
    let input: Vec<bool> = [true, false]
    let converted = value__Value_from_20<bool, N2>(move input)
    assert match converted { .Array { field0: values } => values.len() == 2 && value__Value_as_bool(values[0]).unwrap_or(false) && !value__Value_as_bool(values[1]).unwrap_or(true), _ => false }
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            subprocess.run(["blood", "test", "--engine", "native", "--db", root / "native"],
                           cwd=port, check=True, env=env)
