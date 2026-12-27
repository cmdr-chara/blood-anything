"""Compare cursor, separator state and errors for the JSON access traits."""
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
JSON = Path(os.environ.get("BLOOD_ANYTHING_SERDE_JSON", ROOT.parent / "clones/json"))
CASES = {
    "element": [
        (True, b" ]"), (True, b"true,"), (True, b"  truX"),
        (True, b"\n"), (False, b" , false]"), (False, b",]"),
        (False, b" ,  "), (False, b"null"), (False, b"]"),
    ],
    "key": [
        (True, b' "a":'), (True, b" }"), (True, b"1"),
        (True, b""), (False, b' , "key"'), (False, b" , }"),
        (False, b",x"), (False, b",\n"), (False, b'"no comma"'),
    ],
    "value": [
        (False, b" : null,"), (False, b" : truX"), (False, b":"),
        (False, b"\nfalse"), (False, b""), (False, b": [1,2]"),
    ],
}

PROBE = """
/// Exercise the original access methods and observe the reader after each call.
pub fn probe() {
    use serde::de::{MapAccess as _, SeqAccess as _};
    struct Seed(bool);
    impl<'de> serde::de::DeserializeSeed<'de> for Seed {
        type Value = u32;
        fn deserialize<D: serde::Deserializer<'de>>(self, d: D)
            -> core::result::Result<u32, D::Error>
        {
            if self.0 {
                let _: serde::de::IgnoredAny = serde::de::Deserialize::deserialize(d)?;
                Ok(17)
            } else {
                let key: alloc::string::String = serde::de::Deserialize::deserialize(d)?;
                Ok(1 + key.len() as u32)
            }
        }
    }
    fn show(result: Result<Option<u32>>, first: bool, at: usize) {
        match result {
            Ok(Some(n)) => std::println!("{} {} {}", at, first, n),
            Ok(None) => std::println!("{} {} none", at, first),
            Err(e) => std::println!("{} {} {}", at, first, e),
        }
    }
"""


def cases():
    for kind, inputs in CASES.items():
        for first, data in inputs:
            access = "SeqAccess" if kind == "element" else "MapAccess"
            yield access, f"next_{kind}_seed", str(first).lower(), list(data)


def oracle(root):
    shutil.copytree(JSON / "src", root / "src")
    for name in ("Cargo.toml", "Cargo.lock", "build.rs"):
        if (JSON / name).is_file():
            shutil.copy2(JSON / name, root / name)
    with (root / "src/lib.rs").open("a") as lib:
        lib.write("\n#[doc(hidden)] pub use de::probe;\n")
    with (root / "src/de.rs").open("a") as module:
        module.write(PROBE)
        for access, method, first, data in cases():
            consume = str(method != "next_key_seed").lower()
            wrap = ".map(Some)" if method == "next_value_seed" else ""
            module.write(f"""
    let mut d = Deserializer::from_slice(&{data});
    let mut a = {access} {{ de: &mut d, first: {first} }};
    let result = a.{method}(Seed({consume})){wrap};
    show(result, a.first, a.de.read.byte_offset());
""")
        module.write("}\n")
    (root / "src/main.rs").write_text("fn main() { serde_json::probe(); }\n")
    return subprocess.check_output(
        ["cargo", "+nightly-2026-10-01", "run", "--quiet", "--bin", "serde_json"],
        cwd=root, text=True,
    ).splitlines()


