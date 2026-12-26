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
""")
        subprocess.run([*CLI, self.source, self.port, "--verify", "--edges"], check=True)
        report = json.loads((self.port / "translation.json").read_text())
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], 32)
        todos = {f["name"]: f["todo"] for f in report["functions"]}
        for name in ("retarget", "computed_owner", "sparse", "field_copy", "unresolved"):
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
