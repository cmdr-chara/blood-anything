"""Recovered dyn Expected uses the implementor's formatting trait operation."""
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

SOURCE = r'''
use core::cell::Cell;
use core::fmt;

pub trait Descriptor: Sized {
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result;
    fn value(&self) -> u32;
}
pub trait Expected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result;
}
impl<T: Descriptor> Expected for T {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.expecting(f)
    }
}
impl fmt::Display for dyn Expected + '_ {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Expected::fmt(self, f)
    }
}

pub struct E(pub String);
fn make_error(message: String) -> E { E(message) }
pub trait MakeErr: Sized {
    fn custom<T: fmt::Display>(message: T) -> Self;
    fn invalid_type(unexpected: bool, expected: &dyn Expected) -> Self;
}
impl MakeErr for E {
    fn custom<T: fmt::Display>(message: T) -> E { make_error(message.to_string()) }
    fn invalid_type(unexpected: bool, expected: &dyn Expected) -> E {
        <E as MakeErr>::custom(format_args!(
            "invalid type: boolean `{}`, expected {}", unexpected, expected,
        ))
    }
}

pub fn wrong<V: Descriptor>(unexpected: bool, visitor: V) -> (u32, String) {
    if unexpected {
        (visitor.value(), String::new())
    } else {
        (0, <E as MakeErr>::invalid_type(unexpected, &visitor).0)
    }
}

pub struct Text(pub u32);
impl Descriptor for Text {
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "number {}", self.0)
    }
    fn value(&self) -> u32 { self.0 + 1 }
}
pub fn concrete(value: u32) -> String {
    wrong(false, Text(value)).1
}
pub fn success(value: u32) -> u32 {
    wrong(true, Text(value)).0
}
pub struct Count(pub Cell<u32>);
impl Descriptor for Count {
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.set(self.0.get() + 1);
        write!(f, "count {}", self.0.get())
    }
    fn value(&self) -> u32 { self.0.get() }
}
pub fn count_cell(value: u32) -> String {
    wrong(false, Count(Cell::new(value))).1
}
pub fn opaque(expected: &dyn Expected) -> String {
    <E as MakeErr>::invalid_type(true, expected).0
}
'''

MAIN = r'''
fn main() {
    println!("{}", expectedprobe::concrete(7));
    println!("{}", expectedprobe::success(9));
}
'''


LABELS = r'''
use core::fmt;
pub trait Caption {
    fn render(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result;
}
pub trait Label {
    fn write(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result;
}
impl<T: Caption> Label for T {
    fn write(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.render(f)
    }
}
impl fmt::Display for dyn Label + '_ {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Label::write(self, f)
    }
}
impl fmt::Debug for dyn Label + '_ {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("debug")
    }
}
'''

FORWARDING = r'''
use labels::{Caption, Label};
use core::fmt;
pub struct Message(pub String);
fn store(s: String) -> Message { Message(s) }
fn convert<T: fmt::Display>(value: T) -> Message { store(value.to_string()) }
pub fn show(v: u32, label: &dyn Label) -> Message {
    convert(format_args!("{}: {}", v, label))
}
pub fn debug(v: u32, label: &dyn Label) -> Message {
    convert(format_args!("{}: {:?}", v, label))
}
pub fn forward(v: u32, label: &dyn Label) -> Message {
    if v == 0 { return store(String::new()) }
    show(v, label)
}
pub fn indirect(v: u32, label: &dyn Label) -> Message {
    forward(v, label)
}
pub fn cast<N: Into<u32>>(v: N, label: &dyn Label) -> Message {
    forward(v.into(), label)
}
pub fn via<T: Caption>(v: u16, label: T) -> String { cast(v, &label).0 }
pub fn concrete_cast(v: u16) -> String { via(v, Number(v as u32)) }
pub fn bad_cast(v: u16) -> String { via(v, Counter(core::cell::Cell::new(0))) }
pub fn generic<T: Caption>(v: u32, label: T) -> String {
    indirect(v, &label).0
}
pub struct Number(pub u32);
impl Caption for Number {
    fn render(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "number {}", self.0)
    }
}
pub fn wrapper<T: Caption>(v: u32, label: T) -> String { generic(v, label) }
pub fn concrete(v: u32) -> String { wrapper(v, Number(v)) }
pub fn mixed(v: u32, label: &dyn Label) -> Message {
    if core::ptr::eq(label,label) { forward(v,label) } else { show(3,label) }
}
pub struct Counter(pub core::cell::Cell<u32>);
impl Caption for Counter {
    fn render(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.set(self.0.get() + 1);
        f.write_str("counter")
    }
}
pub fn counter(v: u32) -> String { wrapper(v, Counter(core::cell::Cell::new(v))) }
pub fn via_counter(v: u32) -> String { counter(v) }
'''

FORWARDING_MAIN = r'''
use labels::Caption;
use probe::*;
use core::{cell::Cell, fmt};
struct Tally(Cell<u32>);
impl Caption for Tally {
    fn render(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.set(self.0.get() + 1);
        f.write_str("città")
    }
}
fn main() {
    for v in [0, 1, 7, u32::MAX] {
        for fun in [show,forward,indirect] {
            let counter = Tally(Cell::new(0));
            let message = fun(v, &counter).0;
            println!("{}|{}",counter.0.get(),message);
        }
        println!("{}|{}",generic(v,Number(v)),concrete(v));
        let n = v as u16;
        let counter = Tally(Cell::new(0));
        let message = cast(n, &counter).0;
        println!("{}|{}|{}", counter.0.get(), message, concrete_cast(n));
    }
}
'''