def witnesses(source):
    yield "namespace baport"
    yield "@derive(Copy)\nstruct Seed {}"
    for name in ("BaTrait_serde_de_DeserializeSeed", "BaTrait_serde_de_Visitor"):
        methods = re.search(r"pub trait " + name + r"<Self_Value> \{(.*?)\n\}", source, re.S)[1]
        yield f"impl {name}<u32> for Seed {{"
        for method in methods.strip().splitlines():
            body = "assert false"
            if "fn visit_bool_error__Error" in method:
                body = ".Ok(if arg1 { 1 } else { 0 })"
            if "fn visit_borrowed_str_error__Error" in method:
                body = "let bytes: [u8] = arg1; .Ok(1 + bytes.len().to_u32())"
            yield method.replace("Self_Value", "u32") + f" {{ {body} }}"
        yield "}"
    # Blood rejects mutation of a whole record containing an immutable
    # slice. Own the input bytes and support only unescaped test keys.
    yield """
struct Input { bytes: Vec<u8>, index: u64 }
fn at(r: Input, limit: u64) -> Position {
    let pos = Position { line: 1, column: 0 }
    let i = 0u64
    while i < limit && i < r.bytes.len() {
        if r.bytes[i] == 10 { pos.line += 1; pos.column = 0 }
        else { pos.column += 1 }
        i += 1
    }
    pos
}
impl BaTrait_read_Read for Input {
    fn position(r: Input) -> Position { at(r, r.index) }
    fn peek_position(r: Input) -> Position { at(r, r.index + 1) }
    fn byte_offset(r: Input) -> u64 { r.index }
    fn discard(mut r: Input) -> () { r.index += 1 }
    fn peek(mut r: Input) -> std.Result<Option<u8>, Error> {
        if r.index < r.bytes.len() { .Ok(.Some(r.bytes[r.index])) } else { .Ok(.None) }
    }
    fn next(mut r: Input) -> std.Result<Option<u8>, Error> {
        if r.index >= r.bytes.len() { return .Ok(.None) }
        let ch = r.bytes[r.index]
        r.index += 1
        .Ok(.Some(ch))
    }
    fn ignore_str(mut r: Input) -> std.Result<(), Error> { assert false }
    fn decode_hex_escape(mut r: Input) -> std.Result<u16, Error> { assert false }
    fn parse_str(mut r: Input, mut scratch: Vec<u8>) -> std.Result<Reference<str>, Error> {
        let start = r.index
        while r.bytes[r.index] != 34 {
            assert r.bytes[r.index] >= 32 && r.bytes[r.index] != 92
            r.index += 1
        }
        let end = r.index
        r.index += 1
        match (try std.text.from_utf8_slice(r.bytes[start..end])) {
            .Ok(s) => .Ok(Reference<str>.Borrowed { field0: s }),
            .Err(_) => { assert false }
        }
    }
    fn set_failed(mut r: Input, mut failed: bool) { assert false }
}

@derive(Copy)
struct CopyInput { index: u64, false_input: bool }
fn copy_byte_at(false_input: bool, index: u64) -> u8 {
    if false_input {
        if index == 0 { 34 } else if index == 1 { 102 } else if index == 2 { 97 } else if index == 3 { 108 } else if index == 4 { 115 } else if index == 5 { 101 } else if index == 6 { 34 } else { 0 }
    } else {
        if index == 0 { 34 } else if index == 1 { 116 } else if index == 2 { 114 } else if index == 3 { 117 } else if index == 4 { 101 } else if index == 5 { 34 } else { 0 }
    }
}
fn copy_input_len(false_input: bool) -> u64 { if false_input { 7 } else { 6 } }
impl BaTrait_read_Read for CopyInput {
    fn position(r: CopyInput) -> Position { Position { line: 1, column: r.index } }
    fn peek_position(r: CopyInput) -> Position { Position { line: 1, column: r.index + 1 } }
    fn byte_offset(r: CopyInput) -> u64 { r.index }
    fn discard(mut r: CopyInput) -> () { r.index += 1 }
    fn peek(mut r: CopyInput) -> std.Result<Option<u8>, Error> {
        if r.index < copy_input_len(r.false_input) { .Ok(.Some(copy_byte_at(r.false_input, r.index))) } else { .Ok(.None) }
    }
    fn next(mut r: CopyInput) -> std.Result<Option<u8>, Error> {
        if r.index >= copy_input_len(r.false_input) { return .Ok(.None) }
        let ch = copy_byte_at(r.false_input, r.index)
        r.index += 1
        .Ok(.Some(ch))
    }
    fn ignore_str(mut r: CopyInput) -> std.Result<(), Error> { assert false }
    fn decode_hex_escape(mut r: CopyInput) -> std.Result<u16, Error> { assert false }
    fn parse_str(mut r: CopyInput, mut scratch: Vec<u8>) -> std.Result<Reference<str>, Error> { assert false }
    fn set_failed(mut r: CopyInput, mut failed: bool) { assert false }
}
"""
    for method in ("next_element_seed", "next_key_seed", "next_value_seed"):
        operation = re.search(r"pub trait (BaLoan_\w+_" + method + r"_deserialize\w*)<", source)[1]
        body = """
        match (try de__MapKey__a__R__deserialize_string<Input, u32, Seed>(mut input, move visitor)) {
            .Ok(n) => .Ok(n), .Err(e) => .Err(e.value)
        }
""" if method == "next_key_seed" else """
        match (try de__Deserializer_R__ignore_value<Input>(mut input)) {
            .Ok(_) => .Ok(17), .Err(e) => .Err(e.value)
        }
"""
        yield f"""
impl {operation}<Deserializer<Input>, std.Result<u32, Error>> for Seed {{
    fn invoke(move visitor: Seed, mut input: Deserializer<Input>) -> std.Result<u32, Error> {{
        {body}
    }}
}}
"""


