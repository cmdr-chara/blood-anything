import json
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class EnumVariantKeyedLoan(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.source = Path(tmp.name) / "keyed.rs"
        self.port = Path(tmp.name) / "port"

    def verify(self, source, samples=32):
        self.source.write_text(source)
        subprocess.run([*CLI, self.source, self.port, "--verify"], check=True)
        report = json.loads((self.port / "translation.json").read_text())
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], samples)
        return {f["name"]: f["todo"] for f in report["functions"]}

    def test_chained_keyed_loan(self):
        """A match arm `Object(map) => map.get_mut(key)` copy-outs the value at
        the key plus the whole owner; absent keys, nested mutation, Unicode
        keys and a second loan observing the first writeback must match Rust."""
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

pub fn obj_get_mut<'a>(v: &'a mut Val, key: &str) -> Option<&'a mut Val> {
    match v {
        Val::Obj(map) => map.get_mut(key),
        _ => None,
    }
}

fn replace(v: &mut Val, key: &str, with: u32) -> u32 {
    match obj_get_mut(v, key) {
        Some(x) => *x = Val::N(with),
        None => (),
    }
    match v {
        Val::Obj(map) => map.values().map(|it| match it { Val::N(n) => *n, _ => 0 }).sum(),
        _ => 0,
    }
}

pub fn probe(x: u32) -> u32 {
    let mut map = BTreeMap::new();
    map.insert("alpha".to_string(), Val::N(1));
    map.insert("β-unicode".to_string(), Val::N(2));
    map.insert("gamma".to_string(), Val::N(3));
    let mut v = Val::Obj(map);
    let keys = ["alpha", "β-unicode", "gamma"];
    let pick = keys[(x % 3) as usize];
    // Present keys mutate; the writeback must land at the probed key.
    let first = replace(&mut v, pick, x % 17);
    // A second loan observes the writeback of the first.
    let second = replace(&mut v, keys[((x + 1) % 3) as usize], x % 7);
    // An absent key keeps the owner untouched.
    let missed = match obj_get_mut(&mut v, "absent-key") { Some(_) => 100, None => 7 };
    // Wrong variant keeps the owner untouched.
    let mut scalar = Val::N(x % 5);
    let wrong = match obj_get_mut(&mut scalar, "alpha") { Some(_) => 100, None => 7 };
    // Nested values: replace through the loan with a nested object and
    // observe it afterwards.
    let mut inner = BTreeMap::new();
    inner.insert("leaf".to_string(), Val::N(x % 11));
    let mut outer_map = BTreeMap::new();
    outer_map.insert("nested".to_string(), Val::N(0));
    let mut outer = Val::Obj(outer_map);
    let nested = match obj_get_mut(&mut outer, "nested") {
        Some(found) => { *found = Val::Obj(inner); 1 }
        None => 0,
    };
    let nested_total = match outer {
        Val::Obj(map) => map.values().map(|it| match it {
            Val::Obj(inner) => inner.values().map(|l| match l { Val::N(n) => *n, _ => 0 }).sum::<u32>(),
            _ => 0,
        }).sum(),
        _ => 0,
    };
    first * 100000 + second * 10000 + missed * 1000 + wrong * 100 + nested * 10 + nested_total % 10
}
""")
        self.assertIsNone(todos["obj_get_mut"])
        self.assertIsNone(todos["probe"])

    def test_forwarding_wrapper_loan(self):
        """A single-field wrapper method whose whole body forwards to the inner
        map's get_mut with the key unchanged is the same key lookup."""
        todos = self.verify("""
use std::collections::BTreeMap;

pub struct Wrap { inner: BTreeMap<String, Val> }

impl Wrap {
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Val> {
        self.inner.get_mut(key)
    }
}

pub enum Val { Obj(Wrap), N(u32) }

pub fn obj_get_mut<'a>(v: &'a mut Val, key: &str) -> Option<&'a mut Val> {
    match v {
        Val::Obj(map) => map.get_mut(key),
        _ => None,
    }
}

pub fn probe(x: u32) -> u32 {
    let mut inner = BTreeMap::new();
    inner.insert("k".to_string(), Val::N(4));
    let mut v = Val::Obj(Wrap { inner });
    match obj_get_mut(&mut v, "k") {
        Some(found) => *found = Val::N(x % 13),
        None => (),
    }
    match v {
        Val::Obj(w) => w.inner.values().map(|it| match it { Val::N(n) => *n, _ => 0 }).sum(),
        _ => 0,
    }
}
""")
        self.assertIsNone(todos["obj_get_mut"])
        self.assertIsNone(todos["probe"])

    def test_early_return_writeback(self):
        """An early return inside the arm must still fire the deferred
        writeback, exactly like the indexed shape."""
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

