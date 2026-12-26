import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class MutablePatterns(unittest.TestCase):
    def translate(self, source, *flags):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        path = Path(tmp.name) / "patterns.rs"
        path.write_text(source)
        self.port = path.parent / "port"
        subprocess.run([*CLI, path, self.port, *flags], check=True)
        subprocess.run(["blood", "check"], cwd=self.port, check=True)
        return json.loads((self.port / "translation.json").read_text())

    def test_let_else_payload(self):
        report = self.translate("""
struct Limits { value: i32, min: i32, max: i32 }
enum Mode { On(Limits), Off }
struct Config { mode: Mode, log: i32 }
impl Config {
    fn changed(&mut self) {
        self.log = self.read() + 100;
        self.mode = Mode::Off;
    }
    fn read(&self) -> i32 { match &self.mode { Mode::On(p) => p.value, _ => 99 } }
    fn set(&mut self, n: i32) {
        let Mode::On(item) = &mut self.mode else { self.log += 1; return; };
        if n < item.min { self.log += 2; return; }
        if n > item.max { item.value = item.max; self.log += 3; return; }
        item.value += n;
        if item.value > 7 { return; }
        if n != 0 { self.changed(); return; }
    }
}
pub fn check(x: i32) -> i32 {
    let mode = if x == 0 { Mode::Off } else { Mode::On(Limits{value: 3, min: -4, max: 7}) };
    let mut c = Config { mode, log: 0 };
    c.set(x % 12);
    c.read() * 1000 + c.log
}
struct Text { value: String }
enum Kind { Text(Text), Other }
pub fn replace(x: i32) -> i32 {
    let mut val = Kind::Text(Text { value: String::new() });
    let Kind::Text(t) = &mut val else { unreachable!() };
    if t.value.is_empty() { t.value = x.to_string(); }
    match val { Kind::Text(s) => s.value.len() as i32, _ => 0 }
}

pub fn exits(n: i32) -> i32 {
    let mut val = Mode::On(Limits { value: 1, min: 0, max: 8 });
    let mut effects = 0;
    for i in 0..3 {
        let Mode::On(p) = &mut val else { return -1 };
        p.value += { effects += 1; i };
        if n == i { break; }
        if i == 1 { continue; }
        p.value = p.value + 10;
    }
    match val { Mode::On(p) => effects * 100 + p.value, _ => -1 }
}
""", "--verify", "--edges", "--count", "128")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["check", "replace", "exits"])
        self.assertEqual(report["verified_samples"], 384)
        (self.port / "patterns_test.blood").write_text("""namespace baport
test "write before return and before callback replacing the enum" {
    assert check(0) == 99001
    assert check(-5) == 3002
    assert check(8) == 7003
    assert check(5) == 8000
    assert check(2) == 99105
    assert check(12) == 3000
    assert exits(0) == 101 && exits(1) == 212 && exits(3) == 324
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=self.port, check=True)

    def test_indirect_payload_mutations_stay_blocked(self):
        report = self.translate("""
struct Item { count: i32, name: String }
enum State { On(Item), Off }
fn update(item: &mut Item) { item.count += 1; }
fn indirect(val: &mut State) {
    let State::On(p) = val else { return };
    update(p);
}
fn reborrow(val: &mut State) {
    let State::On(p) = val else { return };
    let alias = &mut p.count;
    *alias += 1;
}
fn receiver(val: &mut State) {
    let State::On(p) = val else { return };
    p.name.clear();
}
fn captured(val: &mut State) {
    let State::On(p) = val else { return };
    let mut bump = || { p.count += 1; };
    bump();
}
pub fn valid() -> i32 { 1 }
""")
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        for name in ["indirect", "reborrow", "receiver", "captured"]:
            self.assertEqual(todos[name], "mutable pattern alias", name)

    def test_shared_tuple_projections(self):
        report = self.translate("""
struct Row { name: String, enabled: bool }
impl Row {
    fn len(&self) -> i32 { self.name.len() as i32 }
}
struct Table { rows: Vec<(Row, Row)> }
impl Table {
    fn read(&self, i: usize) -> i32 {
        let mut effects = 0;
        let (a, b) = &self.rows[{ effects += 1; i }];
        let (left, right) = (&a.name, &b.name);
        let mut out = left.clone();
        if a.enabled || right.is_empty() { out.push_str(right); }
        effects * 1000 + b.len() * 100 + out.len() as i32
    }
}
pub fn rows(n: i32) -> i32 {
    let a = Row { name: "è".to_string(), enabled: n < 0 };
    let b = Row { name: n.to_string(), enabled: false };
    let t = Table { rows: vec![(a, b)] };
    t.read(0)
}
pub fn order(n: u32) -> u32 {
    let vals = ["a".to_string(), "bc".to_string(), "def".to_string()];
    let mut order = 0;
    let (a, _, b) = (
        &vals[{ order = order * 10 + 1; (n % 3) as usize }],
        &vals[{ order = order * 10 + 2; 0 }],
        &vals[{ order = order * 10 + 3; 1 }],
    );
    order * 1000 + a.len() as u32 * 100 + b.len() as u32 * 10 + a.len() as u32
}
""", "--verify", "--edges", "--count", "128")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["rows", "order"])
        self.assertEqual(report["verified_samples"], 256)
        (self.port / "tuple_test.blood").write_text("""namespace baport
test "shared tuple projections preserve index effects and UTF-8" {
    assert rows(42) == 1202 && rows(-42) == 1305
    assert order(0) == 123121 && order(2) == 123323
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=self.port, check=True)

    def test_unsupported_tuple_aliases(self):
        report = self.translate("""
use std::cell::Cell;
pub fn interior(n: i32) -> i32 {
    let cell = Cell::new(n);
    let (a, b) = (&cell, &cell);
    a.set(1);
    b.get()
}
pub fn rebind() -> usize {
    let a = String::new();
    let b = "x".to_string();
    let (mut x, y) = (&a, &b);
    x = y;
    x.len()
}
pub fn valid() -> i32 { 1 }
""")
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        for name in ["interior", "rebind"]:
            self.assertEqual(todos[name], "non-scalar tuple binding", name)

    def test_match_field_writeback(self):
        report = self.translate("""
struct Limit { value: i32, initial: i32 }
struct Names { values: Vec<i32>, defaults: Vec<i32> }
enum Mode { Number(Limit), List(Names) }
struct Config { mode: Mode, observed: i32 }
impl Config {
    fn read(&self) -> i32 {
        match &self.mode {
            Mode::Number(n) => n.value,
            Mode::List(s) => s.values[0],
        }
    }
    fn reset(&mut self, early: bool) -> i32 {
        match &mut self.mode {
            Mode::Number(n) => {
                n.value = n.initial;
                if early { return self.read(); }
                n.value += 1;
                self.observed = self.read();
                self.mode = Mode::Number(Limit { value: 9, initial: 4 });
            }
            Mode::List(s) => s.values = s.defaults.clone(),
        }
        10 + self.read()
    }
}
pub fn change(n: u32) -> i32 {
    let mode = if n % 3 == 0 { Mode::List(Names { values: vec![5], defaults: vec![8] }) }
        else { Mode::Number(Limit { value: 3, initial: 4 }) };
    let mut c = Config { mode, observed: 0 };
    let x = c.reset(n % 3 == 1);
    x * 100 + c.observed * 10 + c.read()
}
""", "--verify", "--edges", "--count", "128")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["change"])
        self.assertEqual(report["verified_samples"], 128)
        (self.port / "match_test.blood").write_text("""namespace baport
test "read and replace owner in match after last payload use" {
    assert change(0) == 1808 && change(1) == 404 && change(2) == 1959
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=self.port, check=True)

    def test_nested_mutation_stays_blocked(self):
        report = self.translate("""
struct Data { items: Vec<i32> }
enum Mode { On(Data), Off }
fn update(mode: &mut Mode) {
    match mode {
        Mode::On(p) => p.items[0] = 5,
        _ => {}
    }
}
pub fn valid() -> i32 { 1 }
""")
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        self.assertEqual(todos["update"], "mutable pattern alias")

    def test_option_aggregate_mutations(self):
        report = self.translate("""
struct Item { name: String, level: i32 }
struct Bag { list: Option<Vec<Item>>, saved: i32 }
impl Bag {
    fn size(&self) -> i32 {
        match &self.list { Some(v) => v.len() as i32, None => -1 }
    }
    fn update(&mut self, n: i32) -> i32 {
        if let Some(items) = &mut self.list {
            if n < 0 { return items.len() as i32; }
            items.clear();
            if n == 0 { return self.size(); }
            items.push(Item { name: "new".to_string(), level: { self.saved += 1; n } });
            if n == 1 { return self.size(); }
            self.saved += self.size();
            self.list = None;
        } else {
            self.saved += 7;
        }
        10
    }
}
pub fn options(n: i32) -> i32 {
    let list = if n == 0 { None } else { Some(vec![Item { name: "a".to_string(), level: 1 }]) };
    let mut bag = Bag { list, saved: 0 };
    let r = bag.update(n % 3);
    r * 100 + bag.saved * 10 + bag.size()
}
pub fn fields(n: i32) -> i32 {
    let mut opt = Some(Item { name: "abc".to_string(), level: 0 });
    if let Some(p) = opt.as_mut() {
        p.level = n;
        if n & 1 == 0 { p.level = 7; }
    }
    match opt { Some(p) => p.level, None => 0 }
}
""", "--verify", "--edges", "--count", "128")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["options", "fields"])
        self.assertEqual(report["verified_samples"], 256)
        (self.port / "option_test.blood").write_text("""namespace baport
test "the option owner observes clear and push before return" {
    assert options(0) == 1069 && options(-1) == 101
    assert options(3) == 0 && options(1) == 111 && options(2) == 1019
    assert fields(0) == 7 && fields(1) == 1
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=self.port, check=True)

    def test_option_aggregate_escape_stays_blocked(self):
        report = self.translate("""
fn escape(v: &mut Option<Vec<i32>>) {
    if let Some(list) = v {
        let alias = &mut *list;
        alias.push(3);
    }
}
fn nested(v: &mut Option<Vec<i32>>) {
    if let Some(list) = v.as_mut() {
        list[0] += 1;
    }
}
pub fn valid() -> i32 { 1 }
""")
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        for name in ["escape", "nested"]:
            self.assertEqual(todos[name], "unsafe Option::as_mut alias use", name)

    def test_chained_get_mut(self):
        report = self.translate("""
struct Cloud { active: bool }
struct Sky { clouds: [Cloud; 2] }
impl Sky {
    fn stop(&mut self, id: i32) {
        if let Some(c) = usize::try_from(id).ok().and_then(|i| self.clouds.get_mut(i)) {
            c.active = false;
        }
    }
}
pub fn stop_at(n: i32) -> i32 {
    let mut sky = Sky { clouds: [Cloud { active: true }, Cloud { active: true }] };
    sky.stop(n % 4);
    sky.clouds[0].active as i32 * 2 + sky.clouds[1].active as i32
}
pub fn indexed(n: i32) -> i32 {
    let mut calls = 0;
    let mut values = vec![1, 2];
    if let Some(x) = usize::try_from({ calls += 1; n }).ok().and_then(|i| values.get_mut(i)) {
        *x += { calls += 2; 3 };
        if n == 1 { return calls * 100 + values[1]; }
    } else {
        calls += 9;
    }
    calls * 100 + values[0] * 10 + values[1]
}
""", "--verify", "--edges", "--count", "128")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["stop_at", "indexed"])
        self.assertEqual(report["verified_samples"], 256)
        (self.port / "index_test.blood").write_text("""namespace baport
test "present, absent and out-of-bounds indices" {
    assert stop_at(-1) == 3 && stop_at(0) == 1 && stop_at(1) == 2 && stop_at(2) == 3
    assert indexed(-1) == 1012 && indexed(0) == 342
    assert indexed(1) == 305 && indexed(2) == 1012
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=self.port, check=True)

    def test_chained_get_mut_rejects_hidden_effects(self):
        report = self.translate("""
fn callback(v: &mut [i32], pos: Option<usize>, calls: &mut i32) {
    if let Some(x) = pos.and_then(|i| { *calls += 1; v.get_mut(i) }) {
        *x = 4;
    }
}
fn reborrow(v: &mut [i32], pos: Option<usize>) {
    if let Some(x) = pos.and_then(|i| v.get_mut(i)) {
        let alias = &mut *x;
        *alias += 1;
    }
}
pub fn valid() -> i32 { 1 }
""")
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        self.assertEqual(todos["callback"], "borrowed Option callback")
        self.assertEqual(todos["reborrow"], "unsafe chained get_mut alias use")

    def test_conditional_local_enum(self):
        report = self.translate("""
struct Settings { enabled: bool, size: i32 }
enum Mode { Custom(Settings), Default }
struct Config { mode: Mode }
impl Config {
    fn adjust(mut self, n: i32) -> Self {
        if let Mode::Custom(p) = &mut self.mode {
            p.enabled = n >= 0;
            p.size = if p.enabled { 4 } else { 2 };
        }
        self
    }
    fn size(&self) -> i32 {
        match &self.mode { Mode::Custom(p) => p.size, _ => 0 }
    }
}
pub fn conditional(x: i32) -> i32 {
    let mode = if x == 0 { Mode::Default } else {
        Mode::Custom(Settings { enabled: false, size: 0 })
    };
    let mut calls = 0;
    let mut c = { calls += 1; Config { mode } }.adjust({ calls *= 10; x });
    if let Mode::Custom(s) = &mut c.mode {
        s.size += 1;
        if x == 1 { return c.size(); }
        calls += c.size();
        c.mode = Mode::Default;
    } else {
        calls += 9;
    }
    calls * 100 + c.size()
}
""", "--verify", "--edges", "--count", "128")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["conditional"])
        self.assertEqual(report["verified_samples"], 128)
        (self.port / "conditional_test.blood").write_text("""namespace baport
test "immediate conditional stores and fallback effects" {
    assert conditional(0) == 1900 && conditional(1) == 5
    assert conditional(2) == 1500 && conditional(-1) == 1300
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=self.port, check=True)

    def test_conditional_local_enum_alias(self):
        report = self.translate("""
enum Mode { Number(i32), Off }
fn escape(mode: &mut Mode) {
    if let Mode::Number(n) = mode {
        let alias = &mut *n;
        *alias += 1;
    }
}
pub fn valid() -> i32 { 1 }
""")
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        self.assertEqual(todos["escape"], "mutable pattern alias")

    def test_indexed_optional_fill(self):
        report = self.translate("""
struct Table { slots: [Option<Vec<i8>>; 2], calls: i32 }
impl Table {
    fn apply(&mut self, mut i: usize, n: i32) -> Result<i32, i32> {
        if let Some(v) = &mut self.slots[{ self.calls += 1; i }] {
            i = 1;
            v.fill({ self.calls += 2; 7 });
            if n == 0 { return { v.fill(9); Ok(i as i32) }; }
            let next = value(n)?;
            v.fill(next);
            return Ok(2);
        }
        Ok(0)
    }
}
fn value(n: i32) -> Result<i8, i32> {
    if n < 0 { Err(3) } else { Ok(4) }
}
pub fn indexed_fill(n: i32) -> i32 {
    let mut table = Table { slots: [Some(vec![1, 2]), None], calls: 0 };
    let result = match table.apply((n == 1) as usize, n) { Ok(k) => k, Err(k) => k };
    let sum = match &table.slots[0] { Some(v) => v[0] as i32 + v[1] as i32, None => 99 };
    1000 * table.calls + 100 * result + sum
}
""", "--verify", "--edges", "--count", "128")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["indexed_fill"])
        self.assertEqual(report["verified_samples"], 128)
        (self.port / "fill_test.blood").write_text("""namespace baport
test "fill writes the selected slot before return and error propagation" {
    assert indexed_fill(-1) == 3314 && indexed_fill(0) == 3118
    assert indexed_fill(1) == 1003 && indexed_fill(2) == 3208
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=self.port, check=True)

    def test_indexed_optional_fill_rejections(self):
        report = self.translate("""
fn text(slots: &mut [Option<Vec<String>>]) {
    if let Some(v) = &mut slots[0] { v.fill(String::new()); }
}
fn alias(slots: &mut [Option<Vec<i8>>]) {
    if let Some(v) = &mut slots[0] {
        let other = &mut *v;
        other.fill(1);
    }
}
pub fn valid() -> i32 { 1 }
""")
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        self.assertEqual(todos["text"], "fill of a non-scalar element")
        self.assertEqual(todos["alias"], "unsafe Option::as_mut alias use")

    def test_nested_mutable_elements(self):
        report = self.translate("""
struct Cells { values: Option<Vec<i8>> }
impl Cells {
    fn write(&mut self, i: usize, n: i8) -> Result<i32, i32> {
        let mut calls = 0;
        if let Some(r) = self.values.as_mut() {
            if let Some(v) = r.get_mut({ calls += 1; i }) {
                *v = 4;
                if n < 0 { return Err(calls); }
                return { *v += 2; Ok(calls + 1) };
            } else {
                r.push(9);
            }
        }
        Ok(calls)
    }
}
pub fn slot(n: i8) -> i32 {
    let mut c = Cells { values: if n == 0 { None } else { Some(vec![1, 2]) } };
    let k = match c.write((n as u8 % 3) as usize, n) { Ok(k) => k, Err(k) => 3 + k };
    match &c.values {
        Some(v) => k * 1000 + v.len() as i32 * 100 + v[0] as i32 * 10 + v[1] as i32,
        None => k,
    }
}
pub fn edges(n: i32) -> i32 {
    let mut data = Some(if n == 0 { Vec::new() } else { vec![1, 2] });
    if let Some(v) = &mut data {
        if let Some(x) = v.first_mut() { *x = 7; }
        if let Some(y) = v.last_mut() { *y += 1; }
    }
    match data { Some(v) if !v.is_empty() => v[0] * 10 + v[1], _ => 0 }
}
""", "--verify", "--edges", "--count", "128")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["slot", "edges"])
        self.assertEqual(report["verified_samples"], 256)
        (self.port / "nested_test.blood").write_text("""namespace baport
test "both levels observe nested element assignment on exit" {
    assert slot(0) == 0 && slot(1) == 2216
    assert slot(2) == 1312 && slot(-1) == 4242
    assert edges(0) == 0 && edges(1) == 73
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=self.port, check=True)

    def test_nested_mutable_alias_rejections(self):
        report = self.translate("""
fn alias(values: &mut Option<Vec<i8>>) {
    if let Some(v) = values.as_mut() {
        if let Some(x) = v.get_mut(0) {
            let a = &mut *x;
            *a = 3;
        }
    }
}
fn saved(values: &mut Option<Vec<i8>>) {
    if let Some(v) = values.as_mut() {
        let first = v.first_mut();
        if let Some(x) = first { *x += 1; }
    }
}
pub fn valid() -> i32 { 1 }
""")
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        for name in ["alias", "saved"]:
            self.assertEqual(todos[name], "unsafe Option::as_mut alias use")

    def test_vec_payload_remove(self):
        report = self.translate("""
enum Scope { All, Local(Vec<i64>) }
struct Store { scope: Scope }
impl Store {
    fn remove(&mut self, needle: i64) {
        if let Scope::Local(items) = &mut self.scope {
            if let Some(i) = items.iter().position(|&x| x == needle) {
                items.remove(i);
            }
        }
    }
}
pub fn remove_one(n: i64) -> i64 {
    let mut store = Store { scope: Scope::Local(vec![1, 2, 1]) };
    store.remove(n);
    match store.scope { Scope::Local(v) => v.len() as i64 * 100 + v[0] * 10 + v[1], _ => 0 }
}
fn take_last(data: &mut Option<Vec<i32>>, n: i32) -> i32 {
    if let Some(items) = data.as_mut() {
        if let Some(i) = items.iter().rposition(|&x| x == n) {
            return items.remove(i);
        }
    }
    0
}
pub fn removed(n: i32) -> i32 {
    let mut list = Some(vec![1, 2, 1]);
    let x = take_last(&mut list, n);
    match list { Some(v) => x * 100 + v[0] * 10 + v[1], _ => 0 }
}
""", "--verify", "--edges", "--count", "128")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["remove_one", "removed"])
        self.assertEqual(report["verified_samples"], 256)
        (self.port / "remove_test.blood").write_text("""namespace baport
test "position removes the first match, rposition the last" {
    assert remove_one(1) == 221 && remove_one(2) == 211 && remove_one(4) == 312
    assert removed(1) == 112 && removed(2) == 211 && removed(4) == 12
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=self.port, check=True)

    def test_vec_payload_search_rejections(self):
        report = self.translate("""
fn saved(data: &mut Option<Vec<i32>>) {
    if let Some(items) = data.as_mut() {
        let mut it = items.iter();
        if let Some(i) = it.position(|&x| x == 0) { items.remove(i); }
    }
}
fn borrowed(data: &mut Option<Vec<i32>>) -> Option<&i32> {
    if let Some(items) = data.as_mut() {
        return items.iter().find(|&&x| x == 0);
    }
    None
}
pub fn valid() -> i32 { 1 }
""")
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        for name in ["saved", "borrowed"]:
            self.assertEqual(todos[name], "unsafe Option::as_mut alias use")

    def test_get_optional_slot(self):
        report = self.translate("""
struct Control { enabled: bool, axes: [i32; 2] }
impl Control {
    fn count(&self) -> usize { if self.enabled { 2 } else { 0 } }
}
pub fn set_axis(n: i32) -> i32 {
    let mut slots = [Some(Control { enabled: n >= 0, axes: [1, 2] }), None];
    let mut calls = 0;
    let id = (n.unsigned_abs() % 3) as usize;
    if let Some(c) = slots.get_mut({ calls += 1; id }).and_then(Option::as_mut) {
        if c.count() != 0 {
            c.axes[{ calls = calls * 10 + 2; 1 }] = { calls = calls * 10 + 1; 7 };
        }
    } else {
        calls += 2;
    }
    match &slots[0] { Some(c) => calls * 10 + c.axes[1], None => 0 }
}
""", "--verify", "--edges", "--count", "128")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["set_axis"])
        self.assertEqual(report["verified_samples"], 128)
        (self.port / "slot_test.blood").write_text("""namespace baport
test "index before lookup, value before target index, fallback once" {
    assert set_axis(0) == 1127 && set_axis(-3) == 12
    assert set_axis(1) == 32 && set_axis(2) == 32
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=self.port, check=True)

    def test_optional_slot_rejections(self):
        report = self.translate("""
fn effects(slots: &mut [Option<i32>], n: &mut i32) {
    if let Some(c) = slots.get_mut(0).and_then({ *n += 1; Option::as_mut }) {
        *c = 3;
    }
}
fn alias(slots: &mut [Option<i32>]) {
    if let Some(c) = slots.get_mut(0).and_then(Option::as_mut) {
        let other = &mut *c;
        *other = 2;
    }
}
pub fn valid() -> i32 { 1 }
""")
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        self.assertTrue(todos["effects"])
        self.assertEqual(todos["alias"], "unsafe Option::as_mut alias use")

    def test_payload_iteration(self):
        report = self.translate("""
struct Control { axes: [i32; 3] }
fn update(slots: &mut [Option<Control>], n: i32, runs: &mut i32) -> Result<(), i32> {
    if let Some(c) = slots.get_mut(0).and_then(Option::as_mut) {
        for v in c.axes.iter_mut().take({ *runs += 1; n.unsigned_abs() as usize }) {
            *v += 1;
            if n < 0 { return Err(2); }
            if *v == 2 { continue; }
            if n == 2 { return { *v = 8; Ok(()) }; }
            if *v == 4 { break; }
            *v = 7;
        }
    }
    Ok(())
}
fn apply(slots: &mut [Option<Control>], n: i32, runs: &mut i32) -> Result<(), i32> {
    update(slots, n, runs)?;
    if let Some(c) = &mut slots[0] {
        for v in c.axes.iter_mut() { *v += 1; }
    }
    Ok(())
}
pub fn scan(n: i32) -> i32 {
    let mut controls = [Some(Control { axes: [1, 2, 3] })];
    let mut runs = 0;
    let result = match apply(&mut controls, n, &mut runs) { Ok(()) => 0, Err(e) => e };
    let axes = match &controls[0] {
        Some(c) => c.axes[0] * 100 + c.axes[1] * 10 + c.axes[2],
        None => 0,
    };
    runs * 10000 + result * 1000 + axes
}
""", "--verify", "--edges", "--count", "128")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["scan"])
        self.assertEqual(report["verified_samples"], 128)
        (self.port / "scan_test.blood").write_text("""namespace baport
test "store on each iteration before a loop jump, return, or propagated error" {
    assert scan(-1) == 12223 && scan(0) == 10234 && scan(1) == 10334
    assert scan(2) == 10394 && scan(3) == 10385 && scan(99) == 10385
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=self.port, check=True)

    def test_payload_iteration_rejections(self):
        report = self.translate("""
struct Control { axes: [i32; 3] }
fn alias(slot: &mut Option<Control>) {
    if let Some(c) = slot.as_mut() {
        for v in c.axes.iter_mut() {
            let alias = &mut *v;
            *alias += 1;
        }
    }
}
fn saved(slot: &mut Option<Control>) {
    if let Some(c) = slot.as_mut() {
        let it = c.axes.iter_mut().take(1);
        for v in it { *v += 1; }
    }
}
fn indirect(slot: &mut Option<Control>) {
    if let Some(c) = slot.as_mut() {
        for v in c.axes.iter_mut().skip(1) { *v += 1; }
    }
}
pub fn valid() -> i32 { 1 }
""")
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        self.assertEqual(todos["alias"], "unsafe payload iteration alias")
        self.assertEqual(todos["saved"], "unsafe Option::as_mut alias use")
        self.assertEqual(todos["indirect"], "payload iterator")

    def test_mutable_find(self):
        report = self.translate("""
struct Row { id: i32, value: i32 }
pub fn search(n: i32) -> i32 {
    let mut calls = 0;
    let mut rows = vec![Row { id: 2, value: 1 }, Row { id: 1, value: 3 }, Row { id: 2, value: 4 }];
    if let Some(r) = rows.iter_mut().find(|v| { calls += 1; v.id == n }) {
        r.value += calls;
    } else { calls += 10; }
    calls * 1000 + rows[0].value * 100 + rows[1].value * 10 + rows[2].value
}
fn replace(items: &mut [i32], n: i32) -> Result<(), i32> {
    for i in 0..3 {
        if let Some(v) = items.iter_mut().find(|v| **v == i) {
            *v += 1;
            if n < 0 { return Err(4); }
            if i == 0 { continue; }
            if n == 0 { break; }
            return { *v += 5; Ok(()) };
        }
    }
    Ok(())
}
fn run(items: &mut [i32], n: i32) -> Result<(), i32> {
    replace(items, n)?;
    items[1] += 1;
    Ok(())
}
pub fn change(n: i32) -> i32 {
    let mut items = [0, 1];
    let status = match run(&mut items, n) { Ok(()) => 0, Err(e) => e };
    status * 100 + items[0] * 10 + items[1]
}
""", "--verify", "--edges", "--count", "128")
        self.assertEqual(report["blocked"], 0)
        self.assertCountEqual(report["verified_symbols"], ["search", "change"])
        self.assertEqual(report["verified_samples"], 256)
        (self.port / "find_test.blood").write_text("""namespace baport
test "first hit, predicate effects, and writes before caller exits" {
    assert search(2) == 1234 && search(1) == 2154 && search(0) == 13134
    assert change(-1) == 411 && change(0) == 22 && change(1) == 72
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=self.port, check=True)

    def test_mutable_find_rejections(self):
        report = self.translate("""
fn borrow(items: &mut [i32]) {
    if let Some(v) = items.iter_mut().find(|v| **v > 0) {
        let other = &mut *v;
        *other += 1;
    }
}
fn effects(items: &mut [i32], calls: &mut i32) {
    if let Some(v) = items.iter_mut().find({ *calls += 1; |_| true }) { *v = 1; }
}
fn capture(items: &mut [i32]) {
    if let Some(v) = items.iter_mut().find(|_| true) {
        let mut change = || { *v += 1; };
        change();
    }
}
pub fn valid() -> i32 { 1 }
""")
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        for name in ["borrow", "capture"]:
            self.assertEqual(todos[name], "unsafe mutable find alias use")
        self.assertEqual(todos["effects"], "mutable find predicate")

    def test_tuple_accessors(self):
        report = self.translate("""
struct Row { name: String, weight: i32 }
struct Rows { values: [Row; 2] }
impl Rows {
    fn get(&self, index: usize, calls: &mut i32) -> &Row {
        *calls = *calls * 10 + index as i32 + 1;
        &self.values[index]
    }
}
fn choose<'a>(rows: &'a Rows, calls: &mut i32) -> &'a Row {
    *calls = *calls * 10 + 7;
    &rows.values[0]
}
pub fn access(n: u32) -> i32 {
    let rows = Rows { values: [
        Row { name: "é".to_string(), weight: 4 },
        Row { name: "x".to_string(), weight: 5 },
    ] };
    let mut calls = 0;
    let (a, _, b, c) = (
        rows.get((n % 2) as usize, &mut calls),
        rows.get(1, &mut calls),
        choose(&rows, &mut calls),
        &rows.values[{ calls = calls * 10 + 8; 1 }],
    );
    calls * 100 + a.weight + b.weight + c.weight + a.name.len() as i32 * 10
}
""", "--verify", "--edges", "--count", "128")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["access"])
        self.assertEqual(report["verified_samples"], 128)
        (self.port / "accessor_test.blood").write_text("""namespace baport
test "getters run once in order even for a discarded result" {
    assert access(0) == 127833 && access(1) == 227824
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=self.port, check=True)

    def test_tuple_accessor_rejections(self):
        report = self.translate("""
use std::cell::Cell;
struct Row { name: String }
fn get_mut(r: &mut Row) -> &mut Row { r }
fn both(x: &mut Row, y: &mut Row) {
    let (a, b) = (get_mut(x), get_mut(y));
    a.name = b.name.clone();
}
fn get_cell(c: &Cell<i32>) -> &Cell<i32> { c }
fn interior(c: &Cell<i32>) -> i32 {
    let (a, b) = (get_cell(c), get_cell(c));
    a.set(9);
    b.get()
}
pub fn valid() -> i32 { 1 }
""")
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        self.assertEqual(todos["both"], "stored mutable borrow")
        self.assertEqual(todos["interior"], "non-scalar tuple binding")

    def test_indexed_vec_payload(self):
        report = self.translate("""
fn change(slots: &mut [Option<Vec<i32>>], calls: &mut i32, n: i32) -> Result<(), i32> {
    for slot in slots.iter_mut() {
        if let Some(arr) = slot {
            arr[{ *calls = *calls * 10 + 2; 1 }] = { *calls = *calls * 10 + 1; 8 };
            if n < 0 { return Err(4); }
            if n == 0 { return { arr[0] = 7; Ok(()) }; }
            arr[0] = 5;
        }
    }
    Ok(())
}
fn run(slots: &mut [Option<Vec<i32>>], calls: &mut i32, n: i32) -> Result<(), i32> {
    change(slots, calls, n)?;
    *calls += 1;
    Ok(())
}
pub fn verify(n: i32) -> i32 {
    let mut slots = [None, Some(vec![1, 2])];
    let mut calls = 0;
    let outcome = match run(&mut slots, &mut calls, n) { Ok(()) => 0, Err(e) => e };
    let pair = match &slots[1] { Some(v) => v[0] * 10 + v[1], None => 0 };
    calls * 1000 + outcome * 100 + pair
}
""", "--verify", "--edges", "--count", "128")
        self.assertEqual(report["blocked"], 0)
        self.assertEqual(report["verified_symbols"], ["verify"])
        self.assertEqual(report["verified_samples"], 128)
        (self.port / "indexed_test.blood").write_text("""namespace baport
test "indexed mutation writes back before errors and returns in a mutable loop" {
    assert verify(-1) == 12418 && verify(0) == 13078 && verify(1) == 13058
}
""")
        subprocess.run(["blood", "test", "--engine", "vm"], cwd=self.port, check=True)

    def test_indexed_vec_payload_rejections(self):
        report = self.translate("""
fn reborrow(slot: &mut Option<Vec<i32>>) {
    if let Some(v) = slot {
        let item = &mut v[0];
        *item = 1;
    }
}
fn text(slot: &mut Option<Vec<String>>) {
    if let Some(v) = slot { v[0] = String::new(); }
}
pub fn valid() -> i32 { 1 }
""")
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        for name in ["reborrow", "text"]:
            self.assertEqual(todos[name], "unsafe Option::as_mut alias use")
