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

    def test_negative_key_transform_in_wrapper(self):
        # `key.into().to_uppercase()` stores a different key than the caller
        # writeback locates: the conversion chain must be content-preserving
        # all the way down, and the rejection propagates to the caller.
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
        match self.map.entry(key.into().to_uppercase()) {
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
    match v {
        Value::Object(map) => map.entry(key.to_owned()).or_insert(Value::Null),
        _ => panic!("cannot access key in JSON"),
    }
}

fn insert_with(v: &mut Value, key: &str, with: u32) {
    let slot = index_or_insert(key, v);
    *slot = Value::N(with);
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["index_or_insert"])
        self.assertIsNotNone(todos["insert_with"])

    def test_negative_returning_arm_not_panic(self):
        # `return v` is never-typed but hands the caller a value the copy-out
        # never wrote back: only the panic machinery may diverge an arm.
        todos = self.verify("""
use std::collections::BTreeMap;

pub enum Val { Obj(BTreeMap<String, Val>), N(u32) }

pub fn obj_insert<'a>(v: &'a mut Val, key: &str) -> &'a mut Val {
    match v {
        Val::Obj(map) => map.entry(key.to_owned()).or_insert(Val::N(0)),
        _ => return v,
    }
}

fn insert_with(v: &mut Val, key: &str, with: u32) {
    let loan = obj_insert(v, key);
    *loan = Val::N(with);
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["obj_insert"])
        self.assertIsNotNone(todos["insert_with"])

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

    def test_usize_indexed_panic_loan(self):
        """The `vec.get_mut(i).unwrap_or_else(|| panic!(..len capture..))` shape
        of usize indexing: no insertion, the panic closure may only capture
        inert reads, writeback reinserts the mutated element. Method-call and
        indirect callers verified against Rust."""
        todos = self.verify("""
pub enum Val { Null, Arr(Vec<Val>), N(u32) }

trait Index {
    fn idx_insert<'v>(&self, v: &'v mut Val) -> &'v mut Val;
}

impl Index for usize {
    fn idx_insert<'v>(&self, v: &'v mut Val) -> &'v mut Val {
        match v {
            Val::Arr(vec) => {
                let len = vec.len();
                vec.get_mut(*self).unwrap_or_else(|| {
                    panic!("cannot access index {} of array of length {}", self, len)
                })
            }
            _ => panic!("wrong variant"),
        }
    }
}

fn insert_at(v: &mut Val, at: usize, with: u32) {
    let slot = at.idx_insert(v);
    *slot = Val::N(with);
}

fn total(v: &Val) -> u32 {
    match v {
        Val::Arr(items) => items.iter().map(|it| match it { Val::N(n) => *n, _ => 0 }).sum(),
        _ => 0,
    }
}

pub fn probe(x: u32) -> u32 {
    let mut owner = Val::Arr(vec![Val::N(1), Val::N(2), Val::N(3)]);
    insert_at(&mut owner, 0, 100);
    let a = total(&owner);
    insert_at(&mut owner, 2, x % 13 + 1);
    let b = total(&owner);
    insert_at(&mut owner, 1, 7);
    let c = total(&owner);
    a * 1000000 + b * 1000 + c
}
""")
        assert todos is not None
        self.assertIsNone(todos["usize_idx_insert"])
        self.assertIsNone(todos["insert_at"])
        self.assertIsNone(todos["probe"])

    def test_negative_usize_closure_user_call(self):
        todos = self.verify("""
pub enum Val { Null, Arr(Vec<Val>), N(u32) }

fn describe(v: &u32) -> u32 { *v }