pub fn obj_get_mut<'a>(v: &'a mut Val, key: &str) -> Option<&'a mut Val> {
    match v {
        Val::Obj(map) => map.get_mut(key),
        _ => None,
    }
}

fn early(v: &mut Val, key: &str, x: u32) -> u32 {
    match obj_get_mut(v, key) {
        Some(found) => {
            *found = Val::N(x % 9);
            if x % 2 == 0 {
                return 1;
            }
            2
        }
        None => 0,
    }
}

pub fn probe(x: u32) -> u32 {
    let mut map = BTreeMap::new();
    map.insert("k".to_string(), Val::N(1));
    let mut v = Val::Obj(map);
    let tag = early(&mut v, "k", x);
    let total = match v {
        Val::Obj(map) => map.values().map(|it| match it { Val::N(n) => *n, _ => 0 }).sum(),
        _ => 0,
    };
    tag * 100 + total
}
""")
        self.assertIsNone(todos["obj_get_mut"])
        self.assertIsNone(todos["probe"])

    def test_negative_nonforwarding_wrapper(self):
        """A wrapper method that does anything beyond the plain forward is
        not a proven key lookup."""
        todos = self.verify("""
use std::collections::BTreeMap;

pub struct Wrap { inner: BTreeMap<String, Val> }

impl Wrap {
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Val> {
        let _guard = self.inner.len();
        self.inner.get_mut(key)
    }
}

pub enum Val { Obj(Wrap), N(u32) }

pub fn obj_get_mut<'a>(v: &'a mut Val, key: &str) -> Option<&'a mut Val> {
    match v {
        Val::Obj(map) => map.get_mut(key),
        _ => None,
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        self.assertIsNotNone(todos.get("obj_get_mut"))

    def test_negative_nonrecursive_value(self):
        """The copy-out vector is homogeneous, so a map whose value type is
        not the owner itself is rejected."""
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, u32>), N(u32) }

pub fn obj_get_mut<'a>(v: &'a mut Val, key: &str) -> Option<&'a mut u32> {
    match v {
        Val::Obj(map) => map.get_mut(key),
        _ => None,
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        self.assertIsNotNone(todos.get("obj_get_mut"))

    def test_nested_loan_composition(self):
        """A loan extraction whose owner is the element of an enclosing loan
        chains the copy-out: the inner writeback reinserts into the outer
        element copy before the outer writeback reinserts it into the owner,
        exactly the LIFO order Blood defers guarantee."""
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

pub fn obj_get_mut<'a>(v: &'a mut Val, key: &str) -> Option<&'a mut Val> {
    match v {
        Val::Obj(map) => map.get_mut(key),
        _ => None,
    }
}

pub fn probe(x: u32) -> u32 {
    let mut leaf_map = BTreeMap::new();
    leaf_map.insert("leaf".to_string(), Val::N(5));
    let mut inner_val = leaf_map;
    let mut outer_map = BTreeMap::new();
    outer_map.insert("nested".to_string(), Val::Obj(inner_val));
    let mut outer = Val::Obj(outer_map);
    let nested = match obj_get_mut(&mut outer, "nested") {
        Some(inner) => match obj_get_mut(inner, "leaf") {
            Some(leaf) => { *leaf = Val::N(x % 11); 1 }
            None => 0,
        },
        None => 0,
    };
    let total = match outer {
        Val::Obj(map) => map.values().map(|it| match it {
            Val::Obj(inner) => inner.values().map(|l| match l { Val::N(n) => *n, _ => 0 }).sum::<u32>(),
            _ => 0,
        }).sum(),
        _ => 0,
    };
    nested * 100 + total
}
""")
        self.assertIsNone(todos["obj_get_mut"])
        self.assertIsNone(todos["probe"])

    def test_forwarding_extra_param_transparent(self):
        """An extra parameter forwarded unchanged composes fine: it never
        touches the loan machinery because the inner extraction consumes it
        inside the forwarder body."""
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

pub fn obj_probe<'a>(v: &'a mut Val, key: &str, strict: bool) -> Option<&'a mut Val> {
    match v {
        Val::Obj(map) => map.get_mut(key),
        _ => None,
    }
}

pub fn forward_strict<'a>(v: &'a mut Val, key: &str, strict: bool) -> Option<&'a mut Val> {
    obj_probe(v, key, strict)
}

pub fn probe(x: u32) -> u32 {
    let mut inner = BTreeMap::new();
    inner.insert("k".to_string(), Val::N(x % 13));
    let mut outer = Val::Obj(inner);
    let hit = match forward_strict(&mut outer, "k", x % 2 == 0) {
        Some(leaf) => { *leaf = Val::N(7); 1u32 } ,
        None => 0u32,
    };
    let total = match outer {
        Val::Obj(map) => map.values().map(|it| match it { Val::N(n) => *n, _ => 0 }).sum::<u32>(),
        _ => 0,
    };
    hit * 100 + total
}
""")
        self.assertIsNone(todos["forward_strict"])
        self.assertIsNone(todos["probe"])

    def test_negative_forwarding_computed_extra_arg(self):
        """A forwarder passing a computed or literal argument into the
        callee beyond owner and key is an effect the loan rewrite cannot
        transport, so the composition must be rejected."""
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

