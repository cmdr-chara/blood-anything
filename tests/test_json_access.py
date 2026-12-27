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
        (True, br'"a\n\"b":'), (False, br', "x\\\/\b\f\r\t"'),
        (True, br'"\u0000\u007f\u0080\u07ff"'), (True, br'"\u0800\uffff"'),
        (True, br'"\ud800\udc00\udbff\udfff"'), (True, br'"\ud83d\ude00"'),
        (True, br'"a\q"'), (True, b'"abc\\'), (True, br'"\u12'),
        (True, br'"\uzyxw"'), (True, br'"\ud800"'), (True, br'"\udc00"'),
        (True, br'"\ud800\n"'), (True, br'"\ud800\u1234"'),
        (True, br'"\ud800'), (True, br'"pre\u0041post\nend":'),
        (True, br'"pre\nno end'), (True, b'"a\x01b"'),
    ],
    "value": [
        (False, b" : null,"), (False, b" : truX"), (False, b":"),
        (False, b"\nfalse"), (False, b""), (False, b": [1,2]"),
    ],
}

# parse_escape begins immediately after the backslash. Byte mode also
# accepts unpaired surrogates and can recurse into a non-Unicode escape.
BYTE_ESCAPES = [br"ud800!", br"udc00", br"ud800\n", br"ud800\u0041",
                br"ud800\ud801\udc00", br"ud800\q"]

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
                d.deserialize_string(self)
            }
        }
    }
    impl<'de> serde::de::Visitor<'de> for Seed {
        type Value = u32;
        fn expecting(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
            f.write_str("key")
        }
        fn visit_str<E: serde::de::Error>(self, key: &str) -> core::result::Result<u32, E> {
            Ok(100 + key.len() as u32)
        }
        fn visit_borrowed_str<E: serde::de::Error>(self, key: &'de str)
            -> core::result::Result<u32, E>
        {
            Ok(1 + key.len() as u32)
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
    std::println!("{{:?}}", a.de.scratch);
""")
        module.write("}\n")
    with (root / "src/read.rs").open("a") as module:
        module.write("\npub(crate) fn byte_escapes() {\n")
        for data in BYTE_ESCAPES:
            module.write(f"""
    let mut r = SliceRead::new(&{list(data)});
    let mut scratch = alloc::vec![42];
    let result = parse_escape(&mut r, false, &mut scratch);
    match result {{
        Ok(()) => std::println!("{{}} ok", r.index),
        Err(e) => std::println!("{{}} {{}}", r.index, e),
    }}
    std::println!("{{:?}}", scratch);
""")
        module.write("}\n")
    with (root / "src/lib.rs").open("a") as lib:
        lib.write("\n#[doc(hidden)] pub fn bytes_probe() { read::byte_escapes() }\n")
    (root / "src/main.rs").write_text("fn main() { serde_json::probe(); serde_json::bytes_probe(); }\n")
    return subprocess.check_output(
        ["cargo", "+nightly-2026-10-01", "run", "--quiet", "--bin", "serde_json"],
        cwd=root, text=True,
    ).splitlines()


def witnesses(source):
    yield "namespace baport"
    yield "struct Seed {}"
    for name in ("BaTrait_serde_de_DeserializeSeed", "BaTrait_serde_de_Visitor"):
        methods = re.search(r"pub trait " + name + r"<Self_Value> \{(.*?)\n\}", source, re.S)[1]
        yield f"impl {name}<u32> for Seed {{"
        for method in methods.strip().splitlines():
            body = "assert false"
            if "fn visit_borrowed_str_error__Error" in method:
                body = "let bytes: [u8] = arg1; .Ok(1 + bytes.len().to_u32())"
            if "fn visit_str_error__Error" in method:
                body = "let bytes: [u8] = arg1; .Ok(100 + bytes.len().to_u32())"
            yield method.replace("Self_Value", "u32") + f" {{ {body} }}"
        yield "}"
    # Blood rejects mutation of a whole record containing an immutable
    # slice. Own the input bytes and call the translated escape parser.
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
    fn decode_hex_escape(mut r: Input) -> std.Result<u16, Error> {
        let i = r.index
        if i + 4 > r.bytes.len() {
            r.index = r.bytes.len()
            let p = at(r, r.index)
            return .Err(error__Error_syntax(move ErrorCode.EofWhileParsingString, p.line, p.column))
        }
        r.index += 4
        match decode_four_hex_digits(r.bytes[i], r.bytes[i+1], r.bytes[i+2], r.bytes[i+3]) {
            .Some(n) => .Ok(n),
            .None => {
                let p = at(r, r.index)
                .Err(error__Error_syntax(move ErrorCode.InvalidEscape, p.line, p.column))
            }
        }
    }
    fn parse_str(mut r: Input, mut scratch: Vec<u8>) -> std.Result<Reference<str>, Error> {
        let start = r.index
        let copied = false
        while r.index < r.bytes.len() && r.bytes[r.index] != 34 {
            if r.bytes[r.index] < 32 {
                r.index += 1
                let p = at(r, r.index)
                return .Err(error__Error_syntax(move ErrorCode.ControlCharacterWhileParsingString, p.line, p.column))
            }
            if r.bytes[r.index] == 92 {
                copied = true
                while start < r.index {
                    scratch.push(r.bytes[start])
                    start += 1
                }
                r.index += 1
                match (try parse_escape<Input>(mut r, true, mut scratch)) {
                    .Ok(_) => { start = r.index },
                    .Err(e) => { return .Err(e.value) }
                }
                continue
            }
            r.index += 1
        }
        if r.index == r.bytes.len() {
            let p = at(r, r.index)
            return .Err(error__Error_syntax(move ErrorCode.EofWhileParsingString, p.line, p.column))
        }
        let end = r.index
        r.index += 1
        if copied {
            while start < end {
                scratch.push(r.bytes[start])
                start += 1
            }
            return match (try std.text.from_utf8_slice(scratch[..])) {
                .Ok(s) => .Ok(Reference<str>.Copied { field0: s }),
                .Err(_) => { assert false }
            }
        }
        match (try std.text.from_utf8_slice(r.bytes[start..end])) {
            .Ok(s) => .Ok(Reference<str>.Borrowed { field0: s }),
            .Err(_) => { assert false }
        }
    }
    fn set_failed(mut r: Input, mut failed: bool) { assert false }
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
            self.assertEqual(len(expected), 96)
            tests = list(witnesses((port / "port.blood").read_text()))
            results = iter(expected)

            def scratch_checks(name):
                scratch = json.loads(next(results))
                checks = [f"assert {name}.len() == {len(scratch)}"]
                checks.extend(f"assert {name}[{j}] == {b}" for j, b in enumerate(scratch))
                return "\n    ".join(checks)

            for i, (access, method, first, data) in enumerate(cases()):
                line = next(results)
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
    {scratch_checks("a.de.scratch")}
    {check}
}}
""")
            for i, data in enumerate(BYTE_ESCAPES):
                pos, outcome = next(results).split(" ", 1)
                tests.append(f"""
test "byte escape {i}" {{
    let r = Input {{ bytes: {list(data)}, index: 0 }}
    let scratch: Vec<u8> = [42]
    let result = try parse_escape<Input>(mut r, false, mut scratch)
    let msg: str = match result {{ .Ok(_) => "ok", .Err(e) => error__Error_fmt(e.value) }}
    assert msg == {json.dumps(outcome)}
    assert r.index == {pos}
    {scratch_checks("scratch")}
}}
""")
            self.assertEqual(list(results), [])
            (port / "access_test.blood").write_text("\n".join(tests))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            for command in (["check", "--json", "--all-errors"], ["test", "--engine", "native"]):
                run = subprocess.run(["blood", *command], cwd=port, env=env,
                                     text=True, capture_output=True)
                output = run.stdout + run.stderr
                self.assertEqual(run.returncode, 0, output)
                if command[0] == "check":
                    self.assertTrue(json.loads(run.stdout)["ok"], output)
            self.assertIn("executed=48 passed=48 failed=0", output, output)
