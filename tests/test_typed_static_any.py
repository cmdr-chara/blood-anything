import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class StaticAny(unittest.TestCase):
    def translate(self, code, *, verify=False, native=None):
        with tempfile.TemporaryDirectory() as folder:
            source = Path(folder) / "objects.rs"
            source.write_text(code)
            port = source.parent / "port"
            args = ["--verify", "--edges", "--count", "64"] if verify else []
            subprocess.run([*CLI, source, port, *args], check=True, stdout=subprocess.PIPE)
            subprocess.run(["blood", "check"], cwd=port, check=True)
            if native:
                (port / "objects_test.blood").write_text(native)
                subprocess.run(["blood", "test", "--engine", "native"], cwd=port, check=True)
            report = json.loads((port / "translation.json").read_text())
            if verify:
                self.assertIn("probe", report["verified_symbols"])
                self.assertGreaterEqual(report["verified_samples"], 64)
            return {f["name"]: f["todo"] for f in report["functions"]}

    def test_rust_identity_and_receiver_order(self):
        items = self.translate(r"""
use std::any::Any;
#[derive(Copy, Clone)] struct A(u32);
#[derive(Copy, Clone)] struct B(u32);
#[derive(Copy, Clone)] struct Wrap<T>(T);
type Alias = A;
fn read(a: &A) -> Option<A> { (a as &dyn Any).downcast_ref::<Alias>().copied() }
pub fn choose<T: Copy>(yes: T, no: T, n: &usize) -> T {
    if (n as &dyn Any).is::<u64>() { no } else { yes }
}
pub fn probe(x: u32) -> u32 {
    let a = A(x % 256);
    let mut calls = 0u32;
    let good = (&{ calls += 1; a } as &dyn Any).is::<Alias>();
    let bad = (&{ calls = calls * 10 + 2; a } as &dyn Any).downcast_ref::<B>().copied();
    let hit = (&{ calls = calls * 10 + 3; a } as &dyn Any).downcast_ref::<A>().copied();
    let miss = (&{ calls = calls * 10 + 4; a } as &dyn Any).is::<B>();
    let w = (&Wrap(4usize) as &dyn Any).is::<Wrap<u64>>();
    let y = (&3u64 as &dyn Any).downcast_ref::<usize>().is_none();
    let n = match read(&a) { Some(z) => z.0, None => 999 };
    let m = match hit { Some(z) => z.0, None => 888 };
    n + m + calls * 1000 + good as u32 + 2 * bad.is_some() as u32 + 4 * miss as u32
        + 8 * w as u32 + 16 * y as u32 + choose(32u32, 64u32, &42)
}
""", verify=True, native=r"""namespace baport
test "generic body compares Rust types even when both lower to u64" {
    assert choose<u32>(7, 9, 42) == 7
    assert choose__u32(5, 8, 1) == 5
    assert probe(17) == 1234083
}
""")
        self.assertFalse(any(items.values()), items)

    def test_concrete_object_projection(self):
        items = self.translate(r"""
use std::any::Any;
trait LuaObject: Any { fn as_any(&self) -> &dyn Any; }
#[derive(Clone, Copy)]
struct ImmutableColor { r: f32, g: f32, b: f32, a: f32 }
impl LuaObject for ImmutableColor { fn as_any(&self) -> &dyn Any { self } }
struct LuaBindingSet { generation: u64, index: usize }
impl LuaObject for LuaBindingSet { fn as_any(&self) -> &dyn Any { self } }
fn color(o: &ImmutableColor) -> Option<ImmutableColor> {
    o.as_any().downcast_ref::<ImmutableColor>().copied()
}
fn binding(o: &LuaBindingSet) -> bool {
    o.as_any().is::<LuaBindingSet>() && o.as_any().downcast_ref::<ImmutableColor>().is_none()
}
pub fn probe(x: u32) -> u32 {
    let c = ImmutableColor { r: (x % 256) as f32, g: 0.0, b: 0.0, a: 1.0 };
    let set = LuaBindingSet { generation: 1, index: x as usize };
    let mut calls = 0;
    let absent = { calls += 1; &set }.as_any().downcast_ref::<ImmutableColor>().is_none();
    let v = match color(&c) { Some(v) => v.r as u32, None => 999 };
    v + 1000 * binding(&set) as u32 + 2000 * c.as_any().downcast_ref::<ImmutableColor>().is_some() as u32
        + 4000 * calls + 8000 * absent as u32 + (set.index % 7) as u32
}
""", verify=True)
        self.assertEqual({name: error for name, error in items.items() if error}, {
            "ImmutableColor_as_any": "escaping borrow",
            "LuaBindingSet_as_any": "escaping borrow",
        })

    def test_reject_unproven_identity_and_escaping_views(self):
        items = self.translate(r"""
use std::any::Any;
trait Object: Any { fn as_any(&self) -> &dyn Any; }
struct Redirect(u32);
impl Object for Redirect { fn as_any(&self) -> &dyn Any { &self.0 } }
struct Effect(u32);
impl Object for Effect { fn as_any(&self) -> &dyn Any { assert!(self.0 > 0); self } }
pub fn redirect(x: &Redirect) -> bool { x.as_any().is::<Redirect>() }
pub fn effect(x: &Effect) -> bool { x.as_any().downcast_ref::<Effect>().is_some() }
pub fn dynamic(x: &dyn Object) -> bool { x.as_any().is::<Effect>() }
pub fn upcast(x: &dyn Object) -> bool { (x as &dyn Any).is::<Effect>() }
pub fn stored(x: &Effect) -> bool { let a = x as &dyn Any; a.is::<Effect>() }
pub fn mutable(x: &mut u32) -> bool { (x as &mut dyn Any).is::<u32>() }
pub fn modify(x: &mut u32) -> bool { (x as &mut dyn Any).downcast_mut::<u32>().is_some() }
pub fn erased(x: &dyn Any) -> bool { x.downcast_ref::<u32>().is_none() }
pub fn conditional(x: &u32, y: &usize, flag: bool) -> bool {
    (if flag { x as &dyn Any } else { y as &dyn Any }).is::<u32>()
}
pub fn escape(x: &u32) -> Option<&u32> { (x as &dyn Any).downcast_ref::<u32>() }
pub fn cell(x: &std::cell::Cell<u32>) -> bool { (x as &dyn Any).is::<std::cell::Cell<u32>>() }
pub fn generic<T: 'static>(x: &u32) -> bool { (x as &dyn Any).is::<T>() }
struct Inner { value: u32 }
struct Outer { inner: Inner }
impl std::ops::Deref for Outer {
    type Target = Inner;
    fn deref(&self) -> &Inner { assert!(self.inner.value != 0); &self.inner }
}
pub fn custom(x: &Outer) -> bool { (&x.value as &dyn Any).is::<u32>() }
""")
        for name in [
            "redirect", "effect", "dynamic", "upcast", "stored", "escape", "cell",
            "generic", "mutable", "modify", "erased", "conditional",
        ]:
            self.assertTrue(items[name], (name, items))
        self.assertEqual(items["custom"], "Any projection through custom dereference")