@unittest.skipUnless((JSON / "Cargo.toml").is_file() and shutil.which("blood"),
                     "requires pinned serde_json and native Blood")
class JsonAccess(unittest.TestCase):
    def test_access(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc",
                 JSON / "Cargo.toml", port], check=True, stdout=subprocess.PIPE,
            )
            expected = oracle(root)
            self.assertEqual(len(expected), 24)
            tests = list(witnesses((port / "port.blood").read_text()))
            for i, ((access, method, first, data), line) in enumerate(zip(cases(), expected, strict=True)):
                pos, flag, outcome = line.split(" ", 2)
                if outcome == "none":
                    check = "assert match result { .Ok(.None) => true, _ => false }"
                elif outcome.isdigit():
                    pattern = "n" if method == "next_value_seed" else ".Some(n)"
                    check = f"assert match result {{ .Ok({pattern}) => n == {outcome}, _ => false }}"
                else:
                    check = f"""
    let msg: str = match result {{ .Ok(_) => "", .Err(e) => error__Error_fmt(e.value) }}
    assert msg == {json.dumps(outcome)}
"""
                tests.append(f"""
test "access {i}" {{
    let d = de__Deserializer_R__new<Input>(move Input {{ bytes: {data}, index: 0 }})
    let a = {access}View<Input> {{ de: d, first: {first} }}
    let result = try de__{access}__a__R__{method}<Input, u32, Seed>(mut a, move Seed {{}})
    assert a.de.read.index == {pos}
    assert a.first == {flag}
    {check}
}}
""")
            tests.append("""
test "mapkey bool generic copy reader true" {
    let d = de__Deserializer_R__new<CopyInput>(move CopyInput { index: 0, false_input: false })
    assert (de__MapKey__a__R__deserialize_bool<CopyInput, u32, Seed>(mut d, move Seed {}))? == 1
}
test "mapkey bool generic copy reader false" {
    let d = de__Deserializer_R__new<CopyInput>(move CopyInput { index: 0, false_input: true })
    assert (de__MapKey__a__R__deserialize_bool<CopyInput, u32, Seed>(mut d, move Seed {}))? == 0
}
""")
            (port / "access_test.blood").write_text("\n".join(tests))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            for command in (["check", "--json", "--all-errors"], ["test", "--engine", "native"]):
                run = subprocess.run(["blood", *command], cwd=port, env=env,
                                     text=True, capture_output=True)
                output = run.stdout + run.stderr
                self.assertEqual(run.returncode, 0, output)
                if command[0] == "check":
                    self.assertTrue(json.loads(run.stdout)["ok"], output)
            self.assertIn("executed=26 passed=26 failed=0", output, output)
