"""Debug on borrowed hash tables must follow Rust order and retain the whole table."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_hash_local_order import layer
from test_quicksort3_rand_range import blood_test
from test_structural_clone import (
    CHECKOUT, CLI, INTOITER_WITNESS, NUMS_DEBUG, NUMS_WITNESS,
    TOOLCHAIN, check_and_native, installed,
)


SOURCE = r"""
use std::{collections::HashMap, fmt};

pub struct Flags<K, S> { bits: HashMap<K, bool, S> }
pub struct Rows<K, S> { state: Flags<K, S> }
impl<K: fmt::Debug, S> fmt::Debug for Rows<K, S> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("Rows").field("entries", &self.state.bits).finish()
    }
}

pub struct Alias<K, S> { seen: HashMap<K, (), S> }
impl<K: fmt::Debug, S> fmt::Debug for Alias<K, S> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let map = &self.seen;
        out.debug_struct("Alias").field("entries", map).finish()
    }
}

pub struct Receiver<K, S> { state: Flags<K, S> }
impl<K, S> Receiver<K, S> {
    fn read(&self) -> &Flags<K, S> { panic!("observable call") }
}
impl<K: fmt::Debug, S> fmt::Debug for Receiver<K, S> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("Receiver").field("entries", &self.read().bits).finish()
    }
}

pub struct Overloaded<K, S> { state: Flags<K, S> }
impl<K, S> std::ops::Deref for Overloaded<K, S> {
    type Target = Flags<K, S>;
    fn deref(&self) -> &Self::Target { panic!("observable deref") }
}
impl<K: fmt::Debug, S> fmt::Debug for Overloaded<K, S> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("Overloaded").field("entries", &self.bits).finish()
    }
}

pub struct Marker<T>(std::marker::PhantomData<T>);
impl<T> Marker<T> {
    fn effect(&self) -> std::marker::PhantomData<T> { panic!("observable call") }
}
impl<T> fmt::Debug for Marker<T> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("Marker").field("marker", &self.effect()).finish()
    }
}

pub struct Other<K, S> { items: HashMap<K, (), S> }
pub trait Render {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result;
}
impl<K: fmt::Debug, S> Render for Other<K, S> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("Other").field("entries", &self.items).finish()
    }
}
"""

MAIN = r"""
use std::hash::{BuildHasherDefault, DefaultHasher};
#[derive(Eq, PartialEq, Hash)]
struct Token(String);
impl fmt::Debug for Token {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result { out.write_str(&self.0) }
}
fn main() {
    let mut bits = HashMap::with_hasher(BuildHasherDefault::<DefaultHasher>::default());
    for (name, value) in [("east", false), ("west", true), ("north", true), ("west", false)] {
        bits.insert(Token(name.to_owned()), value);
    }
    let rows = Rows { state: Flags { bits } };
    println!("{:?}", rows.state.bits.keys().map(|k| &k.0).collect::<Vec<_>>());
    println!("{rows:?}");
}
"""

# Record the real hash traversal through Debug, independently of the rendered
# text. The key is represented by its u64 payload on the Blood side.
ITERATORS = r"""
use itertools::Itertools;
use std::{cell::RefCell, fmt, hash::{BuildHasherDefault, DefaultHasher}};