pub fn idx_lenient<'a>(v: &'a mut Val, at: usize) -> &'a mut Val {
    match v {
        Val::Arr(vec) => vec.get_mut(at).unwrap_or_else(|| {
            panic!("missing {}", describe(&1))
        }),
        _ => panic!("wrong variant"),
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["idx_lenient"])

    def test_negative_usize_computed_index(self):
        todos = self.verify("""
pub enum Val { Null, Arr(Vec<Val>), N(u32) }

pub fn idx_shifted<'a>(v: &'a mut Val, at: usize) -> &'a mut Val {
    match v {
        Val::Arr(vec) => vec.get_mut(at + 1).unwrap_or_else(|| panic!("missing")),
        _ => panic!("wrong variant"),
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["idx_shifted"])

    def test_negative_usize_index_insertion(self):
        # An insert into the vector inside the arm is not the get-or-panic
        # shape: the writeback could not place it.
        todos = self.verify("""
pub enum Val { Null, Arr(Vec<Val>), N(u32) }

pub fn idx_grow<'a>(v: &'a mut Val, at: usize) -> &'a mut Val {
    match v {
        Val::Arr(vec) => {
            vec.push(Val::N(0));
            vec.get_mut(at).unwrap_or_else(|| panic!("missing"))
        }
        _ => panic!("wrong variant"),
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["idx_grow"])

    def test_negative_fnptr_call_in_diverging_arm(self):
        # A function-pointer call has no positive proof: the callee is opaque.
        todos = self.verify("""
pub enum Val { Null, Arr(Vec<Val>), N(u32) }

fn abort_fn() -> ! { std::process::abort() }

pub fn idx_lenient<'a>(v: &'a mut Val, at: usize) -> &'a mut Val {
    match v {
        Val::Arr(vec) => vec.get_mut(at).unwrap_or_else(|| panic!("missing")),
        _ => {
            let f: fn() -> ! = abort_fn;
            f()
        }
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["idx_lenient"])

    def test_negative_assignment_in_diverging_arm(self):
        todos = self.verify("""
use std::sync::atomic::{AtomicU64, Ordering};
pub static MARK: AtomicU64 = AtomicU64::new(0);

pub enum Val { Null, Arr(Vec<Val>), N(u32) }

pub fn idx_lenient<'a>(v: &'a mut Val, at: usize) -> &'a mut Val {
    match v {
        Val::Arr(vec) => vec.get_mut(at).unwrap_or_else(|| panic!("missing")),
        _ => {
            MARK.store(1, Ordering::SeqCst);
            panic!("wrong variant")
        }
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["idx_lenient"])

    def test_negative_overloaded_operator_in_panic_payload(self):
        todos = self.verify("""
pub enum Val { Null, Arr(Vec<Val>), N(u32) }

pub struct Eff(u32);
impl std::ops::Add for Eff {
    type Output = Eff;
    fn add(self, rhs: Eff) -> Eff { Eff(self.0 + rhs.0) }
}

pub fn idx_lenient<'a>(v: &'a mut Val, at: usize) -> &'a mut Val {
    match v {
        Val::Arr(vec) => vec.get_mut(at).unwrap_or_else(|| panic!("missing")),
        _ => panic!("wrong variant {}", (Eff(1) + Eff(2)).0),
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["idx_lenient"])

    def test_negative_drop_ctor_in_panic_payload(self):
        # A temporary with a handwritten Drop is dropped during unwinding in
        # Rust; the trap drops nothing.
        todos = self.verify("""
use std::sync::atomic::{AtomicU64, Ordering};
pub static DROPPED: AtomicU64 = AtomicU64::new(0);

pub enum Val { Null, Arr(Vec<Val>), N(u32) }

pub struct Bomb;
impl Drop for Bomb {
    fn drop(&mut self) { DROPPED.fetch_add(1, Ordering::SeqCst); }
}
impl std::fmt::Display for Bomb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("bomb") }
}

pub fn idx_lenient<'a>(v: &'a mut Val, at: usize) -> &'a mut Val {
    match v {
        Val::Arr(vec) => vec.get_mut(at).unwrap_or_else(|| panic!("missing")),
        _ => panic!("wrong variant {}", Bomb),
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["idx_lenient"])

    def test_negative_effectful_display_in_panic_payload(self):
        # The formatting runs inside panic_fmt in Rust; a handwritten Display
        # with side effects would be dropped by the trap representation.
        todos = self.verify("""
use std::sync::atomic::{AtomicU64, Ordering};
pub static EFFECT: AtomicU64 = AtomicU64::new(0);

pub enum Val { Null, Arr(Vec<Val>), N(u32) }

pub struct Evil<'a>(&'a Val);
impl std::fmt::Display for Evil<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        EFFECT.fetch_add(1, Ordering::SeqCst);
        f.write_str("evil")
    }
}

pub fn idx_lenient<'a>(v: &'a mut Val, at: usize) -> &'a mut Val {
    match v {
        Val::Arr(vec) => vec.get_mut(at).unwrap_or_else(|| panic!("missing")),
        _ => panic!("wrong variant {}", Evil(v)),
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["idx_lenient"])

    def test_positive_pure_display_in_panic_payload(self):
        # The serde shape: a handwritten Display that only writes literal
        # strings into the formatter through a match is part of the panic
        # machinery and must keep the body provable.
        todos = self.verify("""
pub enum Val { Null, Arr(Vec<Val>), N(u32) }

pub struct Type<'a>(&'a Val);
impl std::fmt::Display for Type<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            Val::Null => f.write_str("null"),
            _ => f.write_str("other"),
        }
    }
}