pub fn obj_get_mut3<'a>(v: &'a mut Val, key: &str, extra: u32) -> Option<&'a mut Val> {
    let _ = extra;
    match v {
        Val::Obj(map) => map.get_mut(key),
        _ => None,
    }
}

pub fn forward_extra<'a>(v: &'a mut Val, key: &str) -> Option<&'a mut Val> {
    obj_get_mut3(v, key, key.len() as u32)
}

pub fn probe(x: u32) -> u32 { x }
""")
        self.assertIsNotNone(todos["forward_extra"])

    def test_negative_forwarding_output_adapted(self):
        """A forwarder whose return type adapts the callee loan output is not
        a transparent forward and must be rejected."""
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

pub fn obj_get_mut<'a>(v: &'a mut Val, key: &str) -> Option<&'a mut Val> {
    match v {
        Val::Obj(map) => map.get_mut(key),
        _ => None,
    }
}

pub fn forward_adapted<'a>(v: &'a mut Val, key: &str, yes: bool) -> Option<&'a mut Val> {
    if yes { obj_get_mut(v, key) } else { obj_get_mut(v, key) }
}

pub fn probe(x: u32) -> u32 { x }
""")
        # the control flow means the body is not a single tail call at all,
        # but even a same-type single-tail version must not over-accept; here
        # the loan projection must stay absent.
        self.assertIsNotNone(todos["forward_adapted"])

    def test_negative_forwarding_custom_deref_arg(self):
        """An argument reaching the callee through a user Deref runs code the
        transparent pass-through cannot represent."""
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

pub struct Owner { inner: Val }
impl std::ops::Deref for Owner {
    type Target = Val;
    fn deref(&self) -> &Val { &self.inner }
}
impl std::ops::DerefMut for Owner {
    fn deref_mut(&mut self) -> &mut Val { &mut self.inner }
}

pub fn obj_get_mut<'a>(v: &'a mut Val, key: &str) -> Option<&'a mut Val> {
    match v {
        Val::Obj(map) => map.get_mut(key),
        _ => None,
    }
}

pub fn forward_deref<'a>(o: &'a mut Owner, key: &str) -> Option<&'a mut Val> {
    obj_get_mut(o, key)
}

pub fn probe(x: u32) -> u32 { x }
""")
        self.assertIsNotNone(todos["forward_deref"])

    def test_forwarding_loan_composition(self):
        """A whole-body forward to another loan-projected function is the
        same loan one level up: callers consume it identically and the
        writeback reaches the owner through both levels."""
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

pub fn obj_get_mut<'a>(v: &'a mut Val, key: &str) -> Option<&'a mut Val> {
    match v {
        Val::Obj(map) => map.get_mut(key),
        _ => None,
    }
}

pub fn string_get_mut<'a>(v: &'a mut Val, key: &String) -> Option<&'a mut Val> {
    obj_get_mut(v, &key[..])
}

pub fn probe(x: u32) -> u32 {
    let mut map = BTreeMap::new();
    map.insert("k".to_string(), Val::N(1));
    map.insert("z".to_string(), Val::N(2));
    let mut v = Val::Obj(map);
    let key = if x % 2 == 0 { "k".to_string() } else { "z".to_string() };
    match string_get_mut(&mut v, &key) {
        Some(found) => *found = Val::N(x % 13),
        None => (),
    }
    // A second loan through the direct function observes the writeback.
    let before = match obj_get_mut(&mut v, "absent") { Some(_) => 100, None => 0 };
    match v {
        Val::Obj(map) => before + map.values().map(|it| match it { Val::N(n) => *n, _ => 0 }).sum::<u32>(),
        _ => 0,
    }
}
""")
        self.assertIsNone(todos["obj_get_mut"])
        self.assertIsNone(todos["string_get_mut"])
        self.assertIsNone(todos["probe"])

    def test_negative_forwarding_effectful_body(self):
        """A forwarder that does anything beyond the single forwarding call
        is not a transparent loan."""
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

pub fn obj_get_mut<'a>(v: &'a mut Val, key: &str) -> Option<&'a mut Val> {
    match v {
        Val::Obj(map) => map.get_mut(key),
        _ => None,
    }
}

pub fn effectful_get_mut<'a>(v: &'a mut Val, key: &String) -> Option<&'a mut Val> {
    let _watch = key.len();
    obj_get_mut(v, &key[..])
}

