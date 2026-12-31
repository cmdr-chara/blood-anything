"""Concrete implementations of a higher-ranked trait over a borrowed item."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

import test_cursor_loan as cursor
from test_typed import installed


SOURCE = """
#![allow(dead_code)]
use std::cell::RefCell;
pub trait Inspect<A> {
    type Code;
    fn inspect(&mut self, item: A) -> Self::Code;
}
pub struct Engine<I, F, C> where I: Iterator {
    pub iter: I,
    pub machine: F,
    pub last: Option<C>,
}
impl<I, F, C> Engine<I, F, C>
where
    I: Iterator,
    F: for<'a> Inspect<&'a I::Item, Code = C>,
{
    pub fn run(&mut self, active: bool) -> Option<I::Item> {
        if !active { return None; }
        match self.iter.next() {
            Some(item) => {
                self.last = Some(self.machine.inspect(&item));
                Some(item)
            }
            None => None,
        }
    }
}
"""

MACHINE = """
pub struct Machine { pub seen: u32 }
impl<A> Inspect<A> for Machine {
    type Code = u32;
    fn inspect(&mut self, _item: A) -> u32 {
        UPDATE
        self.seen
    }
}
pub struct Wrapper<I: Iterator>(RefCell<Engine<I, Machine, u32>>);
pub fn RUN<I: Iterator>(owner: &Wrapper<I>, active: bool) -> Option<I::Item> {
    owner.0.borrow_mut().run(active)
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc")
class SharedItemImpl(unittest.TestCase):
    translate = cursor.CursorLoanTest.translate
    native = cursor.CursorLoanTest.native
    group_oracle = cursor.CursorLoanTest.group_oracle
    group_fixtures = cursor.CursorLoanTest.group_fixtures

    def test_value_and_type_dependence(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            fixture = root / "machine.rs"
            programs = {
                "accepted": "self.seen += 3;",
                "consume": "drop(_item); self.seen += 3;",
                "layout": "self.seen += std::mem::size_of::<A>() as u32;",
            }
            cases = [MACHINE.replace("Machine", name.title()).replace("Wrapper", name.title() + "Box")
                     .replace("RUN", name).replace("UPDATE", update)
                     for name, update in programs.items()]
            fixture.write_text(SOURCE + "".join(cases))
            items = self.translate(fixture, root)
            self.assertIsNone(items["accepted"], items)
            for name in ("consume", "layout"):
                self.assertTrue(items[name], items)
            code = (root / "port/port.blood").read_text()
            self.assertIn("impl<A> BaTrait_Inspect<A, u32> for Accepted", code)
            self.assertNotIn("BaTrait_Inspect<A, u32> for Consume", code)
            self.assertNotIn("BaTrait_Inspect<A, u32> for Layout", code)
            self.native(root, """
struct Tokens { at: u32 }
struct Token { n: u32 }
impl BaTrait_std_iter_Iterator<Token> for Tokens {
    fn next(mut arg0: Self) -> Option<Token> {
        arg0.at += 1
        .Some(Token { n: arg0.at })
    }
}
test "read an affine item without consuming it" {
    let owner = Option<Engine<Tokens, Accepted, u32>>.Some(
        Engine<Tokens, Accepted, u32> {
            iter: Tokens { at: 5 }, machine: Accepted { seen: 1 }, last: .None
        })
    assert match move accepted<Token, Tokens>(mut owner, true) {
        .Some(token) => token.n == 6, .None => false,
    }
    assert accepted<Token, Tokens>(mut owner, false).is_none()
    assert match move accepted<Token, Tokens>(mut owner, true) {
        .Some(token) => token.n == 7, .None => false,
    }
    assert match owner {
        .Some(state) => state.machine.seen == 7 && state.last == Option<u32>.Some(7),
        .None => false,
    }
}
""", 1)

    @unittest.skipUnless((cursor.ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
    def test_buffered_clone(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            rows = self.group_oracle(root, """
struct Probe(i32);
impl Clone for Probe {
    fn clone(&self) -> Self { Probe(self.0 + 9) }
}
impl Iterator for Probe {
    type Item = i32;
    fn next(&mut self) -> Option<i32> { self.0 += 1; Some(self.0) }
}
fn main() {
    let chunks = new_chunks(Probe(4), 2);
    chunks.index.set(37);
    {
        let mut s = chunks.inner.borrow_mut();
        std::panic::set_hook(Box::new(|_| {}));
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| chunks.clone())).is_err());
        s.current_key = Some(7);
        s.current_elt = Some(-9);
        s.buffer = vec![vec![3,4,5].into_iter(), vec![].into_iter(), vec![11].into_iter()];
        s.buffer[0].next();
    }
    let loan = chunks.inner.borrow();
    let cloned = chunks.clone();
    let mut copy = cloned.inner.try_borrow_mut().unwrap();
    let queues: Vec<_> = copy.buffer.iter().map(|q| q.as_slice()).collect();
    println!("{} {} {} {} {:?}", cloned.index.get(), copy.iter.0, copy.current_key.unwrap(),
        copy.current_elt.unwrap(), queues);
    copy.buffer[0].next();
    assert_eq!(loan.buffer[0].as_slice(), [4,5]);
    assert_eq!(loan.iter.0, 4);
}
""")
            index, at, key, pending, queues = rows[0].split(maxsplit=4)
            items = self.translate(cursor.ITERTOOLS / "Cargo.toml", root)
            name = "groupbylazy__IntoChunks_I__clone"
            self.assertIsNone(items[name])
            _, tests = self.group_fixtures()
            tests = tests.replace("fn clone_op(arg0: Self) -> Self { arg0 }",
                                  "fn clone_op(arg0: Self) -> Self { range_probe(arg0.at + 9, arg0.limit) }")
            checks = []
            for j, queue in enumerate(json.loads(queues)):
                checks.append(f"out.buffer[{j}].len() == {len(queue)}u64")
                checks += [f"out.buffer[{j}][{k}] == {v}" for k, v in enumerate(queue)]
            tests += f"""
fn remaining(items: Vec<i32>) -> Vec<i32> {{ items.clone() }}
fn read_index() -> u64 {{ 37 }}
test "clone cursor and remaining queues under a shared loan" {{
    let chunks = new_chunks<i32, RangeProbe, RangeProbe>(move range_probe(4, 17), 2)
    let state = move chunks.inner.value.value
    state.current_key = .Some(7)
    state.current_elt = .Some(-9)
    state.buffer = [[4, 5], [], [11]]
    let loan = Option<GroupInner<u64, RangeProbe, ChunkIndex, i32>>.Some(move state)
    let copy = {name}<i32, RangeProbe>(loan, remaining, read_index)
    assert copy.index == {index}u64 && copy.inner.borrow == 0i64
    let out = move copy.inner.value.value
    assert out.iter.at == {at} && out.key.size == 2u64
    assert out.current_key == Option<u64>.Some({key}) && out.current_elt == Option<i32>.Some({pending})
    assert out.buffer.len() == 3u64 && {" && ".join(checks)}
    out.buffer[0][0] = 100
    assert match loan {{
        .Some(s) => s.iter.at == 4 && s.buffer[0][0] == 4,
        .None => false,
    }}
}}
"""
            self.native(root, tests, 1)
            port = root / "port"
            (port / "conflict.blood").write_text(f"""namespace baport
test "exclusive guard prevents clone" {{
    let guard = Option<GroupInner<u64, RangeProbe, ChunkIndex, i32>>.None
    let ignored = {name}<i32, RangeProbe>(guard, remaining, read_index)
}}
""")
            result = subprocess.run(
                ["blood", "test", "conflict.blood", "--engine", "native", "--db", root / "conflict.db"],
                text=True, cwd=port, capture_output=True,
            )
            output = result.stdout + result.stderr
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("failed=1", output, output)
            self.assertIn("assertion_failed", output, output)

    def test_clone_rejects_modified_metadata(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "lib.rs"
            src.write_text("""
#![allow(dead_code)]
use std::cell::{RefCell, Cell};
#[derive(Clone)]
pub struct State<I, A> {
    cursor: I, queues: Vec<std::vec::IntoIter<A>>,
}
pub struct Store<I: Iterator> {
    data: RefCell<State<I, I::Item>>, index: Cell<usize>,
}
impl<I: Iterator + Clone> Clone for Store<I> where I::Item: Clone {
    fn clone(&self) -> Self {
        Self { data: self.data.clone(), index: Cell::new(self.index.get() + 1) }
    }
}
""")
            reasons = self.translate(src, root)
            self.assertTrue(reasons["Store_I__clone"], reasons)

    @unittest.skipUnless((cursor.ITERTOOLS / "Cargo.toml").exists(), "requires pinned itertools")
    def test_chunk_step(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            rows = self.group_oracle(root, """
fn main() {
    for (limit, size) in [(0, 3), (2, 1), (6, 2), (9, 3), (12, 4)] {
        let chunks = new_chunks(0..limit, size);
        for client in [0, 1, 0, 0, 0, 1, 2, 1, 1, 2, 2, 3, 3, 0, 3] {
            let item = chunks.step(client);
            let s = chunks.inner.try_borrow_mut().unwrap();
            let queues: Vec<_> = s.buffer.iter().map(|it| it.as_slice()).collect();
            println!("{limit} {size} {client} {} {} {} {} {} {} {} {} {} {} {:?}", item.unwrap_or(-1),
                s.iter.start, s.key.index, s.key.key, s.current_key.map_or(-1, |x| x as i32),
                s.current_elt.unwrap_or(-1), s.done, s.top_group, s.bottom_group,
                s.oldest_buffered_group, queues);
        }
    }
}
""")
            self.assertEqual(len(rows), 75)
            items = self.translate(cursor.ITERTOOLS / "Cargo.toml", root)
            step = "groupbylazy__IntoChunks_I__step"
            self.assertIsNone(items[step])
            _, tests = self.group_fixtures()
            for i, row in enumerate(rows):
                (limit, size, client, value, at, index, key, current, pending, done,
                 top, bottom, oldest, queues) = row.split(maxsplit=13)
                if i % 15 == 0:
                    tests += f"""
test "chunk size {size} until {limit}" {{
    let chunks = new_chunks<i32, RangeProbe, RangeProbe>(move range_probe(0, {limit}), {size})
    let loan = Option<GroupInner<u64, RangeProbe, ChunkIndex, i32>>.Some(move chunks.inner.value.value)
"""
                buffer = json.loads(queues)
                checks = [f"s.buffer.len() == {len(buffer)}u64"]
                for j, queue in enumerate(buffer):
                    checks.append(f"s.buffer[{j}].len() == {len(queue)}u64")
                    for k, item in enumerate(queue):
                        checks.append(f"s.buffer[{j}][{k}] == {item}")
                code = cursor.option(current).replace("i32", "u64")
                tests += f"""
    assert {step}<i32, RangeProbe>(mut loan, {client}u64) == {cursor.option(value)}
    assert match loan {{
        .Some(s) => s.iter.at == {at} && s.key.index == {index}u64 && s.key.key == {key}u64
            && s.current_key == {code} && s.current_elt == {cursor.option(pending)}
            && s.done == {done} && s.top_group == {top}u64 && s.bottom_group == {bottom}u64
            && s.oldest_buffered_group == {oldest}u64 && {" && ".join(checks)},
        .None => false,
    }}
"""
                if i % 15 == 14:
                    tests += "}\n"
            self.native(root, tests, 5)


if __name__ == "__main__":
    unittest.main()
