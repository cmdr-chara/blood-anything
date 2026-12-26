import json
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, installed


ARENA = """
pub struct Collision { value: u32 }
pub trait Arena {
    fn obj_mut(&mut self, i: usize) -> &mut Collision;
}
impl Arena for Vec<Collision> {
    fn obj_mut(&mut self, i: usize) -> &mut Collision { &mut self[i] }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class VecLoanAlias(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.source = Path(tmp.name) / "arena.rs"
        self.port = Path(tmp.name) / "port"

    def test_indexed_projection_writes_through_on_all_exits(self):
        self.source.write_text(ARENA + """
fn bump(o: &mut Collision, fail: bool) -> Result<u32, u32> {
    o.value += 2;
    if fail { return Err(11); }
    Ok(o.value)
}
fn next(i: &mut usize) -> usize {
    let old = *i;
    *i += 1;
    old
}
pub fn edit(v: &mut Vec<Collision>, i: &mut usize, mode: u32) -> Result<u32, u32> {
    let o = v.obj_mut(next(i));
    o.value += 3;
    let r = &mut *o;
    let n = bump(r, mode == 0)?;
    if mode == 1 { return bump(o, false); }
    if mode == 2 { return { o.value = 17; Ok(n) }; }
    o.value += 7;
    Ok(v[0].value)
}
pub fn update<T>(v: &mut Vec<Collision>, i: usize, _tag: T) {
    let o = Arena::obj_mut(v, i);
    let a = &mut o.value;
    *a += 1;
}
pub fn cycle(v: &mut Vec<Collision>) {
    let mut i = 0;
    while i < 6 {
        let o = v.obj_mut(i % 2);
        o.value += 2;
        i += 1;
        if i == 2 { continue; }
        if i == 5 { break; }
        o.value += 3;
    }
    let p = v.obj_mut(0);
    p.value += 11;
    v.push(Collision { value: 21 });
}
pub fn probe(x: u32) -> u32 {
    let mut v = Vec::new();
    v.push(Collision { value: x % 17 });
    v.push(Collision { value: 7 });
    let mut i = (x % 2) as usize;
    let result = match edit(&mut v, &mut i, (x / 2) % 4) {
        Ok(n) => n, Err(code) => code + 50,
    };
    cycle(&mut v);
    v[0].value + v[1].value * 100 + result * 10000 + i as u32 * 1000000
}
pub struct Pair { left: Vec<Collision>, right: Vec<Collision> }
pub fn pair(p: &mut Pair) {
    let left = p.left.obj_mut(0);
    let right = p.right.obj_mut(1);
    left.value += right.value;
    right.value += left.value;
}
pub fn chained(v: &mut Vec<Collision>) {
    let root = &mut *v;
    let o = root.obj_mut(0);
    let moved = o;
    moved.value += 9;
    let saved = &moved.value;
    let x = *saved;
    let a = v.obj_mut(1);
    a.value += x;
}
pub fn retarget<'a>(v: &'a mut Vec<Collision>, other: &'a mut Collision) {
    let mut o = v.obj_mut(1);
    o.value += 1;
    o = other;
    o.value += 2;
}
pub fn computed_owner(v: &mut Vec<Vec<Collision>>, i: usize) {
    let o = v[i].obj_mut(0);
    o.value += 3;
}
pub fn indirect(v: &mut Vec<Collision>) {
    let p = v.obj_mut(v.len() - 1);
    p.value += 2;
}
pub fn replace_owner(v: &mut Vec<Collision>) {
    let o = v.obj_mut(0);
    o.value += 1;
    *v = vec![Collision { value: o.value }];
    let o = v.obj_mut(0);
    o.value += 2;
}
pub fn unresolved<A: Arena + ?Sized>(v: &mut A) {
    let o = v.obj_mut(0);
    o.value += 1;
}
pub fn escape(v: &mut Vec<Collision>) -> &mut Collision {
    let p = v.obj_mut(0);
    p
}
pub fn at(v: &mut Vec<Collision>, i: usize) -> &mut Collision {
    v[0].value += 5;
    &mut v[i]
}
pub fn replace_element(v: &mut Vec<Collision>) {
    let o = at(v, 0);
    *o = Collision { value: o.value + 9 };
}
impl Arena for Vec<Option<Collision>> {
    fn obj_mut(&mut self, i: usize) -> &mut Collision {
        self[i].as_mut().expect("dangling object")
    }
}
pub fn sparse(v: &mut Vec<Option<Collision>>) {
    let o = v.obj_mut(0);
    o.value += 1;
}
pub struct Single { data: Collision }
impl Single {
    fn obj_mut(&mut self) -> &mut Collision { &mut self.data }
}
pub fn field_copy(s: &mut Single) {
    let o = s.obj_mut();
    o.value += 1;
}
pub struct Proxy { objects: Vec<Collision>, calls: usize }
impl std::ops::Deref for Proxy {
    type Target = Vec<Collision>;
    fn deref(&self) -> &Self::Target { &self.objects }
}
impl std::ops::DerefMut for Proxy {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.calls += 1;
        &mut self.objects
    }
}
pub fn implicit_deref(p: &mut Proxy) {
    let o = p.obj_mut(0);
    o.value += 3;
}
""")
        subprocess.run([*CLI, self.source, self.port, "--verify", "--edges"], check=True)
        report = json.loads((self.port / "translation.json").read_text())
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], 32)
        todos = {f["name"]: f["todo"] for f in report["functions"]}
        for name in ("retarget", "computed_owner", "sparse", "field_copy", "unresolved", "implicit_deref"):
            self.assertEqual(todos[name], "local mutable reference alias", name)
        self.assertEqual(todos["escape"], "mutable loan projection")

        (self.port / "direct_test.blood").write_text("""namespace baport

