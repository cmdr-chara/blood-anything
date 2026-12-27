import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TypedThenSome(unittest.TestCase):
    def translate(self, source, *flags):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        path = Path(tmp.name) / "then_some.rs"
        path.write_text(source)
        out = path.parent / "port"
        subprocess.run([*CLI, path, out, *flags], check=True, stdout=subprocess.PIPE)
        subprocess.run(["blood", "check"], cwd=out, check=True)
        return json.loads((out / "translation.json").read_text())

    def test_owned_payloads_are_eager(self):
        report = self.translate(r"""
pub struct Token { pub text: String, pub count: u32 }
pub enum Choice { Text(String), Token(Token) }
fn text(keep: bool, hits: &mut u32) -> Option<String> {
    keep.then_some({ *hits += 1; format!("v{}é", *hits) })
}
fn token(keep: bool, hits: &mut u32) -> Option<Token> {
    keep.then_some({ *hits += 10; Token { text: format!("t{}", *hits), count: *hits } })
}
fn choice(keep: bool, hits: &mut u32) -> Option<Choice> {
    keep.then_some({ *hits += 100; Choice::Token(Token { text: format!("c{}", *hits), count: *hits }) })
}
fn measure_choice(value: Option<Choice>) -> u32 {
    match value {
        Some(Choice::Text(s)) => s.len() as u32,
        Some(Choice::Token(t)) => t.count + t.text.len() as u32,
        None => 0,
    }
}
pub fn probe(x: u32) -> u32 {
    let keep = x % 2 == 0;
    let mut hits = 0;
    let a = text(keep, &mut hits);
    let b = text(!keep, &mut hits);
    let c = token(keep, &mut hits);
    let d = choice(!keep, &mut hits);
    let text_sum = a.map_or(0, |s| s.len() as u32) + b.map_or(0, |s| s.len() as u32);
    let token_sum = c.map_or(0, |t| t.count + t.text.len() as u32);
    hits * 1000 + text_sum * 10 + token_sum + measure_choice(d)
}
""", "--verify", "--edges", "--count", "64")
        self.assertEqual(report["blocked"], 0, report["functions"])
        self.assertIn("probe", report["verified_symbols"])
        self.assertGreaterEqual(report["verified_samples"], 64)

    def test_borrowed_payload_stays_blocked(self):
        report = self.translate(r"""
use std::cell::Cell;
pub fn cells<'a>(keep: bool, values: &'a [Cell<u16>]) -> Option<&'a [Cell<u16>]> {
    keep.then_some(values)
}
""")
        self.assertEqual(report["blocked"], 1)
        self.assertIn(report["functions"][0]["todo"], {"then_some payload", "escaping borrow"})

    def blocked_todo(self, source, name):
        report = self.translate(source)
        row = next((f for f in report["functions"] if f["rust"].endswith(name)), None)
        self.assertIsNotNone(row, report["functions"])
        self.assertTrue(row["todo"], row)
        return row["todo"]

    def test_borrowed_record_payload_stays_blocked(self):
        todo = self.blocked_todo(r"""
pub struct Borrow<'a> { pub cells: &'a [std::cell::Cell<u16>] }
pub fn cells<'a>(keep: bool, value: Borrow<'a>) -> Option<Borrow<'a>> {
    keep.then_some(value)
}
""", "cells")
        self.assertEqual(todo, "then_some payload")

    def test_unresolved_generic_payload_stays_blocked(self):
        todo = self.blocked_todo(r"""
pub fn generic<T>(keep: bool, value: T) -> Option<T> {
    keep.then_some(value)
}
""", "generic")
        self.assertEqual(todo, "then_some payload")

    def test_hidden_static_reference_payload_stays_blocked(self):
        todo = self.blocked_todo(r"""
pub struct HiddenStatic { pub values: &'static [u16] }
pub fn hidden(keep: bool, value: HiddenStatic) -> Option<HiddenStatic> {
    keep.then_some(value)
}
""", "hidden")
        self.assertEqual(todo, "then_some payload")

    def test_drop_payload_stays_blocked(self):
        todo = self.blocked_todo(r"""
pub struct OwnedDrop { pub text: String }
impl Drop for OwnedDrop {
    fn drop(&mut self) {}
}
pub fn dropped(keep: bool, value: OwnedDrop) -> Option<OwnedDrop> {
    keep.then_some(value)
}
""", "dropped")
        self.assertIn(todo, {"then_some payload", "unsupported item OwnedDrop"})

    def test_owned_alias_payload_still_lowers(self):
        report = self.translate(r"""
pub struct Token { pub text: String, pub count: u32 }
pub type OwnedToken = Token;
pub fn alias(keep: bool, value: OwnedToken) -> Option<OwnedToken> {
    keep.then_some(value)
}
""")
        row = next(f for f in report["functions"] if f["rust"].endswith("alias"))
        self.assertFalse(row["todo"], row)
