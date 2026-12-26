"""Check allocation identity and guard lifetimes in rustc's elaborated MIR."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r"""
#![allow(dead_code)]
use std::cell::RefCell;
use std::rc::Rc;

fn write_alias(initial: u32, next: u32, early: bool) -> u32 {
    let original = Rc::new(RefCell::new(initial));
    let other = Rc::new(RefCell::new(initial));
    let mut writer = original.borrow_mut();
    let alias = Rc::clone(&original);
    if !Rc::ptr_eq(&original, &alias) || Rc::ptr_eq(&other, &alias) { return 1 }
    if alias.try_borrow_mut().is_ok() || alias.try_borrow().is_ok() { return 2 }
    *writer = next;
    if early { return *other.borrow() }
    drop(writer);
    let read = alias.borrow();
    let second = original.try_borrow().unwrap();
    if *read != *second || original.try_borrow_mut().is_ok() { return 3 }
    drop(second);
    if alias.try_borrow_mut().is_ok() { return 4 }
    drop(read);
    if original.try_borrow_mut().is_err() { return 5 }
    *alias.borrow()
}

fn counts(keep: bool) -> usize {
    let a = Rc::new(RefCell::new(0i32));
    let weak = Rc::downgrade(&a);
    let b = a.clone();
    let weak2 = weak.clone();
    if Rc::strong_count(&a) != 2 || Rc::weak_count(&a) != 2 { return 10 }
    drop(weak2);
    if weak.weak_count() != 1 { return 11 }
    drop(a);
    if !keep { drop(b); }
    if keep {
        let alias = weak.upgrade().unwrap();
        if Rc::strong_count(&alias) != 2 { return 12 }
    } else if weak.upgrade().is_some() { return 13 }
    weak.strong_count()
}

fn conflict(writer: bool) -> bool {
    let a = Rc::new(RefCell::new(true));
    let b = a.clone();
    let reader = a.borrow();
    if writer { *b.borrow_mut() = false; }
    *reader
}

fn invert_signed(x: i32) -> i32 {
    let a = Rc::new(RefCell::new(x));
    !*a.borrow()
}

fn invert_unsigned(x: u32) -> u32 {
    let a = Rc::new(RefCell::new(x));
    !*a.borrow()
}

fn logical_not(x: bool) -> bool {
    let a = Rc::new(RefCell::new(x));
    !*a.borrow()
}

fn retired(n: u32) -> bool {
    let a = Rc::new(RefCell::new(n));
    let w = Rc::downgrade(&a);
    drop(a);
    let b = Rc::new(RefCell::new(n));
    let other = Rc::downgrade(&b);
    w.upgrade().is_none() && !std::rc::Weak::ptr_eq(&w, &other)
}

fn access(first: bool, next: i32) -> i32 {
    let owner = Rc::new(RefCell::new(1));
    let alias = owner.clone();
    let weak = Rc::downgrade(&alias);
    {
        let reader = alias.borrow();
        if first { drop(reader); }
        if let Ok(mut writer) = owner.try_borrow_mut() {
            *writer = next;
        }
    }
    drop(alias);
    if !first { drop(owner); }
    match weak.upgrade() {
        Some(a) => match a.try_borrow() {
            Ok(read) => *read,
            Err(_) => -2,
        },
        None => -1,
    }
}

fn repeated(start: i32, times: u32) -> i32 {
    let shared = Rc::new(RefCell::new(start));
    let mut n = 0;
    while n < times {
        let alias = shared.clone();
        let old = Rc::new(RefCell::new(*shared.borrow()));
        *alias.try_borrow_mut().unwrap() = *old.borrow() + 1;
        n += 1;
    }
    *shared.borrow()
}

#[derive(Clone, Copy)]
struct Row { size: usize, value: i32 }
#[derive(Clone)]
struct Handle(Rc<RefCell<Row>>);