def installed():
    if not shutil.which("rustup") or not shutil.which("blood") or not shutil.which("cargo"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class FormatExpectedTraitOperation(unittest.TestCase):
    def test_blanket_expected_impl_invokes_generic_expecting_operation(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text(
                '[package]\nname="expectedprobe"\nversion="0.1.0"\nedition="2024"\n'
            )
            (crate / "src/lib.rs").write_text(SOURCE)
            (crate / "src/main.rs").write_text(MAIN)
            oracle = subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet"], cwd=crate, text=True
            ).splitlines()
            self.assertEqual(len(oracle), 2)
            self.assertIn("expected number 7", oracle[0])
            self.assertEqual(oracle[1], "10")

            port = root / "port"
            translated = subprocess.run(
                [*CLI, crate / "Cargo.toml", port], text=True, capture_output=True
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {f["name"]: f for f in report["functions"]}
            self.assertIsNone(functions["wrong"]["todo"], translated.stderr)
            self.assertIsNone(functions["concrete"]["todo"])
            self.assertIsNone(functions["success"]["todo"])
            self.assertIsNotNone(functions["opaque"]["todo"])
            self.assertIsNotNone(functions["count_cell"]["todo"])
            generated = (port / "port.blood").read_text()
            self.assertIn("BaTrait_Descriptor.expecting", generated)
            self.assertIn("impl BaTrait_Descriptor for Text", generated)

            (port / "expected_test.blood").write_text(
                "namespace baport\n\n"
                'test "recovered expected implementor" {\n'
                "    let direct = wrong<Text>(false, move Text { field0: 7u32 })\n"
                "    assert direct.1 == " + json.dumps(oracle[0]) + "\n"
                "    assert wrong<Text>(true, move Text { field0: 9u32 }).0 == 10u32\n"
                "    assert concrete(7u32) == " + json.dumps(oracle[0]) + "\n"
                "    assert success(9u32) == 10u32\n"
                "}\n"
            )
            self.check_port(root, port, 1)

    def test_dynamic_formatter_forwarding_across_crates(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "labels/src").mkdir(parents=True)
            (root / "labels/Cargo.toml").write_text(
                '[package]\nname="labels"\nversion="0.1.0"\nedition="2024"\n'
            )
            (root / "labels/src/lib.rs").write_text(LABELS)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname="probe"\nversion="0.1.0"\nedition="2024"\n'
                '[dependencies]\nlabels={path="labels"}\n'
            )
            (root / "src/lib.rs").write_text(FORWARDING)
            (root / "src/main.rs").write_text(FORWARDING_MAIN)
            oracle = subprocess.check_output(
                ["cargo", f"+{TOOLCHAIN}", "run", "--quiet", "--offline"], cwd=root, text=True
            ).splitlines()
            self.assertEqual(len(oracle), 20)
            rows = iter(oracle)
            port = root / "port"
            subprocess.run([*CLI, root / "Cargo.toml", port], check=True, capture_output=True)
            report = json.loads((port / "translation.json").read_text())
            todo = {f["name"]: f["todo"] for f in report["functions"]}
            for name in ("show", "forward", "indirect", "generic", "wrapper", "concrete",
                         "cast", "via", "concrete_cast"):
                self.assertIsNone(todo[name], name)
            for name in ("debug", "mixed", "counter", "via_counter", "bad_cast"):
                self.assertIsNotNone(todo[name], name)
            self.assertIn("cast__u16", [i["name"] for i in report["instances"] if not i["todo"]])
            lines = ["""namespace baport
impl BaTrait_std_convert_Into<u32> for u16 {
    fn into_T(move arg0: u16) -> u32 { arg0.to_u32() }
}"""]
            for n in (0, 1, 7, 2**32 - 1):
                for name in ("show", "forward", "indirect"):
                    count, value = next(rows).split("|")
                    mode = "move " if name == "show" else ""
                    lines.append(f'''
test "{name} {n}" {{
    let calls = 0u32
    let result = {name}({mode}{n}u32, {{ () -> str => {{
        calls += 1u32
        "città".clone()
    }} }})
    assert result.field0 == {json.dumps(value, ensure_ascii=False)}
    assert calls == {count}u32
}}''')
                generic, concrete = next(rows).split("|")
                lines.append(f'''
test "generic {n}" {{
    assert generic<Number>({n}u32, move Number {{ field0: {n}u32 }}) == {json.dumps(generic)}
    assert wrapper<Number>({n}u32, move Number {{ field0: {n}u32 }}) == {json.dumps(generic)}
    assert concrete({n}u32) == {json.dumps(concrete)}
}}''')
                count, value, concrete_cast = next(rows).split("|")
                small = n & 0xffff
                lines.append(f'''
test "specialized forwarder {n}" {{
    let calls = 0u32
    let a = cast<u16>(move {small}u16, {{ () -> str => {{
        calls += 1u32
        "città".clone()
    }} }})
    assert a.field0 == {json.dumps(value, ensure_ascii=False)}
    assert calls == {count}u32
    let b = cast__u16({small}u16, {{ () -> str => {{
        calls += 1u32
        "città".clone()
    }} }})
    assert b.field0 == {json.dumps(value, ensure_ascii=False)}
    assert calls == {2 * int(count)}u32
    assert via<Number>({small}u16, move Number {{ field0: {small}u32 }}) == {json.dumps(concrete_cast)}
    assert concrete_cast({small}u16) == {json.dumps(concrete_cast)}
}}''')
            (port / "caption_test.blood").write_text("\n".join(lines) + "\n")
            self.check_port(root, port, len(oracle))

    def check_port(self, root, port, count):
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
            cwd=port, env=env, text=True, capture_output=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", root / "native.db"],
            cwd=port, env=env, text=True, capture_output=True,
        )
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        self.assertIn(
            f"picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0",
            native.stdout,
        )


if __name__ == "__main__":
    unittest.main()
