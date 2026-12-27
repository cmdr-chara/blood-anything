import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
pub trait Unit: Copy { type Digit: Copy; }
impl Unit for i32 { type Digit = u16; }
impl Unit for i64 { type Digit = u32; }

pub trait Read: Copy {
    type Value: Unit;
    fn pack(&self, d: <Self::Value as Unit>::Digit) -> Vec<<Self::Value as Unit>::Digit> {
        vec![d]
    }
}
impl Read for u8 { type Value = i32; }
impl Read for u16 { type Value = i64; }

pub trait Store: Copy {
    type Stored: Copy;
    fn get(self) -> Self::Stored;
}
impl Store for u32 {
    type Stored = u16;
    fn get(self) -> u16 { self as u16 }
}
impl Store for u64 {
    type Stored = u32;
    fn get(self) -> u32 { (self as u32).wrapping_add(17) }
}

pub fn fetch<C, I: Read>(_r: I, c: C) -> <I::Value as Unit>::Digit
where C: Store<Stored = <I::Value as Unit>::Digit> {
    c.get()
}

pub fn forward<J: Read, S: Store<Stored = <J::Value as Unit>::Digit>>(r: J, s: S)
    -> <J::Value as Unit>::Digit {
    fetch(r, s)
}

pub fn narrow(c: u32) -> u16 { forward(0u8, c) }
pub fn wide(c: u64) -> u32 { forward(0u16, c) }
pub fn packed(c: u16) -> Vec<u16> { 0u8.pack(c) }
"""

ORACLE = r"""
fn main() {
    println!("namespace baport");
    macro_rules! probe {
        ($reader:ty, $unit:ty, $store:ty, $digit:ty, $caller:ident) => {{
            let (reader, unit) = (stringify!($reader), stringify!($unit));
            let (store, digit) = (stringify!($store), stringify!($digit));
            for c in [0, 1, 65537, <$store>::MAX] {
                let d = fetch(0 as $reader, c);
                let forwarded = forward(0 as $reader, c);
                let expected = $caller(c);
                let packed = (0 as $reader).pack(d);
                println!("test \"projection {reader} {c}\" {{");
                println!("    assert fetch<{store}, {unit}, {reader}, {digit}>(move 0, move {c}{store}) == {d}{digit}");
                println!("    assert forward<{unit}, {reader}, {store}, {digit}>(move 0, move {c}{store}) == {forwarded}{digit}");
                println!("    assert fetch__{store}_{reader}(0, {c}{store}) == {d}{digit}");
                println!("    assert forward__{reader}_{store}(0, {c}{store}) == {forwarded}{digit}");
                println!("    assert {}({c}{store}) == {expected}{digit}", stringify!($caller));
                println!("    let values = pack<{unit}, {reader}, {digit}>(0, move {d}{digit})");
                println!("    assert values.len() == 1");
                println!("    assert values[0] == {}{digit}", packed[0]);
                println!("}}");
            }
        }}
    }
    probe!(u8, i32, u32, u16, narrow);
    probe!(u16, i64, u64, u32, wide);
    println!("test \"default method specialization\" {{");
    println!("    assert pack__u8(0, 19)[0] == {}u16", 0u8.pack(19)[0]);
    println!("    assert packed(19)[0] == {}u16", packed(19)[0]);
    println!("}}");
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class NestedProjections(unittest.TestCase):
    def translate(self, source):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"
        path = self.root / "lib.rs"
        path.write_text(source)
        subprocess.run([*CLI, path, self.port], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check", "--json", "--all-errors"], cwd=self.port,
                       check=True, stdout=subprocess.DEVNULL)
        return json.loads((self.port / "translation.json").read_text())

    def test_nested_result_and_equality(self):
        report = self.translate(SOURCE)
        self.assertEqual(report["blocked"], 0, report["functions"])
        source = self.root / "oracle.rs"
        source.write_text(SOURCE + ORACLE)
        exe = self.root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024",
                        source, "-o", exe], check=True)
        (self.port / "oracle_test.blood").write_bytes(subprocess.check_output([exe]))
        result = subprocess.run(
            ["blood", "test", "--engine", "native"], cwd=self.port, text=True,
            env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True,
        )
        output = result.stdout + result.stderr
        self.assertEqual(result.returncode, 0, output)
        self.assertIn("executed=9 passed=9 failed=0 skipped=0 refused=0", output)

    def test_colliding_associated_names(self):
        report = self.translate(SOURCE + r"""
pub trait Other { type Digit; }
pub fn collide<I: Read>(a: <I::Value as Unit>::Digit, b: <I::Value as Other>::Digit)
    -> (<I::Value as Unit>::Digit, <I::Value as Other>::Digit)
where I::Value: Other {
    (a, b)
}
""")
        blocked = [f["name"] for f in report["functions"] if f["todo"]]
        self.assertEqual(blocked, ["collide"])
