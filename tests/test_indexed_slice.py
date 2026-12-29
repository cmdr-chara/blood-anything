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

fn add(a: &mut Slots<Data>, k: Key<Data>, fail: bool) -> Result<u32, u8> {
    a[k].values.push(44);
    if fail { return Err(3); }
    Ok(7)
}
fn extend(a: &mut Slots<Data>, k: Key<Data>, fail: bool) -> Result<u32, u8> {
    let tag = add(a, k, fail)?;
    return Ok({
        a[k].values.push(88);
        tag
    });
}
pub fn pushes(i: u8) -> u32 {
    let mut a = initial();
    let pos = (i % 2) as u32;
    let k = Key { pos, tag: PhantomData };
    let mut seen = 1u32;
    a[Key { pos: { seen += 1; pos }, tag: PhantomData }].values.push({ seen *= 4; seen });
    a[Key { pos: { seen += 1; pos }, tag: PhantomData }].serial = { seen *= 4; seen };
    let v = match extend(&mut a, k, i % 5 == 0) { Ok(v) => v, Err(v) => v as u32 };
    let rec = &a.data[pos as usize];
    let mut result = v + 10 * rec.serial + a.bias * 1000 + seen * 10000;
    for &x in &rec.values { result += x; }
    result
}
pub struct World { slots: Slots<Data> }
impl World {
    pub fn by_key(&mut self, k: Key<Data>) -> &mut Data { &mut self.slots[k] }
}
pub fn receiver(i: u8) -> u32 {
    let mut w = World { slots: initial() };
    let k = Key { pos: (i % 2) as u32, tag: PhantomData };
    w.by_key(k).values.push(23);
    w.by_key(k).serial = i as u32;
    let rec = &w.slots.data[k.pos as usize];
    rec.serial + rec.values[1] + w.slots.bias * 1000
}
pub struct Indirect { data: Data }
impl std::ops::Deref for Indirect {
    type Target = Data;
    fn deref(&self) -> &Data { &self.data }
}
impl std::ops::DerefMut for Indirect {
    fn deref_mut(&mut self) -> &mut Data { panic!("must run") }
}
pub fn adjusted(a: &mut Slots<Indirect>, k: Key<Indirect>) {
    a[k].values.push(5);
}
pub struct Plain { inner: Data }
pub fn nested(a: &mut Slots<Plain>, k: Key<Plain>) {
    a[k].inner.values.push(12);
    a[k].inner.serial = 6;
}
pub struct Other { value: Data }
impl Index<u32> for Other {
    type Output = Data;
    fn index(&self, _: u32) -> &Data { &self.value }
}
impl IndexMut<u32> for Other {
    fn index_mut(&mut self, _: u32) -> &mut Data { &mut self.value }
}
pub fn detached(a: &mut Other) { a[4].values.push(10); }
pub fn project<T>(a: &mut Slots<T>, k: Key<T>) -> &mut T { &mut a[k] }
pub fn through(i: u8) -> u32 {
    let mut a = initial();
    let pos = (i % 2) as u32;
    let k = Key { pos, tag: PhantomData };
    project(&mut a, k).values.push(19);
    project(&mut a, k).serial = i as u32;
    let x = &a.data[pos as usize];
    x.values[1] + x.serial + 1000 * a.bias
}
fn mutate(a: &mut Slots<Data>, k: Key<Data>, fail: bool) -> Result<u32, u8> {
    let values = &mut a[k].values;
    values.push(33);
    if fail { return Err(9); }
    let index = values.iter().position(|&x| x == 33).unwrap();
    values.insert(index, 19);
    Ok(values.remove(0))
}
fn route(a: &mut Slots<Data>, k: Key<Data>, fail: bool) -> Result<u32, u8> {
    let n = mutate(a, k, fail)?;
    return Ok({
        let values = &mut project(a, k).values;
        if !values.contains(&19) { values.push(55); }
        values.push(13);
        n
    });
}
pub fn aliases(i: u8) -> u32 {
    let mut a = initial();
    let p = (i % 2) as u32;
    let k = Key { pos: p, tag: PhantomData };
    let got = match route(&mut a, k, i % 5 == 0) { Ok(n) => n, Err(e) => e as u32 };
    let mut v = got;
    for &x in &a.data[p as usize].values { v = v * 64 + x; }
    v + 10000000 * a.bias
}
pub fn transfer(i: u8) -> u32 {
    use std::mem::take as drain;
    let mut a = initial();
    let pos = (i % 2) as u32;
    let mut steps = 0u32;
    let old = drain(&mut a[Key { pos: { steps += 1; pos }, tag: PhantomData }].values);
    let k = Key { pos, tag: PhantomData };
    let again = drain(&mut project(&mut a, k).values);
    let row = &mut a[Key { pos: { steps *= 3; pos }, tag: PhantomData }];
    row.serial = i as u32;
    row.values = vec![i as u32, 2];
    old[0] + again.len() as u32 * 100 + steps * 1000 + a.bias * 10000
        + a.data[0].serial + 100000 * a.data[1].serial + 100 * a.data[pos as usize].values[0]
}
pub fn refused(a: &mut Slots<Indirect>, k: Key<Indirect>) {
    let v = &mut a[k].values;
    v.push(5);
}
pub fn moved(a: &mut Slots<Indirect>, k: Key<Indirect>) -> Vec<u32> {
    std::mem::take(&mut a[k].values)
}
pub fn escape(a: &mut Slots<Data>, k: Key<Data>) {
    let v = &mut a[k].values;
    let moved = v;
    moved.push(5);
}
pub fn captured(a: &mut Slots<Data>, k: Key<Data>) {
    let v = &mut a[k].values;
    let mut f = || v.push(5);
    f();
}
pub struct Trick { pub x: u32 }
impl Default for Trick {
    fn default() -> Self { panic!("must run") }
}
pub struct HoldsTrick { pub inner: Trick }
pub fn take_trick(a: &mut Slots<HoldsTrick>, k: Key<HoldsTrick>) -> Trick {
    std::mem::take(&mut a[k].inner)
}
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
            self.assertEqual(
                report["verified_symbols"],
                ["evaluate", "flow", "pushes", "receiver", "through", "aliases", "transfer"],
            )
            self.assertEqual(report["verified_samples"], 1792)
            self.assertEqual(
                {f["name"]: f["todo"] for f in report["functions"] if f["todo"]},
                {
                    "guarded": "unproven shared index projection",
                    "Indirect_deref_mut": "mutable loan projection",
                    "adjusted": "overloaded index",
                    "detached": "overloaded index",
                    "refused": "local mutable reference alias",
                    "moved": "mem::take place",
                    "escape": "local mutable reference alias",
                    "captured": "local mutable reference alias",
                    "take_trick": "mem::take default",
                },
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
    let index = Key<u32> { pos: 1, tag: () }
    {
        let v = project<u32>(mut b, move index)
        v[0] = 55
    }
    assert b.data[0] == 25 && b.data[1] == 55 && b.bias == 2
    let c = Slots<Plain> { data: [Plain { inner: Data { serial: 8, values: [3] } }], bias: 0 }
    nested(mut c, Key<BaMarker_Plain> { pos: 0, tag: () })
    assert c.bias == 2 && c.data[0].inner.serial == 6
    assert c.data[0].inner.values.len() == 2 && c.data[0].inner.values[1] == 12
}
""")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", Path(tmp) / "db"],
                cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"),
                check=True, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            )
            self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", result.stdout)