test "returned view and local aliases" {
    let v: Vec<Collision> = []
    v.push(Collision { value: 3 })
    v.push(Collision { value: 4 })
    let view = std__vec__Vec_Collision__obj_mut(mut v, 1)
    view[0].value += 2
    assert v[1].value == 6
    update<u32>(mut v, 1, 0u32)
    update<bool>(mut v, 0, true)
    assert v[0].value == 4
    assert v[1].value == 7
    chained(mut v)
    assert v[0].value == 13
    assert v[1].value == 20
    indirect(mut v)
    assert v[1].value == 22
    replace_element(mut v)
    assert v[0].value == 27
    assert v[1].value == 22
    replace_owner(mut v)
    assert v.len() == 1
    assert v[0].value == 30
}

test "mutations survive failure and returns" {
    let v: Vec<Collision> = []
    v.push(Collision { value: 1 })
    v.push(Collision { value: 9 })
    let i = 0u64
    let bad = try edit(mut v, mut i, 0)
    let code: u32 = match bad { .Ok(_) => 0u32, .Err(e) => e.value }
    assert code == 11
    assert i == 1
    assert v[0].value == 6
    let ok = try edit(mut v, mut i, 1)
    assert ok.is_ok()
    assert i == 2
    assert v[1].value == 16
    i = 0
    let assigned = try edit(mut v, mut i, 2)
    assert assigned.is_ok()
    assert v[0].value == 17
    cycle(mut v)
    assert v.len() == 3
    assert v[0].value == 40
    assert v[1].value == 23
    assert v[2].value == 21
}

test "simultaneous loans on disjoint vector fields" {
    let p = Pair { left: [], right: [] }
    p.left.push(Collision { value: 1 })
    p.right.push(Collision { value: 0 })
    p.right.push(Collision { value: 2 })
    pair(mut p)
    assert p.left[0].value == 3
    assert p.right[1].value == 5
}
""")
        subprocess.run(["blood", "test"], cwd=self.port, check=True)

    def test_indexed_projection_from_struct_fields(self):
        self.source.write_text("""