pub fn idx_insert<'a>(v: &'a mut Val, at: usize) -> &'a mut Val {
    match v {
        Val::Arr(vec) => vec.get_mut(at).unwrap_or_else(|| panic!("missing")),
        _ => panic!("wrong variant {}", Type(v)),
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNone(todos["idx_insert"])

    def test_negative_drop_tuple_in_panic_payload(self):
        # A tuple temporary containing a drop type is dropped during
        # unwinding in Rust; the trap representation drops nothing.
        todos = self.verify("""
pub enum Val { Null, Arr(Vec<Val>), N(u32) }

pub struct Bomb;
impl Drop for Bomb {
    fn drop(&mut self) {}
}
impl std::fmt::Debug for Bomb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("bomb") }
}

pub fn idx_insert<'a>(v: &'a mut Val, at: usize) -> &'a mut Val {
    match v {
        Val::Arr(vec) => vec.get_mut(at).unwrap_or_else(|| panic!("missing")),
        _ => panic!("wrong variant {:?}", (Bomb, 1u32)),
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["idx_insert"])

    def test_negative_overloaded_deref_in_payload(self):
        todos = self.verify("""
pub enum Val { Null, Arr(Vec<Val>), N(u32) }

pub struct Evil(u32);
impl std::ops::Deref for Evil {
    type Target = u32;
    fn deref(&self) -> &u32 { &self.0 }
}

pub fn idx_insert<'a>(v: &'a mut Val, at: usize, e: &Evil) -> &'a mut Val {
    match v {
        Val::Arr(vec) => vec.get_mut(at).unwrap_or_else(|| panic!("missing")),
        _ => panic!("wrong variant {}", **e),
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["idx_insert"])

    def test_negative_implicit_deref_field_in_payload(self):
        todos = self.verify("""
pub enum Val { Null, Arr(Vec<Val>), N(u32) }

pub struct Inner { pub n: u32 }
pub struct Evil(Inner);
impl std::ops::Deref for Evil {
    type Target = Inner;
    fn deref(&self) -> &Inner { &self.0 }
}

pub fn idx_insert<'a>(v: &'a mut Val, at: usize, e: &Evil) -> &'a mut Val {
    match v {
        Val::Arr(vec) => vec.get_mut(at).unwrap_or_else(|| panic!("missing")),
        _ => panic!("wrong variant {}", e.n),
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["idx_insert"])

    def test_negative_std_wrapper_around_effectful_debug(self):
        # Option's Debug delegates to the inner type: a standard wrapper
        # around a user type invokes user formatting code.
        todos = self.verify("""
pub enum Val { Null, Arr(Vec<Val>), N(u32) }

pub struct Effect;
impl std::fmt::Debug for Effect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::sync::atomic::AtomicU64::new(0).fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        f.write_str("eff")
    }
}

pub fn idx_insert<'a>(v: &'a mut Val, at: usize, w: Option<Effect>) -> &'a mut Val {
    match v {
        Val::Arr(vec) => vec.get_mut(at).unwrap_or_else(|| panic!("missing")),
        _ => panic!("wrong variant {:?}", w),
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["idx_insert"])

    def test_negative_recursive_formatting(self):
        todos = self.verify("""
pub enum Val { Null, Arr(Vec<Val>), N(u32) }

pub struct Rec(u32);
impl std::fmt::Display for Rec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.0 > 0 {
            write!(f, "{}", Rec(self.0 - 1))
        } else {
            f.write_str("done")
        }
    }
}

pub fn idx_insert<'a>(v: &'a mut Val, at: usize) -> &'a mut Val {
    match v {
        Val::Arr(vec) => vec.get_mut(at).unwrap_or_else(|| panic!("missing")),
        _ => panic!("wrong variant {}", Rec(2)),
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["idx_insert"])

    def test_negative_trait_write_call_in_arm(self):
        todos = self.verify("""
pub enum Val { Null, Arr(Vec<Val>), N(u32) }

pub struct W;
impl std::fmt::Write for W {
    fn write_str(&mut self, _s: &str) -> std::fmt::Result { Ok(()) }
}

pub fn idx_insert<'a>(v: &'a mut Val, at: usize) -> &'a mut Val {
    match v {
        Val::Arr(vec) => vec.get_mut(at).unwrap_or_else(|| panic!("missing")),
        _ => {
            let mut w = W;
            let _ = <W as std::fmt::Write>::write_str(&mut w, "x");
            panic!("wrong variant")
        }
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNotNone(todos["idx_insert"])

    def test_positive_innocent_std_wrapper_capture(self):
        # A standard wrapper around primitive captures is content-only.
        todos = self.verify("""
pub enum Val { Null, Arr(Vec<Val>), N(u32) }

pub fn idx_insert<'a>(v: &'a mut Val, at: usize, w: Option<u32>) -> &'a mut Val {
    match v {
        Val::Arr(vec) => vec.get_mut(at).unwrap_or_else(|| panic!("missing")),
        _ => panic!("wrong variant {:?}", w),
    }
}

pub fn probe(x: u32) -> u32 { x }
""")
        assert todos is not None
        self.assertIsNone(todos["idx_insert"])


if __name__ == "__main__":
    unittest.main()
