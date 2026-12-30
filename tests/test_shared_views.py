import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


MODEL = """
use std::{cell::Cell, rc::Rc};

pub struct Manager<T> {
    pub count: T,
    pub hidden: Rc<u32>,
    pub flags: Vec<Cell<u32>>,
}
pub struct Context<'a, T> {
    pub sm: &'a Manager<T>,
    pub chars: &'a Manager<T>,
    pub world: &'a mut Manager<T>,
}
pub fn first<T: Copy>(c: &Context<T>) -> T { c.sm.count }
pub fn current(m: &Manager<u32>) -> u32 { m.count }
"""

ADAPTER = """
use model::Context;

pub struct Adapter<'a> { pub cx: &'a Context<'a, u32> }
pub fn sum(a: &Adapter) -> u32 {
    let m = a.cx.sm;
    model::current(m).wrapping_add(a.cx.chars.count)
}
pub fn forward(c: &mut Context<u32>) -> u32 { model::first(c) }
pub fn hidden(a: &Adapter) -> u32 { *a.cx.sm.hidden }
"""

ORACLE = r'''
use model::{Manager, Context};
use adapter::{sum, forward, Adapter};
use std::{cell::Cell, rc::Rc};

fn main() {
    println!("namespace baport");
    for (i, (x, y)) in [(u32::MAX, 1), (3, 9), (u32::MAX, u32::MAX)].into_iter().enumerate() {
        let make = |count| Manager { count, hidden: Rc::new(7), flags: vec![Cell::new(2)] };
        let sm = make(x);
        let chars = make(y);
        let mut world = make(12);
        let mut cx = Context {
            sm: &sm, chars: if x == y { &sm } else { &chars }, world: &mut world,
        };
        let result = forward(&mut cx);
        let a = Adapter { cx: &cx };
        println!("test \"shared views {i}\" {{");
        println!("    let c = ba_model.ContextView<u32> {{");
        println!("        sm: ba_model.ManagerView<u32> {{ count: {x} }},");
        println!("        chars: ba_model.ManagerView<u32> {{ count: {y} }}");
        println!("    }}");
        println!("    assert ba_adapter.forward(mut c) == {result}");
        println!("    assert ba_model.first<u32>(c) == {}", model::first(&cx));
        println!("    let a = ba_adapter.AdapterView {{ cx: c }}");
        println!("    assert ba_adapter.sum(a) == {}\n}}", sum(&a));
        assert_eq!(world.count, 12);
        assert_eq!(Rc::strong_count(&sm.hidden), 1);
        assert_eq!(sm.flags[0].get(), 2);
    }
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class SharedViews(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "out"

    def translate(self, *args):
        subprocess.run([*CLI, *args, self.port], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        report = json.loads((self.port / "translation.json").read_text())
        return {f["name"]: f["todo"] for f in report["functions"]}

    def test_imported_shared_fields_match_rust(self):
        manifest = self.root / "Cargo.toml"
        manifest.write_text('[workspace]\nmembers = ["model", "adapter"]\nresolver = "2"\n')
        for name, code, dep in [
            ("model", MODEL, ""),
            ("adapter", ADAPTER, 'model = { path = "../model" }'),
        ]:
            package = self.root / name
            (package / "src").mkdir(parents=True)
            (package / "Cargo.toml").write_text(
                f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n'
                f'[dependencies]\n{dep}\n'
            )
            (package / "src/lib.rs").write_text(code)
        (self.root / "adapter/src/main.rs").write_text(ORACLE)
        oracle = subprocess.check_output(
            ["cargo", f"+{TOOLCHAIN}", "run", "--quiet", "-p", "adapter"], cwd=self.root, text=True,
        )
        todos = self.translate("--workspace", manifest)
        for name in ("ba_model.first", "ba_model.current", "ba_adapter.sum", "ba_adapter.forward"):
            self.assertIsNone(todos[name], name)
        self.assertIn("Manager.hidden", todos["ba_adapter.hidden"])
        (self.port / "shared_test.blood").write_text(oracle)
        subprocess.run(["blood", "test"], cwd=self.port, check=True)

    def test_unsupported_borrows_and_escapes(self):
        source = self.root / "shared.rs"
        source.write_text(MODEL + """
pub fn hidden(c: &Context<u32>) -> u32 { let m = c.sm; *m.hidden }
pub fn interior(c: &Context<u32>) { c.chars.flags[0].set(1); }
pub fn write(c: &mut Context<u32>) { c.world.count = 7; }
pub fn read_mut(c: &Context<u32>) -> u32 { c.world.count }
pub fn replace(c: &mut Context<u32>) { c.sm = c.chars; }
pub fn swap(c: &mut Context<u32>) { std::mem::swap(&mut c.sm, &mut c.chars); }
pub fn alias(c: &mut Context<u32>) { let x = &mut c.sm; *x = c.chars; }
pub fn equal(c: &Context<u32>) -> bool { std::ptr::eq(c.sm, c.chars) }
pub fn whole<'a>(c: &Context<'a, u32>) -> &'a Manager<u32> { c.sm }
pub fn field<'a>(c: &Context<'a, u32>) -> &'a u32 { let m = c.sm; &m.count }
pub fn wrapped<'a>(c: &Context<'a, u32>) -> Option<&'a u32> { Some(&c.sm.count) }
pub fn store<'a>(c: &Context<'a, u32>, out: &mut Option<&'a u32>) { *out = Some(&c.sm.count); }
pub fn raw(c: &Context<u32>) -> *const u32 { &c.sm.count }
pub fn capture<'a>(c: &Context<'a, u32>) -> impl Fn() -> u32 + 'a {
    let m = c.sm;
    move || m.count
}
""")
        todos = self.translate(source)
        self.assertIsNone(todos["first"])
        for name in ("hidden", "interior", "write", "read_mut", "replace", "swap", "alias",
                     "equal", "whole", "field", "wrapped", "store", "raw", "capture"):
            self.assertTrue(todos[name], name)
        self.assertIn("Manager.hidden", todos["hidden"])
        self.assertIn("Manager.flags", todos["interior"])
        self.assertIn("Context.world", todos["write"])
        self.assertIn("borrowed result", todos["field"])
        self.assertIn("borrowed writeback", todos["store"])
