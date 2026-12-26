import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest


SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

SOURCE = r"""
#![allow(dead_code)]
use std::{cell::Cell, rc::Rc};

struct Guard(Rc<Cell<u32>>);
impl Drop for Guard {
    fn drop(&mut self) { self.0.set(self.0.get() + 1); }
}
pub struct Zombie { count: u32, guard: Guard, cells: Vec<Cell<u32>> }
impl Zombie {
    pub fn advance(&mut self, step: u32) {
        self.count = self.count.wrapping_add(step);
    }
}
pub struct Player<H, T> { handle: Rc<H>, step: T }
pub struct Character<T> {
    zombie: Box<Zombie>, player: Box<Player<u32, T>>, shared: Rc<Zombie>,
}
pub fn step<T: Copy>(c: &Character<T>) -> T { c.player.step }
pub fn shared_count<T>(c: &Character<T>) -> u32 { c.shared.count }
pub fn tick(c: &mut Character<u32>) -> u32 {
    let delta = step(c);
    c.zombie.advance(delta);
    if c.zombie.count == 0 { return delta; }
    c.player.step = c.zombie.count.wrapping_add(1);
    let count = &mut c.zombie.count;
    *count = count.wrapping_add(2);
    c.player.step
}
"""

ORACLE = r"""
fn main() {
    for (count, delta) in [(u32::MAX, 1), (1, 7), (u32::MAX, u32::MAX)] {
        let drops = Rc::new(Cell::new(0));
        let make = || Zombie {
            count, guard: Guard(drops.clone()), cells: vec![Cell::new(23)],
        };
        let handle = Rc::new(42);
        let mut c = Character {
            zombie: Box::new(make()),
            player: Box::new(Player { handle: handle.clone(), step: delta }),
            shared: Rc::new(make()),
        };
        let result = tick(&mut c);
        println!("{count} {delta} {result} {} {}", c.zombie.count, step(&c));
        assert_eq!(c.shared.count, count);
        assert_eq!(c.zombie.cells[0].get(), 23);
        assert_eq!(Rc::strong_count(&handle), 2);
        assert_eq!(drops.get(), 0);
        drop(c);
        assert_eq!(drops.get(), 2);
        assert_eq!(Rc::strong_count(&handle), 1);
    }
}
"""


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("rustup")
    and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires Blood and the pinned rustc-dev nightly",
)
class NestedViews(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.port = self.root / "port"

    def translate(self, source):
        path = self.root / "nested.rs"
        path.write_text(source)
        subprocess.run([sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc",
                        path, self.port], check=True)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        report = json.loads((self.port / "translation.json").read_text())
        return {f["name"]: f["todo"] for f in report["functions"]}

    def test_boxed_projections_match_rust(self):
        todos = self.translate(SOURCE)
        for name in ("step", "shared_count", "Zombie_advance", "tick"):
            self.assertIsNone(todos[name])
        oracle = self.root / "oracle.rs"
        oracle.write_text(SOURCE + ORACLE)
        binary = self.root / ("oracle.exe" if sys.platform == "win32" else "oracle")
        subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", oracle, "-o", binary], check=True)
        rows = subprocess.check_output([binary], text=True).splitlines()
        self.assertEqual(len(rows), 3)
        tests = ["namespace baport"]
        for i, row in enumerate(rows):
            count, delta, result, after, next_step = row.split()
            tests.append(f"""
test "nested projections {i}" {{
    let c = CharacterView<u32> {{
        zombie: ZombieView {{ count: {count} }},
        player: PlayerView<u32> {{ step: {delta} }},
        shared: ZombieView {{ count: {count} }}
    }}
    assert step<u32>(c) == {delta}
    assert tick(mut c) == {result}
    assert c.zombie.count == {after}
    assert shared_count<u32>(c) == {count}
    assert step<u32>(c) == {next_step}
}}
""")
        (self.port / "nested_test.blood").write_text("\n".join(tests))
        subprocess.run(["blood", "test", "--engine", "native", "--db", self.root / "nested.db"],
                       cwd=self.port, check=True)

    def test_only_independent_projections(self):
        todos = self.translate(SOURCE + r"""
pub fn own(c: Character<u32>) -> Box<Zombie> { c.zombie }
pub fn escape(c: &Character<u32>) -> &Zombie { &c.zombie }
pub fn swap(a: &mut Character<u32>, b: &mut Character<u32>) {
    std::mem::swap(&mut a.zombie, &mut b.zombie);
}
pub fn replace(a: &mut Character<u32>, b: Box<Zombie>) { a.zombie = b; }
pub fn alias(c: &Character<u32>) -> Rc<Zombie> { Rc::clone(&c.shared) }
pub fn guard(c: &Character<u32>) -> u32 { c.zombie.guard.0.get() }
pub fn interior(c: &Character<u32>) { c.zombie.cells[0].set(8); }
pub fn handle(c: &Character<u32>) -> usize { Rc::strong_count(&c.player.handle) }

// This partially representable generic becomes cloneable when instantiated.
// Its normal Box lowering would try to call .get() on the inline view.
pub struct Payload<T> { number: u32, other: Box<T> }
pub struct Outer<T> { payload: Box<Payload<T>>, n: u32 }
pub fn copied(x: &Outer<u32>) -> u32 { x.payload.number }
""")
        for name in ("own", "escape", "swap", "replace", "alias", "guard", "interior",
                     "handle", "copied"):
            self.assertTrue(todos[name], name)
        self.assertIn("Zombie.guard", todos["guard"])
        self.assertIn("Zombie.cells", todos["interior"])
        self.assertIn("shared", todos["alias"])
