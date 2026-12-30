import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]


@unittest.skipUnless(
    shutil.which("rustup") and shutil.which("blood")
    and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True),
    "requires Blood and the pinned rustc-dev nightly",
)
class OwnedFilterMap(unittest.TestCase):
    def translate(self, code, *args):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "callbacks.rs"
            source.write_text(code)
            port = root / "port"
            result = subprocess.run([*CLI, source, port, *args], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            subprocess.run(["blood", "check"], cwd=port, check=True)
            report = json.loads((port / "translation.json").read_text())
            return report, (port / "port.blood").read_text()

    def test_owned_payloads(self):
        report, code = self.translate(r"""
struct Saved { id: u32, label: String }
fn save(x: &u32) -> Option<Saved> {
    if x % 2 == 0 { None } else { Some(Saved { id: *x, label: x.to_string() }) }
}
pub fn kept(n: u32) -> u32 {
    let mut inputs = [n, 0, 31, 47];
    let mut visits = 0;
    let mut output: Vec<Saved> = inputs.iter().map(|x| { visits += 1; x })
        .filter_map(save).take((n % 4) as usize).collect();
    inputs[0] = n.wrapping_add(9);
    if !output.is_empty() { output[0].id = n; }
    output.iter().fold(inputs[0] ^ (visits * 1000), |s, item| {
        s.wrapping_add(item.id ^ item.label.len() as u32)
    })
}
fn label(s: &String) -> Option<String> {
    if s.is_empty() { None } else { Some(s.clone()) }
}
pub fn replay(n: u32) -> u32 {
    let mut inputs = [n.to_string(), String::new(), "中古".to_string()];
    let mut output: Vec<String> = inputs.iter().filter_map(label).collect();
    inputs[0] = "changed".to_string();
    output[1] = "new".to_string();
    let again: Vec<String> = inputs.iter().filter_map(label).collect();
    (inputs[0].len() * 10 + output[0].len() + again[0].len() * 100 + again[1].len() * 1000 + output[1].len() * 10000) as u32
}
pub fn short(n: u32) -> u32 {
    let xs = [n, 0, 3, 4, 5];
    let mut visits = 0;
    let mut count = 0;
    let found = xs.iter().filter_map(|x| { visits += 1; save(x) })
        .any(|x| { count += 1; x.id % 3 == 0 });
    visits * 100 + count * 10 + found as u32
}
""", "--verify", "--edges", "--count", "60")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertEqual(report["verified_samples"], 180)
        self.assertIn("match move baKept", code)
        self.assertIn(".push(move baKept", code)

    def test_reject_shared_borrowed_and_effectful(self):
        report, _ = self.translate(r"""
use std::{rc::Rc, cell::RefCell};
fn shared(_: usize) -> Option<Rc<RefCell<String>>> { None }
pub fn aliases(n: usize) -> usize { (0..n).filter_map(shared).count() }
struct Data<'a> { label: String, link: &'a u32 }
fn borrow(n: &u32) -> Option<Data<'_>> { Some(Data { label: n.to_string(), link: n }) }
pub fn escaping(xs: &[u32]) -> usize { xs.iter().filter_map(borrow).count() }
struct Guard(String);
impl Drop for Guard { fn drop(&mut self) { self.0.push_str("!"); } }
fn guard(x: u32) -> Option<Guard> { Some(Guard(x.to_string())) }
pub fn destructor(n: u32) -> usize { (0..n).filter_map(guard).count() }
fn text(x: u32) -> Option<String> { Some(x.to_string()) }
pub fn effects(n: u32) -> usize {
    let mut calls = 0;
    let kept = (0..n).filter_map({ calls += 1; text }).take(0).count();
    calls + kept
}
""")
        items = {f["name"]: f["todo"] for f in report["functions"]}
        for name in ("aliases", "escaping", "destructor"):
            self.assertEqual(items[name], "filter_map item")
        self.assertEqual(items["effects"], "filter_map callback")

    def test_named_callback_reads_recursive_box_in_place(self):
        report, _ = self.translate(r"""
struct Row { id: u32, next: Option<Box<Row>> }
struct Top { id: u32 }
struct Saved { id: u32, next: Option<Top> }
fn top(x: &Row) -> Top { Top { id: x.id } }
fn save(x: &Row) -> Option<Saved> {
    if x.id % 7 == 0 { return None; }
    Some(Saved { id: x.id, next: x.next.as_deref().map(top) })
}
pub fn sample(n: u32) -> u32 {
    let nested = Row { id: n, next: None };
    let xs = [Row { id: 1, next: Some(Box::new(nested)) }, Row { id: n, next: None }];
    let saved: Vec<Saved> = xs.iter().filter_map(save).collect();
    let again: Vec<Saved> = xs.iter().filter_map(save).collect();
    let mut result = 0u32;
    for item in &saved {
        result = result.wrapping_add(item.id);
        if let Some(x) = &item.next { result ^= x.id; }
    }
    result ^ again.len() as u32
}
""", "--verify", "--edges", "--count", "60")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertEqual(report["verified_samples"], 60)

    def test_captures_and_callback_writes(self):
        report, _ = self.translate(r"""
use std::cell::Cell;

// take runs after the move but before the first call, even for take(0).
pub fn moved_string(n: u32) -> u32 {
    let mut text = "x".to_string();
    let out: Vec<String> = (0..4).filter_map(move |i| {
        text.push_str("x");
        if i % 2 == 0 { Some(text.clone()) } else { None }
    }).take({ text = "changed".to_string(); (n % 3) as usize }).collect();
    out.iter().fold(text.len() as u32, |a, b| a * 10 + b.len() as u32)
}
struct Row { id: u32, next: Option<Box<Row>> }
fn read(x: &Row) -> u32 { x.id }
fn row(id: u32) -> Option<Box<Row>> { Some(Box::new(Row { id, next: None })) }
pub fn moved_box(n: u32) -> u32 {
    let mut next = row(7);
    let out: Vec<Box<Row>> = (0..4).filter_map(move |_| next.take())
        .take({ next = row(9); (n % 5) as usize }).collect();
    out.iter().fold(next.as_deref().map(read).unwrap_or(0), |s, x| s * 10 + x.id)
}
pub fn moved_cell(n: u32) -> u32 {
    let mut a = Cell::new(1);
    let sum = (0..3).filter_map(move |_| {
        a.set(a.get() + 1);
        Some(a.get())
    }).take({ a = Cell::new(7); (n % 4) as usize }).sum::<u32>();
    a.get() * 100 + sum
}
pub fn shared_cell(n: u32) -> u32 {
    let a = Cell::new(1);
    let reference = &a;
    let sum = (0..3).filter_map(move |_| {
        reference.set(reference.get() + 1);
        Some(reference.get())
    }).take((n % 4) as usize).sum::<u32>();
    a.get() * 100 + sum
}
pub fn write_through(n: u32) -> u32 {
    let mut xs = [1u32, 2, 3, 4, 5];
    let mut visits = 0;
    let out: Vec<String> = xs.iter_mut().filter_map(|x| {
        visits += 1;
        *x += 10;
        if *x % 2 == 0 { None } else { Some(x.to_string()) }
    }).take((n % 5) as usize).collect();
    out.len() as u32 * 1000 + xs.iter().sum::<u32>() + visits * 100
}
""", "--verify", "--edges", "--count", "40")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertEqual(report["verified_samples"], 200)

    def test_reject_boxed_drop_and_detached_cell_writes(self):
        report, _ = self.translate(r"""
use std::cell::Cell;
struct Guard(u32);
impl Drop for Guard { fn drop(&mut self) { assert!(self.0 != 0); } }
fn boxed(n: u32) -> Option<Box<Guard>> { Some(Box::new(Guard(n))) }
pub fn drop_item(n: u32) -> usize { (0..n).filter_map(boxed).count() }
pub fn drop_capture(n: u32) -> usize {
    let guard = Box::new(Guard(n));
    (0..3).filter_map(move |_| Some(guard.0.to_string())).take(0).count()
}
pub fn array_capture() -> u32 {
    let a = Cell::new(1u32);
    let refs = [&a];
    let sum = (0..3).filter_map(move |_| {
        let x = refs[0];
        x.set(x.get() + 1);
        Some(x.get())
    }).sum::<u32>();
    a.get() * 100 + sum
}
pub fn shared_input() -> u32 {
    let xs = [Cell::new(1u32), Cell::new(2)];
    let sum = xs.iter().filter_map(|x| {
        x.set(x.get() + 1);
        Some(x.get())
    }).sum::<u32>();
    xs[0].get() * 100 + sum
}
""")
        items = {f["name"]: f["todo"] for f in report["functions"]}
        self.assertEqual(items["drop_item"], "filter_map item")
        self.assertTrue(items["drop_capture"])
        self.assertEqual(items["array_capture"], "iterator capture with interior borrow")
        self.assertEqual(items["shared_input"], "filter_map input with interior borrow")

    def test_reject_box_loan_escape_callback_setup_and_custom_deref(self):
        report, _ = self.translate(r"""
struct Row { id: u32, next: Option<Box<Row>> }
fn link(x: &Row) -> &u32 { &x.id }
pub fn escaped(x: &Row) -> Option<&u32> { x.next.as_deref().map(link) }
fn read(x: &Row) -> u32 { x.id }
pub fn setup(x: &Row) -> u32 {
    let mut count = 0;
    let val = x.next.as_deref().map({ count += 1; read });
    count + val.unwrap_or(0)
}
struct Proxy(Box<Row>);
impl std::ops::Deref for Proxy {
    type Target = Row;
    fn deref(&self) -> &Row { &self.0 }
}
pub fn proxy(x: &Option<Proxy>) -> Option<u32> { x.as_deref().map(read) }
""")
        items = {f["name"]: f["todo"] for f in report["functions"]}
        for name in ("escaped", "setup", "proxy"):
            self.assertTrue(items[name], name)
