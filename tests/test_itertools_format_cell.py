"""Nonprimitive Cell storage and itertools format constructor state."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
ITERTOOLS = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", Path.home() / "repos/clones/itertools"))

CELL_RS = r'''
use std::cell::Cell;

pub fn take_twice(n: u32) -> (u32, bool) {
    let cell = Cell::new(Some(n));
    let shared = &cell;
    let first = shared.take().unwrap_or(99);
    let second = cell.take().is_none();
    (first, second)
}

pub fn generic_take_twice<T>(cell: &Cell<Option<T>>) -> (bool, bool) {
    let first = cell.take().is_some();
    let second = cell.take().is_none();
    (first, second)
}

pub fn concrete_generic(n: u64) -> (bool, bool) {
    let cell = Cell::new(Some(n));
    let out = generic_take_twice(&cell);
    (out.0, out.1 && cell.take().is_none())
}

pub struct Token(pub u32);

pub fn concrete_token() -> (bool, bool) {
    let cell = Cell::new(Some(Token(1)));
    generic_take_twice(&cell)
}

pub fn nonprimitive_set(n: u32) -> u32 {
    let cell = Cell::new(Some(n));
    cell.set(Some(0));
    n
}

pub fn effectful_receiver(n: u32) -> u32 {
    Cell::new(Some(n)).take().unwrap_or(0)
}
'''

FORMAT_BLOOD = r'''
namespace baport

impl BaTrait_Itertools<u64> for RepeatN<u64> {}

test "format constructors preserve owned state" {
    let it = repeat_n<u64>(9u64, 2u64)
    let direct = new_format_default<RepeatN<u64>>(move it, "|")
    assert direct.sep == "|"
    assert match move direct.inner {
        .Some(stored) => stored.n == 2u64 && stored.elt == Option<u64>.Some(9u64),
        .None => false,
    }

    let cb: fn(u64) -> u64 = { x => x }
    let custom = new_format<RepeatN<u64>, fn(u64) -> u64>(move repeat_n<u64>(8u64, 1u64), ";", move cb)
    assert custom.sep == ";"
    assert match move custom.inner {
        .Some((stored, f)) => stored.n == 1u64 && f(4u64) == 4u64,
        .None => false,
    }
}

test "itertools format constructors forward owned receiver" {
    let via = format(move repeat_n<u64>(5u64, 1u64), ",")
    assert via.sep == ","
    assert match move via.inner {
        .Some(stored) => stored.n == 1u64 && stored.elt == Option<u64>.Some(5u64),
        .None => false,
    }

    let cb: fn(u64) -> u64 = { x => x }
    let with = format_with(move repeat_n<u64>(6u64, 1u64), ";", move cb)
    assert with.sep == ";"
    assert match move with.inner {
        .Some((stored, f)) => stored.n == 1u64 && stored.elt == Option<u64>.Some(6u64) && f(3u64) == 3u64,
        .None => false,
    }
}
'''


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


def run_check_and_native(port, test_file, root, picked):
    env = blood_env()
    check = subprocess.run(
        ["blood", "check", "--json", "--all-errors", "--db", root / "check.db", "."],
        cwd=port,
        env=env,
        capture_output=True,
        text=True,
    )
    assert check.returncode == 0, check.stdout + check.stderr
    assert json.loads(check.stdout)["diagnostics"] == []
    native = subprocess.run(
        ["blood", "test", test_file, "--engine", "native", "--db", root / "native.db"],
        cwd=port,
        env=env,
        capture_output=True,
        text=True,
    )
    output = native.stdout + native.stderr
    assert native.returncode == 0, output[-3000:]
    assert (
        f"ok listed=0 picked={picked} executed={picked} passed={picked} failed=0 skipped=0 refused=0"
        in output
    ), output[-1000:]


@unittest.skipUnless(installed(), "requires Blood and pinned rustc-dev")
class NonprimitiveCell(unittest.TestCase):
    def test_take_writeback_generic_affine_and_negatives(self):
        oracle_tail = r'''
fn main() {
    println!("namespace baport");
    println!("test \"cell take Rust oracle\" {{");
    for n in [0u32, 7, u32::MAX] {
        let out = take_twice(n);
        println!("    assert take_twice({}u32) == ({}u32, {})", n, out.0, out.1);
    }
    for n in [0u64, 9, u64::MAX] {
        let out = concrete_generic(n);
        println!("    assert concrete_generic({}u64) == ({}, {})", n, out.0, out.1);
    }
    let token = concrete_token();
    println!("    assert concrete_token() == ({}, {})", token.0, token.1);
    println!("}}");
}
'''
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "reference.rs").write_text(CELL_RS + oracle_tail)
            subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition=2021", "reference.rs", "-o", "reference"],
                cwd=root,
                check=True,
            )
            expected = subprocess.check_output([root / "reference"], text=True)
            source = root / "cellprobe.rs"
            source.write_text(CELL_RS)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, source, port], capture_output=True, text=True
            )
            assert translated.returncode == 0, translated.stdout + translated.stderr
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            assert items["take_twice"]["todo"] is None
            assert items["generic_take_twice"]["todo"] is None
            assert items["concrete_generic"]["todo"] is None
            assert items["concrete_token"]["todo"] is None
            assert items["nonprimitive_set"]["todo"] == "method std::cell::Cell::<T>::set"
            assert items["effectful_receiver"]["todo"] == "Cell::take effectful receiver"

            direct = r'''
test "cell take direct affine generic" {
    let copyable: Option<u64> = Option<u64>.Some(5u64)
    assert generic_take_twice<u64>(mut copyable) == (true, true)
    assert copyable == Option<u64>.None
    let empty: Option<u64> = Option<u64>.None
    assert generic_take_twice<u64>(mut empty) == (false, true)
    let token: Option<Token> = Option<Token>.Some(Token { field0: 5u32 })
    assert generic_take_twice<Token>(mut token) == (true, true)
    assert match token { .None => true, .Some(_) => false }
}
'''
            (port / "cell_test.blood").write_text(expected + direct)
            run_check_and_native(port, "cell_test.blood", root, 2)


@unittest.skipUnless(
    installed() and (ITERTOOLS / "Cargo.toml").is_file(),
    "requires Blood, pinned rustc-dev and the itertools checkout",
)
class ItertoolsFormatConstructors(unittest.TestCase):
    def test_constructor_state_and_remaining_todos(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            translated = subprocess.run(
                [*CLI, ITERTOOLS / "Cargo.toml", port], capture_output=True, text=True
            )
            assert translated.returncode == 0, translated.stdout + translated.stderr
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["new_format", "new_format_default", "format", "format_with"]:
                assert items[name]["todo"] is None, (name, items[name]["todo"])
            assert items["format__FormatWith_____I__F__fmt"]["todo"] == "indirect call"
            assert items["format__Format_____I__format"]["todo"] == (
                "external type std::fmt::Formatter: borrowed field Ext_std__fmt__Formatter.buf"
            )
            assert "PutBackOnDrop" in items["format__Format_____I__clone"]["todo"]
            assert "PutBackOnDrop" in items["format__FormatWith_____I__F__clone"]["todo"]

            (port / "format_test.blood").write_text(FORMAT_BLOOD)
            run_check_and_native(port, "format_test.blood", root, 2)


if __name__ == "__main__":
    unittest.main()