fn wrapped(input: i32) -> i32 {
    let table = Handle(Rc::new(RefCell::new(Row { size: 0, value: 0 })));
    let mut guard = table.0.borrow_mut();
    let other = table.clone();
    if !Rc::ptr_eq(&table.0, &other.0) { return -1 }
    if other.0.try_borrow().is_ok() || other.0.try_borrow_mut().is_ok() { return -2 }
    guard.size += 1;
    guard.value = input;
    drop(guard);
    let read = other.0.try_borrow().unwrap();
    if read.size != 1 { return -3 }
    read.value
}

struct Separate(Rc<RefCell<i32>>);
impl Clone for Separate {
    fn clone(&self) -> Self { Self(Rc::new(RefCell::new(0))) }
}

fn custom_clone(n: i32) -> i32 {
    let a = Separate(Rc::new(RefCell::new(n)));
    let b = a.clone();
    *b.0.borrow()
}

fn unsupported() -> u32 {
    let cell = Rc::new(RefCell::new(1u32));
    let copy = cell.as_ref().clone();
    *copy.borrow_mut() = 2;
    *cell.borrow()
}

fn escaped() -> Rc<RefCell<u32>> { Rc::new(RefCell::new(1)) }

fn ordinary_ref(x: u32) -> u32 {
    let a = Rc::new(RefCell::new(x));
    let mut b = x;
    let p = &mut b;
    *p = 9;
    *a.borrow()
}
"""

ORACLE = r"""
fn main() {
    println!("namespace baport");
    println!("test \"local cells\" {{");
    println!("assert retired(42) == {}", retired(42));
    println!("assert conflict(false) == {}", conflict(false));
    assert!(std::panic::catch_unwind(|| conflict(true)).is_err());
    for keep in [true, false] {
        println!("assert logical_not({keep}) == {}", logical_not(keep));
        println!("assert counts({keep}) == {}u64", counts(keep));
        for i in 0..64u32 {
            println!("assert access({keep}, {i}) == {}i32", access(keep, i as i32));
            let next = u32::MAX - i;
            println!("assert write_alias({i}, {next}, {keep}) == {}u32",
                write_alias(i, next, keep));
        }
    }
    for n in 0..64 {
        println!("assert invert_signed({n}) == {}i32", invert_signed(n));
        println!("assert invert_unsigned({n}) == {}u32", invert_unsigned(n as u32));
        println!("assert wrapped({n}) == {}i32", wrapped(n));
    }
    for n in 0..32 {
        println!("assert repeated(-16, {n}) == {}i32", repeated(-16, n));
    }
    println!("}}");
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class LocalCells(unittest.TestCase):
    def test_aliases_match_rust(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "cells.rs"
            port = root / "port"
            source.write_text(SOURCE)
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("write_alias", "counts", "repeated", "wrapped", "conflict",
                         "retired", "access", "invert_signed", "invert_unsigned", "logical_not"):
                self.assertIsNone(todos[name], name)
            for name in ("unsupported", "escaped", "ordinary_ref", "custom_clone"):
                self.assertIsNotNone(todos[name], name)
            source.write_text(SOURCE + ORACLE)
            exe = root / ("oracle.exe" if sys.platform == "win32" else "oracle")
            subprocess.run(["rustc", f"+{TOOLCHAIN}", "--edition=2024", source, "-o", exe], check=True)
            tests = subprocess.check_output([exe], text=True, stderr=subprocess.PIPE)
            (port / "cells_test.blood").write_text(tests)
            subprocess.run(["blood", "check", "--all-errors"], cwd=port, check=True)
            subprocess.run(["blood", "test", "--engine", "native"], cwd=port, check=True)
            (port / "cells_test.blood").write_text(
                'namespace baport\ntest "conflicting writer" { assert conflict(true) }\n'
            )
            trapped = subprocess.run(
                ["blood", "test", "--engine", "native"], cwd=port, capture_output=True, text=True
            )
            self.assertNotEqual(trapped.returncode, 0)
            self.assertIn("blood trap:", trapped.stdout + trapped.stderr)
