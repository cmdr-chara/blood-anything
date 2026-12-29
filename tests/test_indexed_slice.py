import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


SOURCE = """
use std::marker::PhantomData;
use std::ops::{Index, IndexMut};

pub struct Key<T> { pos: u32, tag: PhantomData<fn() -> T> }
impl<T> Copy for Key<T> {}
impl<T> Clone for Key<T> { fn clone(&self) -> Self { panic!("copy only") } }
pub struct Slots<T> { data: Vec<T>, bias: u32 }
pub struct Data { serial: u32, values: Vec<u32> }

impl<T> Slots<T> {
    pub fn read(&self, k: Key<T>) -> &T { &self.data[k.pos as usize] }
    pub fn access(&mut self, k: Key<T>) -> &mut T {
        self.bias += 1;
        &mut self.data[k.pos as usize]
    }
    pub fn forward(&mut self, k: Key<T>) -> &mut T { self.access(k) }
}
impl<T> Index<Key<T>> for Slots<T> {
    type Output = T;
    fn index(&self, k: Key<T>) -> &T { self.read(k) }
}
impl<T> IndexMut<Key<T>> for Slots<T> {
    fn index_mut(&mut self, k: Key<T>) -> &mut T { self.forward(k) }
}
pub fn values(a: &Slots<Data>, k: Key<Data>) -> &[u32] { &a[k].values }
fn initial() -> Slots<Data> {
    Slots {
        data: vec![Data { serial: 7, values: vec![1] }, Data { serial: 8, values: vec![2] }],
        bias: 0,
    }
}
pub fn evaluate(i: u8) -> u32 {
    let mut a = initial();
    let mut seen = 0u32;
    let pos = (i % 2) as u32;
    a[Key { pos: { seen += 1; pos }, tag: PhantomData }] = Data {
        serial: { seen *= 4; seen + 12 }, values: vec![i as u32, 9],
    };
    let v = values(&a, Key { pos, tag: PhantomData });
    a.data[0].serial + 3 * a.data[1].serial + 10 * v[0] + v[1] + a.bias * 100 + seen * 1000
}

fn replace(a: &mut Slots<Data>, k: Key<Data>, fail: bool) -> Result<u32, u8> {
    a[k] = Data { serial: 44, values: vec![21, 22] };
    if fail { return Err(3); }
    Ok(7)
}
fn relay(a: &mut Slots<Data>, k: Key<Data>, fail: bool) -> Result<u32, u8> {
    let tag = replace(a, k, fail)?;
    return Ok({
        a[k] = Data { serial: 38, values: vec![31, 32] };
        tag
    });
}
pub fn flow(i: u8) -> u32 {
    let mut a = initial();
    let k = Key { pos: (i % 2) as u32, tag: PhantomData };
    let out = match relay(&mut a, k, i % 5 == 0) { Ok(v) => v, Err(v) => v as u32 };
    out + 10 * a.data[0].serial + 100 * a.data[1].serial + 10000 * a.bias
}

pub struct Checked { data: Vec<Data> }
impl Index<Key<Data>> for Checked {
    type Output = Data;
    fn index(&self, k: Key<Data>) -> &Data {
        assert!(k.pos != 4);
        &self.data[k.pos as usize]
    }
}
pub fn guarded(a: &Checked, k: Key<Data>) -> &[u32] { &a[k].values }
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class IndexedSlice(unittest.TestCase):
    def test_return_and_update_original_storage(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "slots.rs"
            source.write_text(SOURCE)
            port = Path(tmp) / "port"
            subprocess.run([*CLI, source, port, "--verify", "--edges", "--count", "256"], check=True)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual(report["verified_symbols"], ["evaluate", "flow"])
            self.assertEqual(report["verified_samples"], 512)
            self.assertEqual(
                {f["name"]: f["todo"] for f in report["functions"] if f["todo"]},
                {"guarded": "unproven shared index projection"},
            )
            module = (port / "module.blood").read_text()
            self.assertIn("a.data[(k).pos.to_u64()].values[..]", module)
            self.assertIn("Slots_T__index_mut__Data", module)
            (port / "loans_test.blood").write_text("""
namespace baport
test "forwarded generic loans" {
    let a = Slots<Data> { data: [Data { serial: 8, values: [5] }, Data { serial: 11, values: [] }], bias: 0 }
    let k = Key<Data> { pos: 1, tag: () }
    {
        let v = Slots_T__index_mut<Data>(mut a, move k)
        v[0].serial = 13
    }
    assert a.data[1].serial == 13
    assert a.data[0].serial == 8 && a.bias == 1
    assert values(a, Key<BaMarker_Data> { pos: 1, tag: () }).len() == 0
    let b = Slots<u32> { data: [9, 4], bias: 0 }
    let u = Key<u32> { pos: 0, tag: () }
    {
        let v = Slots_T__forward<u32>(mut b, move u)
        v[0] = 25
    }
    assert b.data[0] == 25 && b.data[1] == 4 && b.bias == 1
    let key = Key<u32> { pos: 1, tag: () }
    assert Slots_T__index<u32>(b, move key) == 4
}
""")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", Path(tmp) / "db"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                check=True, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            )
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result.stdout)