pub struct Node { front: u32, back: u32 }
pub struct Store { first: Vec<Node>, second: Vec<Node>, calls: u32 }
impl Store {
    fn at(&mut self, id: usize) -> &mut Node {
        self.calls += 1;
        if id < 2 { return &mut self.first[id]; }
        &mut self.second[id - 2]
    }
    pub fn swap(&mut self, id: usize, stop: bool) -> Result<(), u32> {
        let node = self.at(id);
        std::mem::swap(&mut node.front, &mut node.back);
        bump(node, stop)?;
        node.back += 10;
        Ok(())
    }
}
fn bump(node: &mut Node, stop: bool) -> Result<(), u32> {
    node.front += 1;
    if stop { return Err(7); }
    Ok(())
}
pub fn probe(x: u32) -> u32 {
    let mut s = Store {
        first: vec![Node { front: 1, back: 2 }, Node { front: 3, back: 4 }],
        second: vec![Node { front: 5, back: 6 }, Node { front: 7, back: 8 }],
        calls: 0,
    };
    let id = (x % 4) as usize;
    let code = match s.swap(id, x & 4 != 0) { Ok(()) => 0, Err(e) => e };
    let mut score = s.calls * 10 + code;
    let mut i = 0;
    while i < 2 {
        score = score * 10 + s.first[i].front + 20 * s.first[i].back;
        score = score * 10 + s.second[i].front + 20 * s.second[i].back;
        i += 1;
    }
    score
}
pub struct Sparse { items: Vec<Option<Node>> }
impl Sparse {
    fn at(&mut self, id: usize) -> &mut Node {
        self.items[id].as_mut().expect("missing")
    }
    pub fn edit(&mut self, id: usize) {
        let n = self.at(id);
        n.front += 1;
    }
}
""")
        subprocess.run([*CLI, self.source, self.port, "--verify", "--edges"], check=True)
        report = json.loads((self.port / "translation.json").read_text())
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], 32)
        todos = {f["name"]: f["todo"] for f in report["functions"]}
        self.assertEqual(todos["Sparse_at"], "mutable loan projection")
        self.assertEqual(todos["Sparse_edit"], "local mutable reference alias")
        (self.port / "direct_test.blood").write_text("""namespace baport

test "field projection preserves writes on failure and subsequent reuse" {
    let s = Store { first: [Node { front: 1, back: 2 }], second: [Node { front: 3, back: 4 }], calls: 0 }
    let bad = try Store_swap(mut s, 2, true)
    assert bad.is_err()
    assert s.second[0].front == 5
    assert s.second[0].back == 3
    assert s.first[0].front == 1
    let good = try Store_swap(mut s, 0, false)
    assert good.is_ok()
    assert s.first[0].front == 3
    assert s.first[0].back == 11
    assert s.calls == 2
}
""")
        subprocess.run(["blood", "test"], cwd=self.port, check=True)

    def test_last_mut_return_from_vector_field(self):
        self.source.write_text("""
pub struct Node { value: u32 }
pub struct Store { items: Vec<Node> }
impl Store {
    fn append(&mut self, value: u32) -> &mut Node {
        self.items.push(Node { value });
        self.items.last_mut().unwrap()
    }
}
fn bump(n: &mut Node, fail: bool) -> Result<(), u32> {
    n.value += 1;
    if fail { return Err(7); }
    Ok(())
}
pub fn edit<T>(s: &mut Store, value: u32, fail: bool, _tag: T) -> Result<(), u32> {
    let n = s.append(value);
    bump(n, fail)?;
    return { n.value += 2; Ok(()) };
}
pub fn probe(x: u32) -> u32 {
    let mut s = Store { items: Vec::new() };
    s.append(9);
    let code = match edit(&mut s, x % 20, x & 1 == 0, true) {
        Ok(()) => 0, Err(e) => e,
    };
    s.items[0].value * 1000 + s.items[1].value * 10 + code
}
pub fn computed(v: &mut Vec<Store>, i: usize) -> &mut Node {
    v[i].items.last_mut().unwrap()
}
pub mod shadow {
    use super::*;
    trait Other { fn last_mut(&mut self) -> Option<&mut Node>; }
    impl Other for Vec<Node> {
        fn last_mut(&mut self) -> Option<&mut Node> { self.first_mut() }
    }
    pub fn wrong(s: &mut Store) -> &mut Node { s.items.last_mut().unwrap() }
}
""")
        subprocess.run([*CLI, self.source, self.port, "--verify", "--edges"], check=True)
        report = json.loads((self.port / "translation.json").read_text())
        self.assertEqual(report["verified_samples"], 32)
        todos = {f["name"]: f["todo"] for f in report["functions"]}
        for name in ("computed", "wrong"):
            self.assertEqual(todos[name], "mutable loan projection")
        (self.port / "direct_test.blood").write_text("""namespace baport

