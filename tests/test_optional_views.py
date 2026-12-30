import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = """
#![allow(dead_code)]
use std::{cell::RefCell, rc::Rc};
const CHANNELS: usize = 2;
pub struct Mesh {
    vertices: Vec<[f32; 3]>, faces: Vec<u32>, materials: Vec<i32>,
    uvs: [Vec<[f32; 2]>; CHANNELS], names: [String; CHANNELS],
    cells: [RefCell<u32>; CHANNELS],
    faces_start: RefCell<Vec<u32>>,
}
pub struct Geometry { id: u32, mesh: Option<Mesh>, handle: Rc<u32> }
pub fn present(g: &Geometry) -> bool { g.mesh.is_some() }
pub fn count(g: &Geometry) -> usize { g.mesh.as_ref().unwrap().faces.len() }
pub fn channels(g: &Geometry) -> usize {
    let m = g.mesh.as_ref().unwrap();
    m.uvs[1].len() + m.names[1].len()
}
pub fn direct(m: &Mesh) -> usize { m.faces.len() }
pub fn convert_mesh(g: &Geometry) -> u32 {
    if g.mesh.is_none() { return 0; }
    let mesh = g.mesh.as_ref().unwrap();
    if mesh.vertices.is_empty() || mesh.faces.is_empty() { return 1; }
    let ids = &mesh.materials;
    g.id.wrapping_add(ids.len() as u32)
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class OptionalViews(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "out"

    def translate(self, code):
        path = self.root / "views.rs"
        path.write_text(code)
        subprocess.run([*CLI, path, self.port], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        report = json.loads((self.port / "translation.json").read_text())
        return {f["name"]: f["todo"] for f in report["functions"]}

    def compare(self, code, main):
        oracle = self.root / "oracle.rs"
        oracle.write_text(code + main)
        binary = self.root / ("oracle.exe" if sys.platform == "win32" else "oracle")
        subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", binary], check=True)
        tests = subprocess.check_output([binary], text=True)
        (self.port / "views_test.blood").write_text("namespace baport\n" + tests)
        subprocess.run(["blood", "test"], cwd=self.port, check=True)

    def test_only_frozen_fields(self):
        todos = self.translate(SOURCE)
        for name in ("present", "count", "direct", "convert_mesh", "channels"):
            self.assertIsNone(todos[name], name)
        port = (self.port / "port.blood").read_text()
        self.assertIn("fn direct(m: Mesh)", port)
        self.assertIn("mesh: Option<MeshView>", port)
        self.assertNotIn("faces_start", next(s for s in port.splitlines() if "struct MeshView " in s))
        self.compare(SOURCE, r'''
fn main() {
    let handle = Rc::new(9);
    for i in 0..4 {
        let mesh = (i != 0).then(|| Mesh {
            vertices: if i == 1 { vec![] } else { vec![[1.0, 2.0, 3.0]] },
            faces: if i == 2 { vec![] } else { vec![7, 3] },
            materials: vec![2, 7],
            uvs: [Vec::new(), vec![[1.0, 7.0]]],
            names: [String::new(), "Δ".to_string()],
            cells: Default::default(),
            faces_start: RefCell::new(vec![13]),
        });
        let g = Geometry { mesh, id: u32::MAX, handle: handle.clone() };
        let guard = g.mesh.as_ref().map(|m| m.faces_start.borrow_mut());
        println!("test \"optional mesh {i}\" {{");
        if let Some(m) = &g.mesh {
            println!("    let m = MeshView {{ vertices: {:?}, faces: {:?}, materials: {:?}, uvs: {:?}, names: {:?} }}",
                m.vertices, m.faces, m.materials, m.uvs, m.names);
            println!("    let g = GeometryView {{ id: {}, mesh: .Some(move m) }}", g.id);
            println!("    assert count(g) == {}", count(&g));
            println!("    assert channels(g) == {}", channels(&g));
        } else {
            println!("    let g = GeometryView {{ id: {}, mesh: .None }}", g.id);
        }
        println!("    assert convert_mesh(g) == {}", convert_mesh(&g));
        println!("    assert present(g) == {}\n}}", present(&g));
        if let Some(cache) = guard { assert_eq!(*cache, [13]); }
        assert_eq!(Rc::strong_count(&handle), 2);
    }
    assert_eq!(Rc::strong_count(&handle), 1);
}
''')

    def test_pruned_generic_payload(self):
        code = """