pub fn probe(x: u32) -> u32 { x }
""")
        self.assertIsNotNone(todos.get("effectful_get_mut"))

    def test_negative_guarded_arm(self):
        """A guarded match arm can run arbitrary effects and change which arm
        fires, so the whole loan shape is rejected."""
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

pub fn obj_get_mut<'a>(v: &'a mut Val, key: &str) -> Option<&'a mut Val> {
    match v {
        Val::Obj(map) if key.len() > 0 => map.get_mut(key),
        _ => None,
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        self.assertIsNotNone(todos.get("obj_get_mut"))

    def test_negative_handwritten_drop(self):
        """Copying the owner out and reconstructing it drops temporary copies
        at points Rust never observes; any handwritten Drop in the owner tree
        makes that observable, so the owner is rejected."""
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }
impl Drop for Val {
    fn drop(&mut self) {}
}

pub fn obj_get_mut<'a>(v: &'a mut Val, key: &str) -> Option<&'a mut Val> {
    match v {
        Val::Obj(map) => map.get_mut(key),
        _ => None,
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        self.assertIsNotNone(todos.get("obj_get_mut"))

    def test_negative_owner_overlap(self):
        """Reading the owner inside the arm would observe the copy-out state,
        not the real owner; the consumption is rejected."""
        source = """
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

pub fn obj_get_mut<'a>(v: &'a mut Val, key: &str) -> Option<&'a mut Val> {
    match v {
        Val::Obj(map) => map.get_mut(key),
        _ => None,
    }
}

pub fn probe(x: u32) -> u32 {
    let mut map = BTreeMap::new();
    map.insert("k".to_string(), Val::N(1));
    let mut v = Val::Obj(map);
    let leaked = match obj_get_mut(&mut v, "k") {
        Some(found) => {
            *found = Val::N(x % 9);
            match &v { Val::N(n) => *n, _ => 0 }
        }
        None => 0,
    };
    leaked
}
"""
        self.source.write_text(source)
        outcome = subprocess.run([*CLI, self.source, self.port, "--verify"], capture_output=True)
        self.assertNotEqual(outcome.returncode, 0)

    def test_negative_wrapper_custom_derefmut(self):
        """A single-field wrapper whose get_mut resolution reaches
        BTreeMap::get_mut through a user DerefMut would run arbitrary code
        the probe never repeats; the shape must be rejected."""
        todos = self.verify("""
use std::collections::BTreeMap;

pub struct Tricky { inner: BTreeMap<String, Val> }
impl std::ops::Deref for Tricky {
    type Target = BTreeMap<String, Val>;
    fn deref(&self) -> &BTreeMap<String, Val> { panic!("effect") }
}
impl std::ops::DerefMut for Tricky {
    fn deref_mut(&mut self) -> &mut BTreeMap<String, Val> { panic!("effect") }
}

pub enum Val { Obj(Tricky), N(u32) }

pub fn obj_get_mut<'a>(v: &'a mut Val, key: &str) -> Option<&'a mut Val> {
    match v {
        Val::Obj(map) => map.get_mut(key),
        _ => None,
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        self.assertIsNotNone(todos.get("obj_get_mut"))

    def test_negative_non_string_keys(self):
        """Keys ordered through user Ord or Borrow implementations never
        match the probe's string ordering; only String keys qualify."""
        todos = self.verify("""
use std::collections::BTreeMap;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub struct K(pub u32);
pub enum Val { Obj(BTreeMap<K, Val>), N(u32) }

pub fn obj_get_mut<'a>(v: &'a mut Val, key: &K) -> Option<&'a mut Val> {
    match v {
        Val::Obj(map) => map.get_mut(key),
        _ => None,
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        self.assertIsNotNone(todos.get("obj_get_mut"))

    def test_negative_forwarding_not_self(self):
        """A forwarding body that reads the field through anything but the
        self parameter itself is not a proven pass-through."""
        todos = self.verify("""
use std::collections::BTreeMap;

pub struct Wrap { inner: BTreeMap<String, Val> }

impl Wrap {
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Val> {
        let alias = &mut *self;
        alias.inner.get_mut(key)
    }
}

pub enum Val { Obj(Wrap), N(u32) }

pub fn obj_get_mut<'a>(v: &'a mut Val, key: &str) -> Option<&'a mut Val> {
    match v {
        Val::Obj(map) => map.get_mut(key),
        _ => None,
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        self.assertIsNotNone(todos.get("obj_get_mut"))

    def test_negative_computed_key(self):
        """A key computed in place cannot be repeated at the caller."""
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

pub fn obj_get_mut<'a>(v: &'a mut Val, key: &str) -> Option<&'a mut Val> {
    match v {
        Val::Obj(map) => map.get_mut(&key[1..]),
        _ => None,
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        self.assertIsNotNone(todos.get("obj_get_mut"))


if __name__ == "__main__":
    unittest.main()