test "last element remains mutable after append" {
    let s = Store { items: [] }
    let view = Store_append(mut s, 1)
    view[0].value += 5
    let bad = try edit<bool>(mut s, 10, true, false)
    assert bad.is_err()
    let good = try edit<u32>(mut s, 20, false, 0u32)
    assert good.is_ok()
    assert s.items.len() == 3
    assert s.items[0].value == 6
    assert s.items[1].value == 11
    assert s.items[2].value == 23
}
""")
        subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.source.parent / "db"],
            cwd=self.port, check=True,
        )

    def test_slice_end_matches_and_rhs_before_field_lookup(self):
        self.source.write_text("""
pub struct Entry { span: std::ops::Range<usize>, children: Vec<u32> }

pub fn update(x: u64) -> u64 {
    let mut items = vec![Entry { span: 1..3, children: Vec::new() }];
    items.last_mut().expect("item").span.end = {
        items.push(Entry { span: 2..4, children: Vec::new() });
        x as usize
    };
    items.first_mut().unwrap().span.start = 7;
    (items[0].span.start ^ items[0].span.end ^ items[1].span.end) as u64
}

pub fn guarded(x: u32) -> u32 {
    let mut out: Vec<Entry> = Vec::new();
    let mut checks = 0;
    for n in [x, 1, 2, 4] {
        match out.last_mut() {
            Some(entry) if { checks += 1; n % 2 == 0 } => entry.children.push(n),
            _ => out.push(Entry { span: 1..2, children: vec![n] }),
        }
    }
    out[0].children[0] ^ out[1].children[2] ^ out.len() as u32 ^ checks
}

pub fn attach(x: u32) -> u32 {
    let mut root = 0;
    let mut nodes: Vec<Entry> = Vec::new();
    for n in [x, 17] {
        match nodes.first_mut() {
            Some(parent) => parent.children.push(n),
            None => root = n,
        }
        nodes.push(Entry { span: 0..1, children: Vec::new() });
    }
    root ^ nodes[0].children[0]
}

pub fn effectful(items: &mut Vec<Entry>, counter: &mut u32) {
    items.last_mut().expect({ *counter += 1; "item" }).span.end = 3;
}

pub fn escaping(items: &mut Vec<Entry>) -> Option<&mut Entry> {
    match items.first_mut() {
        Some(first) => Some(first),
        None => None,
    }
}
""")
        subprocess.run([*CLI, self.source, self.port, "--verify", "--edges", "--count", "128"], check=True)
        report = json.loads((self.port / "translation.json").read_text())
        self.assertCountEqual(report["verified_symbols"], ["update", "guarded", "attach"])
        self.assertEqual(report["verified_samples"], 384)
        todos = {f["name"]: f["todo"] for f in report["functions"]}
        for name in ("effectful", "escaping"):
            self.assertIsNotNone(todos[name], name)

    def test_rust_rejects_overlapping_owner_access(self):
        for access, code in (
            ("let other = v.obj_mut(1); other.value += 2;", "E0499"),
            ("v.push(Collision { value: 2 });", "E0499"),
            ("let _ = v[1].value;", "E0502"),
            ("*v = Vec::new();", "E0506"),
        ):
            with self.subTest(access=access):
                self.source.write_text(ARENA + f"""
pub fn overlap(v: &mut Vec<Collision>) {{
    let o = v.obj_mut(0);
    {access}
    o.value += 1;
}}
""")
                run = subprocess.run([*CLI, self.source, self.port], capture_output=True, text=True)
                self.assertNotEqual(run.returncode, 0)
                self.assertIn(code, run.stderr)
