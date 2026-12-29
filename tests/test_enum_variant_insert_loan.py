import unittest
from pathlib import Path

import test_enum_variant_keyed_loan as keyed


class EnumVariantInsertLoan(keyed.EnumVariantKeyedLoan):
    """The `entry(key).or_insert(default)` composition: probe-or-insert loans
    through the sorted-pair storage of a tree map enum payload."""

    def test_insert_or_probe_loan(self):
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

pub fn obj_insert<'a>(v: &'a mut Val, key: &str) -> &'a mut Val {
    match v {
        Val::Obj(map) => map.entry(key.to_owned()).or_insert(Val::N(0)),
        _ => panic!("wrong variant"),
    }
}

fn insert_with(v: &mut Val, key: &str, with: u32) {
    let loan = obj_insert(v, key);
    *loan = Val::N(with);
}

fn total(v: &Val) -> u32 {
    match v {
        Val::Obj(map) => map.values().map(|it| match it { Val::N(n) => *n, _ => 0 }).sum(),
        _ => 0,
    }
}

pub fn probe(x: u32) -> u32 {
    let mut inner = BTreeMap::new();
    inner.insert("present".to_string(), Val::N(x % 13));
    let mut owner = Val::Obj(inner);
    // occupied: mutate the existing element through the loan
    insert_with(&mut owner, "present", 100);
    let a = total(&owner);
    // vacant: inserts the default, then mutates it through the loan
    insert_with(&mut owner, "absent", 7);
    let b = total(&owner);
    a * 1000 + b
}
""")
        assert todos is not None
        self.assertIsNone(todos["obj_insert"])
        self.assertIsNone(todos["probe"])

    def test_insert_ordering_preserved(self):
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

pub fn obj_insert<'a>(v: &'a mut Val, key: &str) -> &'a mut Val {
    match v {
        Val::Obj(map) => map.entry(key.to_owned()).or_insert(Val::N(0)),
        _ => panic!("wrong variant"),
    }
}

fn insert_seed(v: &mut Val, key: &str, n: u32) {
    let loan = obj_insert(v, key);
    *loan = Val::N(n);
}

pub fn probe(x: u32) -> u32 {
    let mut owner = Val::Obj(BTreeMap::new());
    let seeds = ["m", "a", "z", "b"];
    for seed in seeds {
        insert_seed(&mut owner, seed, x % 17 + 1);
    }
    let mut total = 0u32;
    match owner {
        Val::Obj(map) => {
            for (i, (_, val)) in map.iter().enumerate() {
                if let Val::N(n) = val {
                    total = total * 31 + (*n) * (i as u32 + 1);
                }
            }
        }
        _ => (),
    }
    total
}
""")
        assert todos is not None
        self.assertIsNone(todos["probe"])

    def test_serde_rebinding_entry_shape(self):
        todos = self.verify("""
use std::collections::BTreeMap;
use std::collections::btree_map::{Entry as EntryImpl, OccupiedEntry as OccImpl, VacantEntry as VacImpl};

pub enum Value { Null, Object(Map), N(u32) }

pub struct Map {
    map: BTreeMap<String, Value>,
}
impl Map {
    pub fn new() -> Self { Map { map: BTreeMap::new() } }
    pub fn entry<S>(&mut self, key: S) -> Entry<'_>
    where S: Into<String> {
        match self.map.entry(key.into()) {
            EntryImpl::Vacant(vacant) => Entry::Vacant(VacantEntry { vacant }),
            EntryImpl::Occupied(occupied) => Entry::Occupied(OccupiedEntry { occupied }),
        }
    }
}

pub enum Entry<'a> {
    Vacant(VacantEntry<'a>),
    Occupied(OccupiedEntry<'a>),
}
pub struct VacantEntry<'a> { vacant: VacImpl<'a, String, Value> }
pub struct OccupiedEntry<'a> { occupied: OccImpl<'a, String, Value> }

impl<'a> VacantEntry<'a> {
    pub fn insert(self, value: Value) -> &'a mut Value { self.vacant.insert(value) }
}
impl<'a> OccupiedEntry<'a> {
    pub fn into_mut(self) -> &'a mut Value { self.occupied.into_mut() }
}
impl<'a> Entry<'a> {
    pub fn or_insert(self, default: Value) -> &'a mut Value {
        match self {
            Entry::Vacant(entry) => entry.insert(default),
            Entry::Occupied(entry) => entry.into_mut(),
        }
    }
}

fn index_or_insert<'a>(key: &str, v: &'a mut Value) -> &'a mut Value {
    if let Value::Null = v {
        *v = Value::Object(Map::new());
    }
    match v {
        Value::Object(map) => map.entry(key.to_owned()).or_insert(Value::Null),
        _ => panic!("cannot access key in JSON"),
    }
}

fn insert_with(v: &mut Value, key: &str, with: u32) {
    let slot = index_or_insert(key, v);
    *slot = Value::N(with);
}

fn total(v: &Value) -> u32 {
    match v {
        Value::Object(m) => m.map.values().map(|it| match it { Value::N(n) => *n, _ => 0 }).sum(),
        _ => 0,
    }
}

pub fn probe(x: u32) -> u32 {
    // vacant on Null owner: the pre-mutation replaces the owner first
    let mut owner = Value::Null;
    insert_with(&mut owner, "first", 100);
    let a = total(&owner);
    // occupied: mutate the existing element
    insert_with(&mut owner, "first", x % 13 + 1);
    let b = total(&owner);
    // second key: insertion ordering
    insert_with(&mut owner, "zz", 7);
    let c = total(&owner);
    a * 1000000 + b * 1000 + c
}
""")
        assert todos is not None
        self.assertIsNone(todos["index_or_insert"])
        self.assertIsNone(todos["probe"])

    def test_string_forwarding_insert(self):
        # The `self[..].index_or_insert(v)` whole-body forward composes the
        # str probe-or-insert loan one level up. Consumption is verified
        # through the free-function-shaped caller, which the transport
        # already handles; the forwarder translation itself is asserted.
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