thread_local! { static ORDER: RefCell<Vec<u64>> = RefCell::new(Vec::new()); }
#[derive(Clone, Eq, PartialEq, Hash)]
struct Key(u64);
impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        ORDER.with_borrow_mut(|log| log.push(self.0));
        self.0.fmt(f)
    }
}
struct Numbers(std::ops::Range<u64>);
impl Iterator for Numbers {
    type Item = Key;
    fn next(&mut self) -> Option<Key> { self.0.next().map(Key) }
}
impl fmt::Debug for Numbers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
fn record(kind: &str, step: u64, value: &impl fmt::Debug) {
    let text = format!("{value:?}");
    let order = ORDER.take();
    println!("{kind}|{step}|{order:?}|{text}");
}
fn main() {
    let seed = BuildHasherDefault::<DefaultHasher>::default();
    println!("{:?}", (0..9u8).map_into::<u16>());
    let key = |n: &Key| Key((n.0 + 1) % 4);
    let mut direct = Numbers(0..9).unique_with_hasher(seed.clone());
    let mut mapped = Numbers(0..9).unique_by_with_hasher(key, seed.clone());
    let mut repeated = Numbers(0..9).duplicates_by_with_hasher(key, seed);
    for step in 0..=10 {
        record("direct", step, &direct);
        record("mapped", step, &mapped);
        record("repeated", step, &repeated);
        direct.next();
        mapped.next();
        repeated.next();
    }
}
"""


def comparison(number, row):
    kind, step, order, expected = row.split("|")
    step = int(step)
    if kind == "direct":
        consumed = min(step, 9)
        keys = list(range(consumed))
    else:
        if kind == "mapped":
            consumed = step if step <= 4 else 9
        else:
            consumed = min(9, step + 4) if step else 0
        keys = [(i + 1) % 4 for i in range(consumed)]
    dense = list(dict.fromkeys(keys))
    table = "bool" if kind == "repeated" else "()"
    fields = [f"let entries: Map<u64, {table}> = Map.new()"]
    for key in dense:
        value = str(keys.count(key) > 1).lower() if kind == "repeated" else "()"
        fields.append(f"entries.insert({key}u64, {value})")
    cursor = f"Nums {{ index: {consumed}, end: 9 }}"
    used = "(move entries, ())"
    if kind == "repeated":
        pending = sum(keys.count(key) == 1 for key in dense)
        meta = f"Meta<u64, (), ()> {{ used: {used}, pending: {pending}, key_method: () }}"
        adapter = f"DuplicatesBy<Nums, u64, (), ()> {{ iter: {cursor}, meta: move {meta} }}"
        function = "duplicates_impl__private__DuplicatesBy_I__V__F__S__fmt_debug<Nums, u64, (), ()>"
    else:
        adapter = f"UniqueBy<Nums, u64, (), ()> {{ iter: {cursor}, used: {used}, f: () }}"
        function = "unique_impl__UniqueBy_I__V__F__S__fmt_debug<Nums, u64, (), ()>"
        if kind == "direct":
            adapter = f"Unique<Nums, (), u64> {{ iter: move {adapter} }}"
            function = "unique_impl__Unique_I__S__fmt_debug<u64, Nums, ()>"
    fields.append(f"let adapter = {adapter}")
    check = f"assert {function}(adapter) == {json.dumps(expected)}"
    return layer(number, dense, json.loads(order)) + f"""
test "debug {kind} step {step}" {{
    {chr(10).join(fields)}
    provide {{ Visit{number} }} {{
        {check}
        {check}
    }}
}}
"""


@unittest.skipUnless(installed(), "requires Blood and rustc-dev")
class KeyTableDebug(unittest.TestCase):
    def assert_native(self, port, root, source, count):
        test = port / "debug_test.blood"
        test.write_text("namespace baport\n" + source)
        native, check = check_and_native(port, root, test)
        self.assertEqual(check.returncode, 0, check.stdout[:2000] + check.stderr[:1200])
        self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
        self.assertEqual(native.returncode, 0, native.stdout[:1500] + native.stderr[:1500])
        self.assertIn(f"executed={count} passed={count} failed=0 skipped=0 refused=0",
                      native.stdout + native.stderr)

    def test_borrowed_flags_and_invalid_permutations(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rust = root / "input.rs"
            rust.write_text(SOURCE)
            port = root / "port"
            translation = subprocess.run([*CLI, rust, port], text=True, capture_output=True)
            self.assertEqual(translation.returncode, 0, translation.stderr[-2500:] + translation.stdout[-1200:])
            funcs = json.loads((port / "translation.json").read_text())["functions"]
            for name in ("Alias", "Receiver", "Other", "Overloaded", "Marker"):
                row = next(f for f in funcs if f["rust"].startswith(f"<{name}<")
                           and f["rust"].endswith(">::fmt"))
                self.assertIsNotNone(row["todo"], row)
            row = next(f for f in funcs if f["rust"].startswith("<Rows<"))
            self.assertIsNone(row["todo"], row)
            self.assertEqual(row["needs"], ["BaHashVisit"])
            subprocess.run(["rustc", "+" + TOOLCHAIN, "--edition=2021", "-", "-o", root / "oracle"],
                           input=SOURCE + MAIN, check=True, text=True)
            order, expected = subprocess.check_output([root / "oracle"], text=True).splitlines()
            setup = """
    let entries: Map<str, bool> = Map.new()
    entries.insert("north", true)
    entries.insert("west", false)
    entries.insert("east", false)
    let state = Flags<str, ()> { bits: (move entries, ()) }
    let rows = Rows<str, ()> { state: move state }
