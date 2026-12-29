import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class StructUpdates(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"

    def translate(self, code):
        source = self.root / "updates.rs"
        source.write_text(code)
        subprocess.run([*CLI, source, self.port], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        report = json.loads((self.port / "translation.json").read_text())
        return {f["name"]: f["todo"] for f in report["functions"]}

    def compare(self, code, main):
        oracle = self.root / "oracle.rs"
        oracle.write_text(code + main)
        binary = self.root / ("oracle.exe" if sys.platform == "win32" else "oracle")
        subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", binary], check=True)
        tests = subprocess.check_output([binary], text=True)
        (self.port / "update_test.blood").write_text("namespace baport\n" + tests)
        subprocess.run(["blood", "test"], cwd=self.port, check=True)

    def test_default_mesh(self):
        code = """
use std::rc::Rc;
const CHANNELS: usize = 8;
#[derive(Default)]
struct Mesh {
    name: String,
    vertices: Vec<[f32; 3]>,
    colors: [Option<Vec<[f32; 4]>>; CHANNELS],
    components: [u32; CHANNELS],
    faces: Vec<Vec<u32>>,
}
struct Object { name: String, hidden: Rc<u32> }
pub fn mesh(obj: &Rc<Object>, fallback: &str) -> Mesh {
    let mut name = obj.name.clone();
    if let Some(s) = name.strip_prefix("Geometry::") {
        name = s.to_string();
    }
    Mesh {
        name: if name.is_empty() { fallback.to_string() } else { name },
        ..Default::default()
    }
}
"""
        self.assertIsNone(self.translate(code)["mesh"])
        self.compare(code, r'''
fn main() {
    for (i, s) in ["Geometry::", "Geometry::é", "Other"].into_iter().enumerate() {
        let obj = Rc::new(Object { name: s.to_string(), hidden: Rc::new(4) });
        let m = mesh(&obj, "node");
        println!("test \"mesh {i}\" {{");
        println!("    let obj = ObjectView {{ name: \"{s}\" }}");
        println!("    let m = mesh(obj, \"node\")");
        println!("    assert m.name == \"{}\"", m.name);
        println!("    assert m.vertices.len() == {}", m.vertices.len());
        println!("    assert m.faces.len() == {}", m.faces.len());
        println!("    assert m.colors[7].is_none() == {}", m.colors[7].is_none());
        println!("    assert m.components[7] == {}", m.components[7]);
        println!("    assert obj.name == \"{s}\"\n}}");
    }
}
''')

    def test_evaluation_order_and_early_exit(self):
        code = """
struct Pair { x: u32, y: u32 }
impl Default for Pair {
    fn default() -> Self { Self { x: 7, y: 91 } }
}
fn step(t: &mut u32, d: u32) -> u32 { *t = *t * 10 + d; *t }
fn make(t: &mut u32) -> Pair { Pair { x: 0, y: step(t, 3) } }
pub fn both(t: &mut u32) -> Pair {
    Pair { y: step(t, 1), x: step(t, 2), ..make(t) }
}
pub fn one(t: &mut u32) -> Pair {
    Pair { x: step(t, 1), ..({ step(t, 2); make })(t) }
}
pub fn nested(t: &mut u32) -> Pair {
    Pair { x: step(t, 1), ..Pair { y: step(t, 2), x: step(t, 3) } }
}
pub fn stop(t: &mut u32, quit: bool) -> Pair {
    Pair {
        x: { let n = step(t, 1); if quit { return Pair::default() } n },
        ..({ step(t, 2); Pair::default })()
    }
}
"""
        todos = self.translate(code)
        for name in ("both", "one", "stop"):
            self.assertIsNone(todos[name], name)
        self.compare(code, r'''
fn main() {
    for (i, call) in ["both(mut t)", "one(mut t)", "stop(mut t, true)", "stop(mut t, false)", "nested(mut t)"]
        .into_iter().enumerate()
    {
        let mut t = 0;
        let p = match i {
            0 => both(&mut t),
            1 => one(&mut t),
            4 => nested(&mut t),
            _ => stop(&mut t, i == 2),
        };
        println!("test \"order {i}\" {{");
        println!("    let t: u32 = 0\n    let p = {call}");
        println!("    assert t == {t}");
        println!("    assert p.x == {}\n    assert p.y == {}\n}}", p.x, p.y);
    }
}
''')

    def test_defaults_of_nested_fields(self):
        code = """
#[derive(Copy, Clone)]
struct Matrix { rows: [[u32; 2]; 2] }
impl Default for Matrix {
    fn default() -> Self { Self { rows: [[1, 0], [0, 1]] } }
}
#[derive(Default)]
struct Node {
    name: String,
    transform: Matrix,
    parent: Option<usize>,
    children: Vec<usize>,
    ids: std::collections::HashMap<String, u32>,
}
pub fn node(n: usize) -> Node {
    Node { name: "root".to_string(), parent: Some(n), ..Default::default() }
}
pub fn replace() -> Node {
    Node { transform: Matrix { rows: [[2, 3], [4, 5]] }, ..Node::default() }
}
"""
        todos = self.translate(code)
        for name in ("node", "replace"):
            self.assertIsNone(todos[name], name)
        self.compare(code, r'''
fn main() {
    let a = node(4);
    let b = replace();
    println!("test \"nested defaults\" {{");
    println!("    let a = node(4)\n    let b = replace()");
    println!("    assert a.name == \"{}\"", a.name);
    println!("    assert a.parent.unwrap_or(0) == {}", a.parent.unwrap());
    println!("    assert a.children.len() == {}", a.children.len());
    println!("    assert a.ids.len() == {}", a.ids.len());
    for i in 0..2 {
        for j in 0..2 {
            println!("    assert a.transform.rows[{i}][{j}] == {}", a.transform.rows[i][j]);
            println!("    assert b.transform.rows[{i}][{j}] == {}", b.transform.rows[i][j]);
        }
    }
    println!("}}");
}
''')

    def test_inherited_vector_moves_after_overrides(self):
        code = """
pub struct Log {
    pub count: u32,
    pub rows: Vec<(String, String)>,
}
pub fn finish(mut base: Log, delta: u32) -> Log {
    Log {
        count: {
            base.rows.push(("key".to_owned(), "value".to_owned()));
            base.count.wrapping_add(delta)
        },
        ..base
    }
}
pub fn reuse(base: Log) -> u32 {
    let next = Log { count: 9, ..base };
    base.count.wrapping_add(next.rows.len() as u32)
}
pub struct Guard(pub u8);
impl Drop for Guard { fn drop(&mut self) { panic!() } }
pub struct Effect { count: u32, rows: Vec<Guard> }
pub fn effect(base: Effect) -> Effect { Effect { count: 0, ..base } }
"""
        todos = self.translate(code)
        for name in ("finish", "reuse"):
            self.assertIsNone(todos[name], name)
        self.assertTrue(todos["effect"])
        self.compare(code, r'''
fn main() {
    for count in [0, 11, u32::MAX] {
        let base = || Log { count, rows: vec![("first".into(), "old".into())] };
        let result = finish(base(), 3);
        let value = reuse(base());
        println!("test \"inherited vector {count}\" {{");
        println!("    let a = Log {{ count: {count}, rows: [(\"first\", \"old\")] }}");
        println!("    let b = finish(move a, 3)");
        println!("    assert b.count == {} && b.rows.len() == {}", result.count, result.rows.len());
        for (i, (k, v)) in result.rows.iter().enumerate() {
            println!("    assert b.rows[{i}].0 == {k:?} && b.rows[{i}].1 == {v:?}");
        }
        println!("    assert reuse(move Log {{ count: {count}, rows: [(\"first\", \"old\")] }}) == {value}");
        println!("}}");
    }
}
''')

    def test_existing_places(self):
        code = """
#[derive(Clone, Copy)]
pub struct Params<T: Copy> { timer: u32, data: T }
pub fn renew<T: Copy>(base: &Params<T>, timer: u32) -> Params<T> {
    Params { timer, ..*base }
}
pub fn later(mut base: Params<u32>) -> Params<u32> {
    Params { timer: { base.data = base.data.wrapping_add(1); base.timer }, ..base }
}
pub fn via(p: &Params<u32>) -> u32 { renew(p, 5).data }
pub struct Bag { name: String, count: u32, xy: [u32; 2] }
pub struct Holder { bag: Bag }
pub fn change(h: &Holder) -> Bag {
    Bag { name: "new".to_string(), ..h.bag }
}
pub fn partial(p: Bag) -> Bag { Bag { count: 7, ..p } }
pub fn index(p: &[Params<u32>], i: usize) -> Params<u32> {
    Params { timer: 1, data: 2, ..p[i] }
}
struct Wrapper(Params<u32>);
impl std::ops::Deref for Wrapper {
    type Target = Params<u32>;
    fn deref(&self) -> &Self::Target { panic!() }
}
fn custom(w: &Wrapper) -> Params<u32> { Params { timer: 7, ..**w } }
"""
        todos = self.translate(code)
        for name in ("renew", "later", "via", "change"):
            self.assertIsNone(todos[name], name)
        for name in ("partial", "index", "custom"):
            self.assertTrue(todos[name], name)
        self.compare(code, r'''
fn main() {
    for (i, data) in [42, u32::MAX].into_iter().enumerate() {
        let p = Params { timer: 3, data };
        let r = renew(&p, 9);
        let q = later(p);
        let h = Holder { bag: Bag { name: "old".to_string(), count: data, xy: [17, 5] } };
        let b = change(&h);
        println!("test \"copied fields {i}\" {{");
        println!("    let p = Params<u32> {{ timer: 3, data: {data} }}");
        println!("    let r = renew<u32>(p, 9)\n    let q = later(p)");
        println!("    assert r.data == {}\n    assert r.timer == {}", r.data, r.timer);
        println!("    assert q.data == {}\n    assert q.timer == {}", q.data, q.timer);
        println!("    assert via(p) == {}\n    assert p.timer == {}", via(&p), p.timer);
        println!("    let h = Holder {{ bag: Bag {{ name: \"old\", count: {data}, xy: [17, 5] }} }}");
        println!("    let b = change(h)");
        println!("    assert b.count == {}\n    assert b.xy[0] == {}", b.count, b.xy[0]);
        println!("    assert b.name == \"{}\"\n    assert h.bag.name == \"{}\"\n}}", b.name, h.bag.name);
    }
}
''')

    def test_reject_unrepresented_effects(self):
        todos = self.translate("""
#[derive(Default)]
struct Guard;
impl Drop for Guard { fn drop(&mut self) { panic!() } }
#[derive(Default)]
struct Owned { n: u32, guard: Guard }
fn dropped() -> Owned { Owned { n: 1, ..Default::default() } }
struct Side { n: u32, other: u32 }
impl Default for Side { fn default() -> Self { std::process::abort() } }
fn custom() -> Side { Side { n: 5, other: 3, ..Default::default() } }
#[derive(Default)]
struct Wrapped { side: Side, pos: u32 }
fn overwritten() -> Wrapped {
    Wrapped { side: Side { n: 1, other: 7 }, ..Wrapped::default() }
}
struct Loan<'a> { n: u32, value: &'a mut u32 }
fn loan(x: &mut u32) -> Loan<'_> { Loan { n: 0, value: x } }
fn escapes(x: &mut u32) -> Loan<'_> { Loan { n: 1, ..loan(x) } }
""")
        for name in ("dropped", "custom", "overwritten", "escapes"):
            self.assertTrue(todos[name], name)