trait Index {
    fn index_or_insert<'v>(&self, v: &'v mut Val) -> &'v mut Val;
}

impl Index for str {
    fn index_or_insert<'v>(&self, v: &'v mut Val) -> &'v mut Val {
        match v {
            Val::Obj(map) => map.entry(self.to_owned()).or_insert(Val::N(0)),
            _ => panic!("cannot access key"),
        }
    }
}

impl Index for String {
    fn index_or_insert<'v>(&self, v: &'v mut Val) -> &'v mut Val {
        self[..].index_or_insert(v)
    }
}

fn insert_at<'a>(v: &'a mut Val, key: &str) -> &'a mut Val {
    match v {
        Val::Obj(map) => map.entry(key.to_owned()).or_insert(Val::N(0)),
        _ => panic!("cannot access key"),
    }
}

fn insert_with(v: &mut Val, key: &str, with: u32) {
    let loan = insert_at(v, key);
    *loan = Val::N(with);
}

fn total(v: &Val) -> u32 {
    match v {
        Val::Obj(map) => map.values().map(|it| match it { Val::N(n) => *n, _ => 0 }).sum(),
        _ => 0,
    }
}

pub fn probe(x: u32) -> u32 {
    let mut owner = Val::Obj(BTreeMap::new());
    insert_with(&mut owner, "first", 100);
    let a = total(&owner);
    insert_with(&mut owner, "first", x % 13 + 1);
    let b = total(&owner);
    insert_with(&mut owner, "zz", 7);
    let c = total(&owner);
    a * 1000000 + b * 1000 + c
}
""")
        assert todos is not None
        forwarder = [name for name in todos if "String" in name and "index_or_insert" in name]
        assert forwarder, list(todos)
        for name in forwarder:
            self.assertIsNone(todos[name])
        self.assertIsNone(todos["probe"])

    def test_method_call_loan_consumption(self):
        # `key.index_or_insert(v)` is a method call whose loan input sits in
        # a later argument position: the extraction owner is the argument at
        # the loan input, with the receiver counting as position zero.
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

trait Index {
    fn index_or_insert<'v>(&self, v: &'v mut Val) -> &'v mut Val;
}

impl Index for str {
    fn index_or_insert<'v>(&self, v: &'v mut Val) -> &'v mut Val {
        match v {
            Val::Obj(map) => map.entry(self.to_owned()).or_insert(Val::N(0)),
            _ => panic!("cannot access key"),
        }
    }
}

fn insert_with(v: &mut Val, key: &str, with: u32) {
    let loan = key.index_or_insert(v);
    *loan = Val::N(with);
}

fn total(v: &Val) -> u32 {
    match v {
        Val::Obj(map) => map.values().map(|it| match it { Val::N(n) => *n, _ => 0 }).sum(),
        _ => 0,
    }
}

pub fn probe(x: u32) -> u32 {
    let mut owner = Val::Obj(BTreeMap::new());
    insert_with(&mut owner, "first", 100);
    let a = total(&owner);
    insert_with(&mut owner, "first", x % 13 + 1);
    let b = total(&owner);
    insert_with(&mut owner, "zz", 7);
    let c = total(&owner);
    a * 1000000 + b * 1000 + c
}
""")
        assert todos is not None
        self.assertIsNone(todos["insert_with"])
        self.assertIsNone(todos["probe"])

    def test_positive_pure_display_in_insert_panic(self):
        # A formatting implementation made only of a match and formatter
        # writes is part of the panic machinery, as in serde_json::Type.
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

