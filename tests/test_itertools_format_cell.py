"""Nonprimitive Cell storage and one-shot itertools formatting."""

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


# A live writer exposes the order of writes and where a failure stopped them.
# Each formatter uses a distinct prefix to detect incorrect method forwarding.
PREFIXES = dict(Display="D", Debug="Q", UpperExp="E", LowerExp="e", UpperHex="X",
                LowerHex="x", Octal="o", Binary="b", Pointer="P")

FORMAT_SINK = r"""
struct Values { at: u8, end: u8, budget: u8 }
impl BaFmtCursor<u8> for Values {
    fn next(mut this: Self) -> Option<u8> {
        assert this.budget > 0
        this.budget -= 1
        if this.at == this.end { return .None }
        let v = this.at
        this.at += 1
        .Some(v)
    }
}

struct Sink { log: str, calls: u64, stop: u64 }
impl BaFmtWrite for Sink {
    fn write_str(mut this: Self, text: str) -> std.Result<(), ERROR> {
        this.calls += 1
        if this.calls == this.stop { return .Err(ERROR {}) }
        this.log.push(text)
        .Ok(())
    }
}

struct Action { count: u64 }
impl BaFmtWith<u8, Sink> for Action {
    fn invoke(mut this: Self, move item: u8, mut sink: Sink) -> std.Result<(), ERROR> {
        this.count += 1
        match BaFmtDisplay.emit<Sink>(mut sink, move item) {
            .Err(e) => { return .Err(e) }, .Ok(_) => {}
        }
        if this.count > 1 { return BaFmtDisplay.emit<Sink>(mut sink, move 0u8) }
        .Ok(())
    }
}
"""


def clone_cases(record, items):
    direct, copied, a, b, x, y = record.split("|")
    guards = [f for f in items.values() if "PutBackOnDrop" in f["rust"]]
    assert len(guards) == 2 and all(f["todo"] is None for f in guards)
    restore, = [f["name"] for f in guards if "FormatWith" not in f["rust"]]
    return f"""
struct State {{ n: u64 }}
impl BaCellClone for State {{
    fn clone_payload(value: Self) -> Self {{ State {{ n: value.n + 1 }} }}
}}
test "clone restores the source on return" {{
    let source = new_format_default<State>(move State {{ n: 4 }}, "·")
    let copy = format__Format_____I__clone<State>(mut source)
    assert source.sep == "·" && copy.sep == "·"
    assert match move source.inner {{ .Some(p) => p.n == {direct}, .None => false }}
    assert match move copy.inner {{ .Some(p) => p.n == {copied}, .None => false }}
}}
test "custom clone uses both user implementations" {{
    let source = new_format<State, State>(move State {{ n: 4 }}, "/", move State {{ n: 9 }})
    let copy = format__FormatWith_____I__F__clone<State, State>(mut source)
    assert copy.sep == "/" && source.sep == "/"
    assert match move source.inner {{ .Some(p) => p.0.n == {a} && p.1.n == {b}, .None => false }}
    assert match move copy.inner {{ .Some(p) => p.0.n == {x} && p.1.n == {y}, .None => false }}
}}
test "consumed format stays empty and the guard takes its slot" {{
    let source = Format<State> {{ sep: " ", inner: .None }}
    let copy = format__Format_____I__clone<State>(mut source)
    assert source.inner.is_none() && copy.inner.is_none()
    let slot: Option<State> = .Some(State {{ n: 8 }})
    {restore}<State>(mut source, mut slot)
    assert slot.is_none()
    assert match move source.inner {{ .Some(p) => p.n == 8, .None => false }}
}}
"""


