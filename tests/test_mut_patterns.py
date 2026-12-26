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