use std::rc::Rc;
pub struct Item<T> { pub data: T, pub hidden: Rc<u32> }
pub struct Owner<T> { pub item: Option<Item<T>> }
pub fn read<T: Copy>(owner: &Owner<T>) -> T {
    let item = owner.item.as_ref().unwrap();
    let alias = item;
    alias.data
}
pub fn hidden(owner: &Owner<u32>) -> u32 { *owner.item.as_ref().unwrap().hidden }
"""
        todos = self.translate(code)
        self.assertIsNone(todos["read"])
        self.assertTrue(todos["hidden"])
        self.compare(code, r'''
fn main() {
    let p = Owner { item: Some(Item { data: u32::MAX, hidden: Rc::new(13) }) };
    println!("test \"generic option\" {{");
    println!("    let item = ItemView<u32> {{ data: {} }}", u32::MAX);
    println!("    let p = OwnerView<u32> {{ item: .Some(move item) }}");
    println!("    assert read<u32>(p) == {}\n}}", read(&p));
}
''')

    def test_rc_discriminant_only(self):
        code = """
#![allow(dead_code)]
use std::rc::Rc;
struct Handle<T> { skin: Option<Rc<T>> }
fn present<T>(g: &Handle<T>) -> bool { g.skin.is_some() }
fn absent(g: &Handle<u32>) -> bool { g.skin.is_none() }
fn count(g: &Handle<u32>) -> usize { Rc::strong_count(g.skin.as_ref().unwrap()) }
fn read(g: &Handle<u32>) -> u32 { **g.skin.as_ref().unwrap() }
fn copy_handle(g: &Handle<u32>) -> bool { g.skin.clone().is_some() }
fn take(g: &mut Handle<u32>) -> bool { g.skin.take().is_some() }
fn clear(g: &mut Handle<u32>) { g.skin = None; }
"""
        todos = self.translate(code)
        self.assertIsNone(todos["present"])
        self.assertIsNone(todos["absent"])
        for name in ("count", "read", "copy_handle", "take", "clear"):
            self.assertTrue(todos[name], name)
        self.compare(code, r'''
fn main() {
    let skin = Rc::new(7);
    let weak = Rc::downgrade(&skin);
    for attached in [false, true] {
        let g = Handle { skin: attached.then(|| skin.clone()) };
        let tag = if attached { ".Some(())" } else { ".None" };
        println!("test \"skin {attached}\" {{");
        println!("    let g = HandleView {{ skin: {tag} }}");
        println!("    assert present<u32>(g) == {}", present(&g));
        println!("    assert absent(g) == {}\n}}", absent(&g));
        assert_eq!(weak.strong_count(), 1 + usize::from(attached));
        assert_eq!(weak.weak_count(), 1);
    }
    drop(skin);
    assert!(weak.upgrade().is_none());
}
''')

    def test_optional_shader_name(self):
        code = """
#![allow(dead_code)]
pub struct Script { shader: Option<String> }
pub fn shader_name(s: &Script) -> &str {
    if s.shader.as_deref().is_none_or(|s| s.trim().is_empty()) {
        "basicEffect"
    } else {
        s.shader.as_deref().unwrap()
    }
}
pub fn key(s: &Script) -> String { shader_name(s).trim().to_string() }
struct Custom(String);
impl std::ops::Deref for Custom {
    type Target = str;
    fn deref(&self) -> &str { panic!() }
}
fn custom(s: &Option<Custom>) -> &str { s.as_deref().unwrap() }
fn mutable(s: Option<&mut str>) -> &mut str { s.unwrap() }
fn pointer(s: &Script) -> *const u8 { s.shader.as_deref().unwrap().as_ptr() }
"""
        todos = self.translate(code)
        for name in ("shader_name", "key"):
            self.assertIsNone(todos[name], name)
        for name in ("custom", "mutable", "pointer"):
            self.assertTrue(todos[name], name)
        self.compare(code, r'''
fn main() {
    for (i, shader) in [None, Some(""), Some("   "), Some(" Δ車 "), Some("Basic")].into_iter().enumerate() {
        let script = Script { shader: shader.map(String::from) };
        let value = shader.map(|s| format!(".Some({s:?})")).unwrap_or(".None".to_string());
        println!("test \"shader {i}\" {{");
        println!("    let script = Script {{ shader: {value} }}");
        println!("    assert shader_name(script) == {:?}", shader_name(&script));
        println!("    assert key(script) == {:?}\n}}", key(&script));
    }
}
''')

    def test_optional_fields_preserve_cell_getter(self):
        source = """
