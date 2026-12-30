import json
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class EnumVariantIndexedLoan(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.source = Path(tmp.name) / "chained.rs"
        self.port = Path(tmp.name) / "port"

    def verify(self, source, samples=32):
        self.source.write_text(source)
        subprocess.run([*CLI, self.source, self.port, "--verify"], check=True)
        report = json.loads((self.port / "translation.json").read_text())
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], samples)
        return {f["name"]: f["todo"] for f in report["functions"]}

    def test_chained_indexed_loan(self):
        todos = self.verify("""
pub enum Val { Arr(Vec<Val>), N(u32) }

pub fn arr_get_mut(v: &mut Val, i: usize) -> Option<&mut Val> {
    match v {
        Val::Arr(vec) => vec.get_mut(i),
        _ => None,
    }
}

fn replace(v: &mut Val, i: usize, with: u32) -> u32 {
    match arr_get_mut(v, i) {
        Some(x) => *x = Val::N(with),
        None => (),
    }
    match v {
        Val::Arr(items) => items.iter().map(|it| match it { Val::N(n) => *n, _ => 0 }).sum(),
        _ => 0,
    }
}

pub fn probe(x: u32) -> u32 {
    let pick = (x % 3) as usize;
    let mut v = Val::Arr(vec![Val::N(1), Val::N(2), Val::N(3)]);
    let first = replace(&mut v, pick, x % 17);
    // A second loan on the same map observes the writeback of the first.
    let second = replace(&mut v, (pick + 1) % 3, x % 7);
    // Out of bounds and wrong variant keep the owner untouched.
    let missed = match arr_get_mut(&mut v, 9) { Some(_) => 100, None => 7 };
    let mut scalar = Val::N(x % 5);
    let wrong = match arr_get_mut(&mut scalar, 0) { Some(_) => 100, None => 7 };
    first * 1000 + second * 100 + missed * 10 + wrong
}
""")
        self.assertIsNone(todos["arr_get_mut"])
        self.assertIsNone(todos["probe"])

    def test_mutable_binding_index_capture(self):
        todos = self.verify("""
pub enum Val { Arr(Vec<Val>), N(u32) }

pub fn arr_get_mut(v: &mut Val, i: usize) -> Option<&mut Val> {
    match v {
        Val::Arr(vec) => vec.get_mut(i),
        _ => None,
    }
}

pub fn probe(x: u32) -> u32 {
    let mut v = Val::Arr(vec![Val::N(1), Val::N(2)]);
    let mut i: usize = (x % 2) as usize;
    match arr_get_mut(&mut v, i) {
        Some(el) => {
            *el = Val::N(9);
            i = 0;
        }
        None => (),
    }
    match v {
        Val::Arr(items) => items.iter().map(|it| match it { Val::N(n) => *n, _ => 0 }).sum(),
        _ => 0,
    }
}
""")
        self.assertIsNone(todos["arr_get_mut"])
        self.assertIsNone(todos["probe"])

    def test_negative_index_not_param(self):
        self.source.write_text("""
pub enum Val { Arr(Vec<Val>), N(u32) }

pub fn shifted(v: &mut Val, i: usize) -> Option<&mut Val> {
    match v {
        Val::Arr(vec) => vec.get_mut(i + 1),
        _ => None,
    }
}

pub fn probe(x: u32) -> u32 {
    x
}
""")
        subprocess.run([*CLI, self.source, self.port, "--verify"], check=True)
        report = json.loads((self.port / "translation.json").read_text())
        todos = {f["name"]: f["todo"] for f in report["functions"]}
        self.assertEqual(todos["shifted"], "mutable loan projection")

    def test_negative_nonrecursive_element(self):
        self.source.write_text("""
pub enum Val { Arr(Vec<u32>), N(u32) }

pub fn elem_get_mut(v: &mut Val, i: usize) -> Option<&mut u32> {
    match v {
        Val::Arr(vec) => vec.get_mut(i),
        _ => None,
    }
}

pub fn probe(x: u32) -> u32 {
    x
}
""")
        subprocess.run([*CLI, self.source, self.port, "--verify"], check=True)
        report = json.loads((self.port / "translation.json").read_text())
        todos = {f["name"]: f["todo"] for f in report["functions"]}
        self.assertIsNotNone(todos["elem_get_mut"])

    def blocked(self, source, name):
        self.source.write_text(source)
        subprocess.run([*CLI, self.source, self.port], check=True)
        report = json.loads((self.port / "translation.json").read_text())
        todos = {f["name"]: f["todo"] for f in report["functions"]}
        self.assertIsNotNone(todos[name])
        return todos[name]

    def test_serde_shape_receiver_deref(self):
        # The real serde shape: the index is `*self` behind a shared reference
        # receiver, exactly like usize::index_into_mut.
        todos = self.verify("""
pub enum Val { Arr(Vec<Val>), N(u32) }

pub trait Index {
    fn get<'v>(&self, v: &'v mut Val) -> Option<&'v mut Val>;
}

impl Index for usize {
    fn get<'v>(&self, v: &'v mut Val) -> Option<&'v mut Val> {
        match v {
            Val::Arr(vec) => vec.get_mut(*self),
            _ => None,
        }
    }
}

pub fn probe(x: u32) -> u32 {
    let mut v = Val::Arr(vec![Val::N(1), Val::N(2)]);
    let i: usize = (x % 2) as usize;
    match <usize as Index>::get(&i, &mut v) {
        Some(el) => *el = Val::N(9),
        None => (),
    }
    match v {
        Val::Arr(items) => items.iter().map(|it| match it { Val::N(n) => *n, _ => 0 }).sum(),
        _ => 0,
    }
}
""")
        self.assertIsNone(todos["probe"])

    def test_negative_guarded_arm(self):
        self.assertEqual(self.blocked("""
pub enum Val { Arr(Vec<Val>), N(u32) }

pub fn guarded(v: &mut Val, i: usize) -> Option<&mut Val> {
    match v {
        Val::Arr(vec) if i < 3 => vec.get_mut(i),
        _ => None,
    }
}

pub fn probe(x: u32) -> u32 { x }
""", "guarded"), "mutable loan projection")

    def test_negative_custom_drop_owner(self):
        self.assertIsNotNone(self.blocked("""
pub enum Val { Arr(Vec<Val>), N(u32) }

pub struct Guarded;
impl Drop for Guarded {
    fn drop(&mut self) {}
}

pub enum Wrapped { Arr(Vec<Wrapped>), N(u32), G(Guarded) }

pub fn dropped(v: &mut Wrapped, i: usize) -> Option<&mut Wrapped> {
    match v {
        Wrapped::Arr(vec) => vec.get_mut(i),
        _ => None,
    }
}

pub fn probe(x: u32) -> u32 { x }
""", "dropped"))

    def test_negative_custom_deref_index(self):
        self.assertIsNotNone(self.blocked("""
pub enum Val { Arr(Vec<Val>), N(u32) }

pub struct Idx(usize);
impl std::ops::Deref for Idx {
    type Target = usize;
    fn deref(&self) -> &usize { &self.0 }
}

pub fn custom(v: &mut Val, i: Idx) -> Option<&mut Val> {
    match v {
        Val::Arr(vec) => vec.get_mut(*i),
        _ => None,
    }
}

pub fn probe(x: u32) -> u32 { x }
""", "custom"))

    def test_required_index_writeback(self):
        todos = self.verify("""
pub enum Val { Arr(Vec<Val>), N(u32) }

fn slot(v: &mut Val, i: usize) -> &mut Val {
    match v {
        Val::Arr(vec) => vec.get_mut(i).unwrap_or_else(|| panic!("missing")),
        _ => panic!("wrong variant"),
    }
}

fn store(v: &mut Val, i: usize, x: u32) {
    let item = slot(v, i);
    *item = Val::N(x);
}

pub fn probe(x: u32) -> u32 {
    let mut v = Val::Arr(vec![Val::N(2), Val::N(3)]);
    store(&mut v, (x % 2) as usize, x % 17);
    match v {
        Val::Arr(vec) => vec.iter().fold(0, |n, v| match v { Val::N(i) => n * 20 + *i, _ => n }),
        _ => 0,
    }
}
""")
        for name in ("slot", "store", "probe"):
            self.assertIsNone(todos[name])

    def test_required_indexed_loan_and_effectful_preludes(self):
        self.source.write_text("""
pub enum Val { Arr(Vec<Val>), N(u32) }

pub fn arr_index_or_insert(v: &mut Val, i: usize) -> &mut Val {
    match v {
        Val::Arr(vec) => {
            let len = vec.len();
            vec.get_mut(i).unwrap_or_else(|| panic!("missing {} of {}", i, len))
        }
        _ => panic!("wrong variant"),
    }
}

pub fn effectful(v: &mut Val, i: usize) -> &mut Val {
    match v {
        Val::Arr(vec) => {
            vec.push(Val::N(0));
            vec.get_mut(i).unwrap_or_else(|| panic!("missing"))
        }
        _ => panic!("wrong variant"),
    }
}

pub fn looping(v: &mut Val, i: usize) -> &mut Val {
    match v {
        Val::Arr(vec) => vec.get_mut(i).unwrap_or_else(|| loop {}),
        _ => panic!("wrong variant"),
    }
}

pub fn wrong_fallback(v: &mut Val, i: usize) -> &mut Val {
    match v {
        Val::Arr(vec) => vec.get_mut(i).unwrap_or_else(|| panic!("missing")),
        _ => loop {},
    }
}

pub fn effectful_wildcard(v: &mut Val, i: usize) -> &mut Val {
    match v {
        Val::Arr(vec) => vec.get_mut(i).unwrap_or_else(|| panic!("missing")),
        _ => {
            *v = Val::N(0);
            panic!("wrong variant")
        }
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        subprocess.run([*CLI, self.source, self.port], check=True)
        report = json.loads((self.port / "translation.json").read_text())
        todos = {f["name"]: f["todo"] for f in report["functions"]}
        self.assertIsNone(todos["arr_index_or_insert"])
        self.assertEqual(todos["effectful"], "mutable loan projection")
        self.assertEqual(todos["effectful_wildcard"], "mutable loan projection")
        self.assertEqual(todos["looping"], "mutable loan projection")
        self.assertEqual(todos["wrong_fallback"], "mutable loan projection")

    def test_caller_cannot_repeat_computed_index_or_inspect_storage(self):
        self.source.write_text("""
pub enum Val { Arr(Vec<Val>), N(u32) }

pub fn get(v: &mut Val, i: usize) -> Option<&mut Val> {
    match v { Val::Arr(vec) => vec.get_mut(i), _ => None }
}

pub fn computed(v: &mut Val, i: usize) {
    match get(v, i + 1) { Some(x) => *x = Val::N(3), None => () }
}

pub fn guarded(v: &mut Val, i: usize) {
    match get(v, i) {
        Some(x) if matches!(x, Val::N(1)) => *x = Val::N(2),
        _ => (),
    }
}

pub fn change_after_index(v: &mut Val, i: usize, _extra: usize) -> Option<&mut Val> {
    match v { Val::Arr(vec) => vec.get_mut(i), _ => None }
}

pub fn late_arg(v: &mut Val, mut i: usize) {
    match change_after_index(v, i, { i = 1; i }) {
        Some(x) => *x = Val::N(5),
        None => (),
    }
}
""")
        subprocess.run([*CLI, self.source, self.port], check=True)
        report = json.loads((self.port / "translation.json").read_text())
        todos = {f["name"]: f["todo"] for f in report["functions"]}
        self.assertIsNone(todos["get"])
        self.assertEqual(todos["computed"], "mutable loan index not repeatable")
        self.assertEqual(todos["guarded"], "unsupported indexed loan pattern")
        self.assertIsNotNone(todos["change_after_index"])
        self.assertIsNotNone(todos["late_arg"])


if __name__ == "__main__":
    unittest.main()