def format_cases(root, items, code):
    src = ITERTOOLS.resolve() / "src/format.rs"
    oracle = root / "oracle.rs"
    oracle.write_text(f"#[path={json.dumps(str(src))}] mod adapter;\n"
                      + Path(__file__).with_name("format_iter_oracle.rs").read_text())
    subprocess.run(["rustc", "+" + TOOLCHAIN, "--edition=2021", oracle, "-o", root / "oracle"], check=True)
    records = subprocess.check_output([root / "oracle"], text=True).splitlines()
    clones = clone_cases(records.pop(0), items)
    assert len(records) == 77
    error = re.search(r"pub trait BaFmtWrite .*?std.Result<\(\), (\w+)>", code).group(1)
    output = [clones, FORMAT_SINK]
    for name, prefix in PREFIXES.items():
        output.append(f"""
impl BaFmt{name}<u8> for Sink {{
    fn emit(mut this: Self, move item: u8) -> std.Result<(), ERROR> {{
        BaFmtWrite.write_str(mut this, if item == 0 {{ "{prefix}a" }} else {{ "{prefix}b" }})
    }}
}}
""")
    for number, row in enumerate(records):
        mode, n, sep, stop, budget, calls, success, log = row.split("|")
        custom = mode.startswith("With")
        wrapper = "FormatWith" if custom else "Format"
        trait = {"With": "Display", "WithDebug": "Debug"}.get(mode, mode)
        method, = [f for f in items.values() if f["rust"].startswith(f"<format::{wrapper}<")
                   and f["rust"].endswith(f"::fmt::{trait}>::fmt")]
        assert method["todo"] is None, method
        args = ", Action" if custom else ""
        constructor = (f'new_format<Values, Action>(move cursor, "{sep}", move Action {{ count: 0 }})'
                       if custom else f'new_format_default<Values>(move cursor, "{sep}")')
        output.append(f"""
test "format {mode} {number}" {{
    let cursor = Values {{ at: 0, end: {n}, budget: {budget} }}
    let wrapped = {constructor}
    let sink = Sink {{ log: "", calls: 0, stop: {stop} }}
    let result = {method["name"]}<u8, Values, Sink{args}>(mut wrapped, mut sink)
    assert match result {{ .Ok(_) => true, .Err(_) => false }} == {success}
    assert sink.log == "{log}" && sink.calls == {calls}
    assert wrapped.inner.is_none()
}}
""")
    return "".join(output).replace("ERROR", error), len(records) + 3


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
    def test_constructor_clone_and_formatting(self):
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
            assert items["format__Format_____I__format"]["todo"] is None
            assert items["format__Format_____I__clone"]["todo"] is None
            assert items["format__FormatWith_____I__F__clone"]["todo"] is None

            cases, count = format_cases(root, items, (port / "port.blood").read_text())
            (port / "format_test.blood").write_text(FORMAT_BLOOD + cases)
            run_check_and_native(port, "format_test.blood", root, 2 + count)

            with (port / "format_test.blood").open("a") as out:
                out.write("""
impl BaCellClone for Values {
    fn clone_payload(v: Self) -> Self { Values { at: v.at, end: v.end, budget: v.budget } }
}
test "spent formatter traps" {
    let source = new_format_default<Values>(move Values { at: 0, end: 0, budget: 2 }, "|")
    let sink = Sink { log: "", calls: 0, stop: 0 }
    let first = format__Format__a__I__fmt<u8, Values, Sink>(mut source, mut sink)
    let empty = format__Format_____I__clone<Values>(mut source)
    let second = format__Format__a__I__fmt<u8, Values, Sink>(mut empty, mut sink)
}
""")
            trap = subprocess.run(
                ["blood", "test", "baport.spent formatter traps", "--engine", "native",
                 "--db", root / "native.db"],
                cwd=port, env=blood_env(), capture_output=True, text=True,
            )
            self.assertNotEqual(trap.returncode, 0)
            self.assertIn("failed=1", trap.stdout + trap.stderr)
            self.assertIn("blood trap: assertion_failed in baport:baport.format__Format_____I__format",
                          trap.stdout + trap.stderr)

    def test_consumption_and_write_order_are_required(self):
        source = (ITERTOOLS / "src/format.rs").read_text()
        # Extra polls and extra writes are observable, even on a failed sink.
        source = source.replace("cb(&fst, f)?;", "cb(&fst, f)?; let _ = iter.next();")
        source = source.replace("format(elt, &mut", 'f.write_str("extra")?; format(elt, &mut')
        source = source.replace("self.into.inner.set(self.inner.take())", "self.into.inner.set(None)")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            path, port = root / "changed.rs", root / "port"
            path.write_text(source)
            subprocess.run([*CLI, path, port], check=True, stdout=subprocess.PIPE)
            report = json.loads((port / "translation.json").read_text())
            formatting = [f for f in report["functions"] if f["rust"].endswith(("::fmt", "::format"))]
            self.assertEqual(len(formatting), 12)
            guards = [f for f in report["functions"] if f["rust"].endswith(("::clone", "::drop"))]
            self.assertEqual(len(guards), 4)
            for f in formatting + guards:
                self.assertIsNotNone(f["todo"], f["rust"])
            subprocess.run(["blood", "check", "--all-errors"], cwd=port, check=True)


if __name__ == "__main__":
    unittest.main()