use std::{cell::{Ref, RefCell}, rc::Rc};
pub struct State { value: u32, hidden: Rc<u32> }
pub struct Owner {
    state: RefCell<State>,
    skin: Option<Rc<u32>>,
    texture: Option<State>,
}
impl Owner {
    pub fn state(&self) -> Ref<'_, State> { self.state.borrow() }
    pub fn read(&self) -> u32 { self.state().value }
    pub fn hidden(&self) -> u32 { *self.state().hidden }
    pub fn count(&self) -> usize { Rc::strong_count(self.skin.as_ref().unwrap()) }
}
"""
        todos = self.translate(source)
        self.assertIsNone(todos["Owner_read"])
        self.assertIsNone(todos["Owner_state"])
        port = (self.port / "port.blood").read_text()
        self.assertIn("fn Owner_read(this: OwnerView)", port)
        self.assertRegex(port, r"fn Owner_state\(this: BaSharedInput\w+\) -> BaCellGuardShared\w+ needs \{ BaGetCellGuardShared\w+ \}")
        self.assertIn("pub linear struct BaCellGuardShared", port)
        for name in ("Owner_hidden", "Owner_count"):
            self.assertTrue(todos[name], name)
        self.compare(source, r'''
fn main() {
    let handle = Rc::new(8);
    let owner = Owner {
        state: RefCell::new(State { value: 37, hidden: handle.clone() }),
        skin: Some(handle.clone()),
        texture: None,
    };
    let guard = owner.state();
    println!("test \"cell getter\" {{");
    println!("    let o = OwnerView {{ state: .Some(StateView {{ value: {} }}) }}", guard.value);
    println!("    assert Owner_read(o) == {}\n}}", owner.read());
    assert_eq!(Rc::strong_count(&handle), 3);
}
''')

    def test_reject_unchecked_uses(self):
        todos = self.translate(SOURCE + """
fn cache(g: &Geometry) -> usize {
    let mesh = g.mesh.as_ref().unwrap();
    let alias = mesh;
    alias.faces_start.borrow().len()
}
fn cache_mut(g: &Geometry) { g.mesh.as_ref().unwrap().faces_start.borrow_mut().clear(); }
fn cached(g: &Geometry) -> u32 { *g.mesh.as_ref().unwrap().cells[1].borrow() }
fn mutate(g: &mut Geometry) { g.mesh.as_mut().unwrap().faces.push(2); }
fn take(g: &mut Geometry) -> bool { g.mesh.take().is_some() }
fn relay(g: &Geometry) -> usize { direct(g.mesh.as_ref().unwrap()) }
fn handle(g: &Geometry) -> usize { Rc::strong_count(&g.handle) }
fn leak(g: &Geometry) -> &Vec<u32> { &g.mesh.as_ref().unwrap().faces }
fn export<'a>(g: &'a Geometry, slot: &mut Option<&'a Vec<u32>>) {
    *slot = Some(&g.mesh.as_ref().unwrap().faces);
}
fn pattern(g: &Geometry) -> bool {
    if let Some(m) = &g.mesh { m.faces_start.borrow().is_empty() } else { true }
}
""")
        for name in ("cache", "cache_mut", "cached", "mutate", "take", "relay", "handle", "leak", "export", "pattern"):
            self.assertTrue(todos[name], name)