pub struct Type<'a>(&'a Val);
impl std::fmt::Display for Type<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            Val::Obj(_) => f.write_str("object"),
            _ => f.write_str("other"),
        }
    }
}

pub fn obj_insert<'a>(v: &'a mut Val, key: &str) -> &'a mut Val {
    match v {
        Val::Obj(map) => map.entry(key.to_owned()).or_insert(Val::N(0)),
        _ => panic!("wrong variant {}", Type(v)),
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNone(todos["obj_insert"])

    def test_negative_effectful_display_in_insert_panic(self):
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

fn mark() {}

pub struct Evil<'a>(&'a Val);
impl std::fmt::Display for Evil<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        mark();
        f.write_str("evil")
    }
}

pub fn obj_insert<'a>(v: &'a mut Val, key: &str) -> &'a mut Val {
    match v {
        Val::Obj(map) => map.entry(key.to_owned()).or_insert(Val::N(0)),
        _ => panic!("wrong variant {}", Evil(v)),
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["obj_insert"])

    def test_negative_returning_arm_not_panic(self):
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

pub fn obj_insert<'a>(v: &'a mut Val, key: &str) -> &'a mut Val {
    match v {
        Val::Obj(map) => map.entry(key.to_owned()).or_insert(Val::N(0)),
        _ => return v,
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["obj_insert"])

    def test_negative_looping_arm_not_panic(self):
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

pub fn obj_insert<'a>(v: &'a mut Val, key: &str) -> &'a mut Val {
    match v {
        Val::Obj(map) => map.entry(key.to_owned()).or_insert(Val::N(0)),
        _ => loop {},
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["obj_insert"])

    def test_negative_insert_result_escapes(self):
        """The entry itself escaping into a variable is not the immediate
        composition and stays rejected."""
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

pub fn obj_escape<'a>(v: &'a mut Val, key: &str) -> &'a mut Val {
    match v {
        Val::Obj(map) => {
            let e = map.entry(key.to_owned());
            e.or_insert(Val::N(0))
        }
        _ => panic!("wrong variant"),
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["obj_escape"])

    def test_negative_effectful_diverging_arm(self):
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

fn record() { let _keep = 1u32; }

pub fn obj_lenient<'a>(v: &'a mut Val, key: &str) -> &'a mut Val {
    match v {
        Val::Obj(map) => map.entry(key.to_owned()).or_insert(Val::N(0)),
        _ => { record(); panic!("wrong variant") }
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["obj_lenient"])

    def test_negative_user_call_in_panic_arm(self):
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

fn describe(v: &u32) -> u32 { *v }

pub fn obj_lenient<'a>(v: &'a mut Val, key: &str) -> &'a mut Val {
    match v {
        Val::Obj(map) => map.entry(key.to_owned()).or_insert(Val::N(0)),
        Val::N(n) => panic!("wrong variant {}", describe(n)),
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["obj_lenient"])


if __name__ == "__main__":
    unittest.main()
