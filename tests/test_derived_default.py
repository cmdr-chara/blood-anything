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
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hasher};

#[derive(Default)]
pub struct Inner {
    names: HashMap<String, u64>,
    tags: HashSet<u8>,
    count: i32,
    text: String,
}

#[derive(Default)]
pub struct Outer {
    inner: Inner,
    items: Vec<u8>,
    flag: bool,
}

pub fn make_outer() -> Outer {
    Outer::default()
}

impl Outer {
    pub fn text_len(&self) -> usize {
        self.inner.text.len()
    }
}

pub fn inspect_outer(x: &Outer) -> usize {
    x.inner.names.len() + x.inner.tags.len() + x.items.len() + x.text_len()
}

pub fn take_map(mut x: Inner) -> HashMap<String, u64> {
    std::mem::take(&mut x.names)
}

#[derive(Default)]
pub struct GenericBox<T: Default> {
    value: T,
}

pub fn make_generic_u64() -> GenericBox<u64> {
    GenericBox::<u64>::default()
}

pub fn generic_direct<T: Default>() -> T {
    T::default()
}

pub struct Manual {
    value: u64,
}

impl Default for Manual {
    fn default() -> Self {
        Manual { value: 9 }
    }
}

pub fn make_manual() -> Manual {
    Manual::default()
}

pub fn make_generic_manual() -> GenericBox<Manual> {
    GenericBox::<Manual>::default()
}

#[derive(Default)]
pub struct EmptyBuildHasher;

impl BuildHasher for EmptyBuildHasher {
    type Hasher = EmptyHasher;
    fn build_hasher(&self) -> EmptyHasher {
        EmptyHasher
    }
}

pub struct EmptyHasher;
impl Hasher for EmptyHasher {
    fn finish(&self) -> u64 { 0 }
    fn write(&mut self, _bytes: &[u8]) {}
}

#[derive(Default)]
pub struct CustomHasherDefault {
    values: HashMap<u64, u64, EmptyBuildHasher>,
}

pub fn make_custom_hasher() -> CustomHasherDefault {
    CustomHasherDefault::default()
}
'''

ORACLE = SOURCE + r'''
fn main() {
    let outer = make_outer();
    assert_eq!(outer.inner.names.len(), 0);
    assert_eq!(outer.inner.tags.len(), 0);
    assert_eq!(outer.inner.count, 0);
    assert_eq!(outer.inner.text, "");
    assert_eq!(outer.items.len(), 0);
    assert!(!outer.flag);
    assert_eq!(inspect_outer(&outer), 0);
    let inner = Inner { names: HashMap::new(), tags: HashSet::new(), count: 7, text: "keep".into() };
    assert_eq!(take_map(inner).len(), 0);
    assert_eq!(make_generic_u64().value, 0);
    assert_eq!(generic_direct::<u64>(), 0);
    assert!(!generic_direct::<bool>());
    assert_eq!(make_manual().value, 9);
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class DerivedDefault(unittest.TestCase):
    def test_hash_container_fields_and_generic_default(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", root / "oracle-bin"],
                check=True,
            )
            subprocess.run([root / "oracle-bin"], check=True)

            input_rs = root / "input.rs"
            input_rs.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, input_rs, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "make_outer",
                "inspect_outer",
                "take_map",
                "make_generic_u64",
                "generic_direct",
                "make_manual",
            ]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIsNotNone(items["make_generic_manual"]["todo"])
            self.assertIsNotNone(items["make_custom_hasher"]["todo"])

            (port / "default_test.blood").write_text('''namespace baport
// The translator proves the generic body, while the primitive witness is
// supplied here explicitly so the generic body itself is called directly.
impl BaTrait_std_default_Default for u64 {
    fn default() -> u64 { 0 }
}
impl BaTrait_std_default_Default for bool {
    fn default() -> bool { false }
}
test "derived defaults with hash containers" {
    let outer = make_outer()
    assert outer.inner.names.len() == 0
    assert outer.inner.tags.len() == 0
    assert outer.inner.count == 0
    assert outer.inner.text == ""
    assert outer.items.len() == 0
    assert outer.flag == false
    assert inspect_outer(outer) == 0
    let inner = Inner { names: Map.new(), tags: Set.new(), count: 7, text: "keep" }
    let taken = take_map(move inner)
    assert taken.len() == 0
    let boxed = make_generic_u64()
    assert boxed.value == 0
    let direct_u64: u64 = generic_direct<u64>()
    assert direct_u64 == 0
    let direct_bool: bool = generic_direct<bool>()
    assert direct_bool == false
    let manual = make_manual()
    assert manual.value == 9
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "default_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)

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
