import json
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class LocalAliases(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.source = Path(tmp.name) / "alias.rs"
        self.port = Path(tmp.name) / "port"

    def verify(self, source):
        self.source.write_text(source)
        subprocess.run([*CLI, self.source, self.port, "--verify", "--edges"], check=True)
        report = json.loads((self.port / "translation.json").read_text())
        self.assertEqual(report["verified_symbols"], ["probe"])
        self.assertEqual(report["verified_samples"], 32)
        return {f["name"]: f["todo"] for f in report["functions"]}

    def test_mutable_constructor_storage(self):
        todos = self.verify("""
struct Reader<'a> { buf: &'a [u8], pos: usize }
impl<'a> Reader<'a> {
    fn new(buf: &'a [u8], calls: &mut u32) -> Self {
        *calls += 1;
        Self { buf, pos: 0 }
    }
    fn read(&mut self) -> u32 {
        let b = self.buf[self.pos];
        self.pos += 1;
        b as u32
    }
}
pub struct Stats { sum: u32 }
pub fn probe(x: u32) -> u32 {
    let bytes = [x as u8, 20, 33];
    let mut calls = 0;
    let r = &mut Reader::new(&bytes, &mut calls);
    let s = &mut Stats { sum: r.read() };
    let slot = &mut s.sum;
    *slot += r.read();
    s.sum + r.pos as u32 * 100 + calls * 1000
}
pub fn rebind(other: &mut Stats) {
    let mut r = &mut Stats { sum: 1 };
    r.sum += 1;
    r = other;
    r.sum += 1;
}
pub fn conditional(a: &mut Stats, b: &mut Stats, left: bool) {
    let r = if left { a } else { b };
    r.sum += 1;
}
""")
        for name in ("conditional", "rebind"):
            self.assertEqual(todos[name], "local mutable reference alias")

    def test_simple_ref_mut_bindings(self):
        todos = self.verify("""
pub struct Stats { sum: u32, extra: u32 }
fn bump(s: &mut Stats) {
    let ref mut a = s.sum;
    let ref mut b = s.extra;
    *a += 3;
    *b += *a;
}
pub fn probe(x: u32) -> u32 {
    let mut s = Stats { sum: x % 50, extra: 7 };
    let ref mut r = s;
    bump(r);
    r.sum += 2;
    s.sum + 100 * s.extra
}
pub fn retarget<'a>(a: &'a mut Stats, b: &'a mut Stats) {
    let mut r = a;
    let ref mut slot = r;
    *slot = b;
    r.sum += 1;
}
""")
        self.assertIsNone(todos["bump"])
        self.assertIsNotNone(todos["retarget"])

    def test_computed_shared_index(self):
        todos = self.verify("""
use std::cell::Cell;
pub struct Room { _occupied: Cell<bool>, level: u32 }
pub struct Floor { rooms: [Room; 2] }
fn room(level: u32) -> Room { Room { _occupied: Cell::new(false), level } }
fn choose(i: &mut usize) -> usize {
    let old = *i;
    *i = 1 - old;
    old
}
fn levels(rooms: &[Room], i: usize) -> u32 {
    let mut at = i;
    let r = &rooms[choose(&mut at)];
    let other = &rooms[at];
    at = i;
    10 * r.level + r.level + 100 * other.level + at as u32
}
pub fn probe(x: u32) -> u32 {
    let mut floor = Floor { rooms: [room(4), room(7)] };
    let i = x as usize % 2;
    let r = &floor.rooms[(x as u8 % 2) as usize];
    let sum = r.level + levels(&floor.rooms, i);
    floor.rooms[i].level += 2;
    sum + floor.rooms[i].level
}
pub fn unstable(i: usize) -> u32 {
    let r = &([room(1), room(2)])[i % 2];
    r.level
}
pub struct Proxy<'a> { rooms: &'a [Room] }
pub fn replace_field<'a>(p: &mut Proxy<'a>, other: &'a [Room], i: usize) -> u32 {
    let r = &p.rooms[i % 2];
    p.rooms = other;
    r.level
}
pub fn replace_inner<'a>(p: &mut &'a [Room], other: &'a [Room], i: usize) -> u32 {
    let r = &p[i % 2];
    *p = other;
    r.level
}
""")
        self.assertIsNone(todos["levels"])
        for name in ("unstable", "replace_field", "replace_inner"):
            self.assertEqual(todos[name], "borrowed place alias")

    def test_shared_field_of_mutable_owner(self):
        todos = self.verify("""
use std::cell::Cell;
pub struct Room { _occupied: Cell<bool>, level: u32 }
pub struct Floor { room: Room, score: u32 }
fn update(f: &mut Floor) {
    let r = &f.room;
    f.score += r.level;
    f.score *= r.level;
    f.room.level += 2;
}
pub fn probe(x: u32) -> u32 {
    let mut floor = Floor {
        room: Room { _occupied: Cell::new(false), level: x % 50 },
        score: 3,
    };
    let first = &floor.room;
    floor.score += first.level;
    update(&mut floor);
    floor.score + floor.room.level
}
pub fn temporary(x: u32) -> u32 {
    let r = &Floor {
        room: Room { _occupied: Cell::new(false), level: x },
        score: 0,
    }.room;
    r.level
}
""")
        self.assertIsNone(todos["update"])
        self.assertEqual(todos["temporary"], "borrowed place alias")

    def test_optional_slice_element_alias(self):
        todos = self.verify("""
pub struct Mode { enabled: bool, timer: u32 }
pub struct Search { modes: [Mode; 2], changed: u32 }
fn pick(i: &mut usize) -> usize {
    let j = *i;
    *i += 1;
    j
}
fn enable(s: &mut Search, index: usize) -> Option<()> {
    let mut i = index;
    let mode = s.modes.get_mut(pick(&mut i))?;
    mode.enabled = true;
    mode.timer += i as u32;
    s.changed += 1;
    Some(())
}
pub fn probe(x: u32) -> u32 {
    let mut s = Search {
        modes: [Mode { enabled: false, timer: 1 }, Mode { enabled: false, timer: 2 }],
        changed: 0,
    };
    let success = enable(&mut s, (x % 4) as usize).is_some();
    s.modes[0].timer + 10 * s.modes[1].timer + 100 * s.changed
        + 1000 * success as u32 + 10000 * s.modes[1].enabled as u32
}
pub struct Custom { _value: u32 }
impl Custom {
    fn get_mut(&mut self, _: usize) -> Option<&mut u32> { None }
}
pub fn custom(s: &mut Custom, i: usize) -> Option<()> {
    let v = s.get_mut(i)?;
    *v = 1;
    Some(())
}
""")
        self.assertIsNone(todos["enable"])
        self.assertEqual(todos["custom"], "local mutable reference alias")

    def test_lazy_slice_element_error(self):
        todos = self.verify("""
fn store(arr: &mut [u32; 2], index: &mut usize, misses: &mut u32) -> Result<(), u32> {
    let i = *index;
    *index += 1;
    let slot = arr.get_mut(i).ok_or_else(|| {
        *misses += 1;
        50 + i as u32
    })?;
    *slot += 5;
    Ok(())
}
pub fn probe(x: u32) -> u32 {
    let mut a = [4, 8];
    let mut at = (x % 4) as usize;
    let mut count = 0;
    let error = match store(&mut a, &mut at, &mut count) {
        Ok(()) => 0,
        Err(code) => code,
    };
    a[0] + a[1] * 10 + count * 1000 + error * 10000 + at as u32 * 1000000
}
pub fn converts(a: &mut [u32], i: usize) -> Result<(), u32> {
    let v = a.get_mut(i).ok_or_else(|| 7u8)?;
    *v = 1;
    Ok(())
}
pub fn generic<T>(arr: &mut [u32; 2], i: usize, _tag: T) -> Result<(), u32> {
    let slot = arr.get_mut(i).ok_or_else(|| 5 + i as u32)?;
    *slot = 6;
    Ok(())
}
pub fn captures(a: &mut [u32], i: usize, text: String) -> Result<(), u32> {
    let v = a.get_mut(i).ok_or_else(move || text.len() as u32)?;
    *v += 1;
    Ok(())
}
""")
        self.assertIsNone(todos["store"])
        self.assertIsNone(todos["generic"])
        self.assertEqual(todos["converts"], "mutable alias error conversion")
        self.assertEqual(todos["captures"], "mutable alias error capture")
        (self.port / "direct_test.blood").write_text("""namespace baport

test "generic mutable element" {
    let a = [1u32, 2u32]
    let ok = try generic<u32>(mut a, 1, 0u32)
    assert ok.is_ok()
    assert a[1] == 6u32
    let bad = try generic<bool>(mut a, 3, true)
    let code: u32 = match bad { .Ok(_) => 0u32, .Err(e) => e.value }
    assert code == 8u32
    assert a[0] == 1u32
    assert a[1] == 6u32
}
""")
        subprocess.run(["blood", "test"], cwd=self.port, check=True)

    def test_rebinding_in_blocks_loops_and_closures(self):
        todos = self.verify("""
use std::cell::Cell;
pub struct Slot { count: u32, _marker: Cell<bool> }
fn slot(x: u32) -> Slot { Slot { count: x, _marker: Cell::new(false) } }
pub fn probe(x: u32) -> u32 {
    let mut a = [slot(x % 32), slot(2)];
    let mut i = 0;
    let mut score = 0;
    while i < 3 {
        let at = i % 2;
        {
            let mut r = &mut a[at];
            r.count += 5;
            let _ = Some(1u32).map(|v| { r.count += v; 0u32 });
        }
        {
            let r = &a[i % 2];
            score = score * 10 + r.count;
        }
        a = [slot(score % 7), slot(score % 5)];
        i += 1;
    }
    score
}
pub fn indirect<'a>(x: &'a mut u32, y: &'a mut u32) {
    let mut r = x;
    { *r += 1; *(&mut r) = y; }
    *r += 10;
}
pub fn shift<'a>(x: &'a mut u32, y: &'a mut u32) {
    loop {
        let mut r = x;
        *r += 1;
        *(&mut r) = y;
        *r += 10;
        break;
    }
}
pub fn closure<'a>(x: &'a mut u32, y: &'a mut u32) {
    let mut r = x;
    let _ = Some(2).map(|_| { r = y; 1 });
    *r += 10;
}
pub fn shared<'a>(mut a: &'a [Slot], b: &'a [Slot], i: usize) -> u32 {
    let r = &a[i % 2];
    { a = b; }
    r.count + a[0].count
}
pub fn shared_loop<'a>(mut a: &'a [Slot], b: &'a [Slot], i: usize) -> u32 {
    let mut n = 0;
    let mut s = 0;
    while n < 2 {
        let r = &a[i % 2];
        a = b;
        s += r.count;
        n += 1;
    }
    s
}
pub trait Retarget<'a> { fn retarget(&mut self, y: &'a mut u32); }
impl<'a> Retarget<'a> for &'a mut u32 {
    fn retarget(&mut self, y: &'a mut u32) { *self = y; }
}
pub fn auto<'a>(x: &'a mut u32, y: &'a mut u32) {
    let mut r = x;
    r.retarget(y);
    *r += 10;
}
""")
        for name in ("indirect", "shift", "closure", "auto"):
            self.assertEqual(todos[name], "local mutable reference alias")
        for name in ("shared", "shared_loop"):
            self.assertEqual(todos[name], "borrowed place alias")
        self.assertIn("mutable reference slot assignment", todos.values())

    def test_overlapping_field_borrows_fail_before_emission(self):
        self.source.write_text("""
struct Stats { sum: u32 }
pub fn overlap() -> u32 {
    let s = &mut Stats { sum: 0 };
    let a = &mut s.sum;
    let b = &mut s.sum;
    *a += 2;
    *b
}
""")
        run = subprocess.run([*CLI, self.source, self.port], capture_output=True, text=True)
        self.assertNotEqual(run.returncode, 0)
        self.assertIn("E0499", run.stderr)
        self.assertFalse((self.port / "port.blood").exists())