"""
            call = f"{row['name']}<str, ()>(rows)"
            (port / "token.blood").write_text("""namespace baport
impl BaTrait_std_fmt_Debug for str {
    fn debug_text(value: Self) -> str { value.clone() }
}
""")
            self.assert_native(port, root, layer(0, ["north", "west", "east"], json.loads(order)) + f"""
test "borrow non-Copy keys" {{
    {setup}
    provide {{ Visit0 }} {{
        assert {call} == {json.dumps(expected)}
        assert {call} == {json.dumps(expected)}
    }}
    assert rows.state.bits.0.len() == 3u64
}}
""", 1)
            bad = ["namespace baport"]
            for i, slots in enumerate(([2, 0], [1, 1, 0], [0, 3, 1])):
                bad.append(f"""
layer Bad{i}: BaHashVisit {{
    fn snapshot(size: u64) -> Vec<u64> {{ {slots} }}
}}
test "invalid order {i}" {{
    {setup}
    provide {{ Bad{i} }} {{ let result = {call} }}
}}
""")
            (port / "bad_test.blood").write_text("\n".join(bad))
            result = blood_test(port, root / "bad", "bad_test.blood")
            self.assertIn("executed=3 passed=0 failed=3 skipped=0 refused=0",
                          result.stdout + result.stderr)
            self.assertIn("blood trap:", result.stdout + result.stderr)

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires pinned itertools")
    def test_itertools_debug_order(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="debug-order"\nversion="0.1.0"\nedition="2021"\n'
                f'[dependencies]\nitertools={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            (root / "src/main.rs").write_text(ITERATORS)
            rows = subprocess.check_output(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root, text=True,
            ).splitlines()
            phantom = rows.pop(0)
            self.assertEqual(len(rows), 33)
            port = root / "port"
            translation = subprocess.run([*CLI, CHECKOUT / "Cargo.toml", port], text=True, capture_output=True)
            self.assertEqual(translation.returncode, 0, translation.stderr[-2500:] + translation.stdout[-1200:])
            funcs = json.loads((port / "translation.json").read_text())["functions"]
            for name in ("UniqueBy", "Unique", "DuplicatesBy"):
                row = next(f for f in funcs if f"::{name}<" in f["rust"]
                           and f["rust"].endswith(" as std::fmt::Debug>::fmt"))
                self.assertIsNone(row["todo"], row)
                self.assertEqual(row["needs"], ["BaHashVisit"])
            cases = "".join(comparison(i, row) for i, row in enumerate(rows))
            cases += f"""
impl BaRustTypeName for u16 {{
    fn rust_type_name() -> str {{ "u16" }}
}}
impl BaTrait_std_fmt_Debug for MapSpecialCaseFnInto<u16> {{
    fn debug_text(value: Self) -> str {{ adaptors__map__MapSpecialCaseFnInto_U__fmt_debug<u16>(value) }}
}}
test "format a phantom field with the Rust type name" {{
    let data = MapSpecialCase<Nums, MapSpecialCaseFnInto<u16>> {{
        iter: Nums {{ index: 0, end: 9 }}, f: MapSpecialCaseFnInto<u16> {{ field0: () }}
    }}
    assert adaptors__map__MapSpecialCase_I__F__fmt_debug<Nums, MapSpecialCaseFnInto<u16>>(data) == {json.dumps(phantom)}
}}
"""
            self.assert_native(port, root, NUMS_WITNESS + INTOITER_WITNESS + NUMS_DEBUG + cases, len(rows) + 1)
