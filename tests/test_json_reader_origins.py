"""Compare the pinned JSON readers with their native Blood translation."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
JSON = Path(os.environ.get("BLOOD_ANYTHING_SERDE_JSON", ROOT.parent / "clones/json"))
NIGHTLY = "nightly-2026-10-01"

SKIPS = [
    (b"", 0, True),
    (b"a" * 8, 0, True),
    (b"a" * 9, 0, True),
    (b"a" * 18 + b"\\", 1, True),
    (b"a" * 15 + b'"aaaa', 1, True),
    (b"a" * 8 + b"\x01" + b"a" * 10, 0, True),
    (b"a" * 8 + b'\x01"' + b"a" * 10, 0, False),
    (b'a\\"', 1, True),
    (b"a" * 12 + b'\x1f\\"', 3, True),
    (b"a" * 30 + b'"', 4, False),
]
STRINGS = [
    b'"', b'hello"', b'abc\\n"', b'abc\\u0123"', b"", b"abc",
    b'ab\\k"', b'a\\u0x00"', b"1234567890123456789\x01", b"\\u123",
]
HEX = [b"00af", b"F00D", b"xx00", b"ff"]
PARSES = [
    (data, scratch, validate)
    for data in STRINGS + [
        'città"'.encode(), b'\xff"', b'\x01"', b'!\\""', b'\\uD83D\\uDE00"',
        b'\\uD800"', b'\\uDC00"', b'\\t\\n\\\\\\/"', b'\\', b'long string here"tail',
    ]
    for scratch in ([], [65, 66])
    for validate in (True, False)
]
READS = [
    (reader, method, data, prefix)
    for reader in ("SliceRead", "StrRead")
    for method in ("parse_str", "parse_str_raw")
    for data, prefix, validate in PARSES
    if validate and (reader == "SliceRead" or b"\xff" not in data)
]
HELPERS = [
    (method, data, validate)
    for method, inputs in (
        ("parse_escape", [b"n", b"k", b"", b"u0041", b"uD800\\uDC00", b"uDC00"]),
        ("parse_unicode_escape", [b"1234", b"12", b"D800", b"D800\\uDE03", b"DC00"]),
        ("peek_or_eof", [b"", b"\xff", b"123"]),
        ("error", [b"", b"a\nb"]),
        ("as_str", [b"", b"abc", b"a\xff", b"\xf0\x9f"]),
    )
    for data in inputs
    for validate in ((True, False) if method.startswith("parse_") else (True,))
]


def reader_oracle(root):
    # The scanning method is private. Compile a probe in a temporary copy
    # of the Rust module, leaving the checkout used by the translator intact.
    shutil.copytree(JSON / "src", root / "src")
    for name in ("Cargo.toml", "Cargo.lock", "build.rs"):
        if (JSON / name).is_file():
            shutil.copy2(JSON / name, root / name)
    with (root / "src/lib.rs").open("a") as lib:
        lib.write("\n#[doc(hidden)] pub use read::probe;\n")
    with (root / "src/read.rs").open("a") as read:
        read.write("""
/// Run the reader cases against the original methods.
pub fn probe() {
    use std::println;
    fn strings<'a>(mut r: impl Read<'a>) {
        let ok = r.ignore_str().is_ok();
        println!("{} {}", ok, r.byte_offset());
    }
    fn hex<'a>(mut r: impl Read<'a>) {
        let value = r.decode_hex_escape().map(u32::from).unwrap_or(65536);
        println!("{} {}", value, r.byte_offset());
    }
    fn read_bytes<'a>(mut reader: impl Read<'a>, prefix: &[u8], raw: bool) {
        let mut scratch = prefix.to_vec();
        let result = if raw {
            reader.parse_str_raw(&mut scratch)
        } else {
            reader.parse_str(&mut scratch).map(|s| match s {
                Reference::Borrowed(s) => Reference::Borrowed(s.as_bytes()),
                Reference::Copied(s) => Reference::Copied(s.as_bytes()),
            })
        };
        let (tag, bytes, message) = match result {
            Ok(Reference::Borrowed(s)) => (0, s.to_vec(), std::string::String::new()),
            Ok(Reference::Copied(s)) => (1, s.to_vec(), std::string::String::new()),
            Err(e) => (2, Vec::new(), std::format!("{}", e)),
        };
        println!("{} {}|{}|{:?}|{:?}", tag, reader.byte_offset(), message, scratch, bytes);
    }
    fn parse(data: &[u8], prefix: &[u8], validate: bool) {
        let mut r = SliceRead::new(data);
        let mut scratch = prefix.to_vec();
        let mut calls = 0;
        let result = r.parse_str_bytes(&mut scratch, validate, |reader, bytes| {
            calls += 1;
            match bytes.first() {
                Some(v) if *v != b'!' => Ok(v),
                _ => error(reader, ErrorCode::InvalidNumber),
            }
        });
        let (value, message) = match result {
            Ok(Reference::Borrowed(v)) => (u32::from(*v), std::string::String::new()),
            Ok(Reference::Copied(v)) => (256 + u32::from(*v), std::string::String::new()),
            Err(e) => (512, std::format!("{}", e)),
        };
        println!("{} {} {}|{}|{:?}", value, calls, r.index, message, scratch);
    }
    fn helper(data: &[u8], method: &str, validate: bool) {
        let mut r = SliceRead::new(data);
        let mut scratch = std::vec![17u8];
        let result = match method {
            "parse_escape" => parse_escape(&mut r, validate, &mut scratch),
            "parse_unicode_escape" => parse_unicode_escape(&mut r, validate, &mut scratch),
            "peek_or_eof" => peek_or_eof(&mut r).map(|b| scratch.push(b)),
            "error" => {
                r.index = data.len();
                error(&r, ErrorCode::InvalidNumber)
            }
            "as_str" => {
                r.index = data.len();
                as_str(&r, data).map(|s| scratch.extend_from_slice(s.as_bytes()))
            }
            _ => unreachable!(),
        };
        let message = result.err().map(|e| std::format!("{}", e)).unwrap_or_default();
        println!("{}|{}|{:?}", r.index, message, scratch);
    }
""")
        for data, scratch, validate in PARSES:
            read.write(f"    parse(&{list(data)}, &{scratch}, {str(validate).lower()});\n")
        for reader, method, data, prefix in READS:
            value = f"&{list(data)}"
            if reader == "StrRead":
                value = f"core::str::from_utf8({value}).unwrap()"
            raw = str(method == "parse_str_raw").lower()
            read.write(f"    read_bytes({reader}::new({value}), &{prefix}, {raw});\n")
        for method, data, validate in HELPERS:
            read.write(f'    helper(&{list(data)}, "{method}", {str(validate).lower()});\n')
        for data, start, control in SKIPS:
            read.write(f"""
    let mut r = SliceRead::new(&{list(data)});
    r.index = {start};
    r.skip_to_escape({str(control).lower()});
    println!("{{}}", r.index);
""")
        for reader in ("SliceRead", "StrRead"):
            for method, inputs in (("strings", STRINGS), ("hex", HEX)):
                for data in inputs:
                    value = f"&{list(data)}"
                    if reader == "StrRead":
                        value = f"core::str::from_utf8({value}).unwrap()"
                    read.write(f"    {method}({reader}::new({value}));\n")
        read.write("}\n")
    (root / "src/main.rs").write_text("fn main() { serde_json::probe(); }\n")
    return subprocess.check_output(
        ["cargo", f"+{NIGHTLY}", "run", "--quiet", "--bin", "serde_json"],
        cwd=root, text=True,
    ).splitlines()


@unittest.skipUnless((JSON / "Cargo.toml").is_file() and shutil.which("blood"),
                     "requires pinned serde_json and native Blood")
@unittest.skipUnless((SKILL / "rustc/src/lower/byte_search.rs").is_file(),
                     "requires the verified memchr lowering")
class JsonReaders(unittest.TestCase):
    def test_native_readers(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc",
                 JSON / "Cargo.toml", port],
                check=True, stdout=subprocess.PIPE,
            )
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(todos["read__SliceRead__a__skip_to_escape"])
            for reader in ("SliceRead", "StrRead"):
                for method in ("ignore_str", "decode_hex_escape", "parse_str", "parse_str_raw"):
                    self.assertIsNone(todos[f"read__{reader}__a__{method}"])

            lines = reader_oracle(root)
            self.assertIsNone(todos["read__SliceRead__a__parse_str_bytes"])
            self.assertIsNone(todos["_mut_R_parse_str_raw"])
            self.assertEqual(len(lines), 38 + len(PARSES) + len(READS) + len(HELPERS))
            results = iter(lines)
            tests = ["namespace baport"]
            for i, (data, prefix, validate) in enumerate(PARSES):
                status, message, buffer = next(results).split("|")
                value, calls, index = status.split()
                expected = json.loads(buffer)
                tests.append(f"""
test "parse {i}" {{
    let r = SliceRead {{ baFull_slice: {list(data)}, baLen_slice: {len(data)}, index: 0 }}
    let scratch: Vec<u8> = {prefix}
    let calls = 0u32
    let result = try read__SliceRead__a__parse_str_bytes<u8>(
        mut r, mut scratch, {str(validate).lower()},
        {{ (reader: SliceRead, bytes: [u8]) -> std.Result<u8, Error> => {{
            calls += 1u32
            if bytes.is_empty() || bytes[0] == 33 {{
                let p = read__SliceRead__a__position(reader)
                std.Result<u8, Error>.Err(Error {{ err: ErrorImpl {{
                    code: .InvalidNumber, line: p.line, column: p.column
                }} }})
            }} else {{ std.Result<u8, Error>.Ok(bytes[0]) }}
        }} }}
    )
    let value: u32 = match result {{
        .Ok(.Borrowed {{ field0: v }}) => v.to_u32(),
        .Ok(.Copied {{ field0: v }}) => v.to_u32() + 256,
        .Err(e) => {{ assert error__Error_fmt(e.value) == {json.dumps(message)}; 512 }}
    }}
    assert value == {value}
    assert calls == {calls}
    assert r.index == {index}
    assert scratch.len() == {len(expected)}
    {"".join(f"assert scratch[{j}] == {byte}; " for j, byte in enumerate(expected))}
}}
""")
            # Generic mutable arguments must own their storage in Blood.
            # Delegate trait operations to the translated reader and
            # copy its cursor back on both success and failure.
            for reader in ("SliceRead", "StrRead"):
                view = "SliceRead { baFull_slice: r.data, baLen_slice: r.data.len(), index: r.index }"
                position = "view.index"
                if reader == "StrRead":
                    view = f"StrRead {{ delegate: {view} }}"
                    position = "view.delegate.index"
                delegates = []
                for method, output in (
                    ("next", "Option<u8>"), ("peek", "Option<u8>"),
                    ("decode_hex_escape", "u16"), ("parse_str", "Reference<str>"),
                    ("parse_str_raw", "Reference<Vec<u8>>"),
                ):
                    parse = method.startswith("parse_str")
                    param = ", mut scratch: Vec<u8>" if parse else ""
                    argument = ", mut scratch" if parse else ""
                    delegates.append(f"""
    fn {method}(mut r: Self{param}) -> std.Result<{output}, Error> {{
        let view = {view}
        let result = try read__{reader}__a__{method}(mut view{argument})
        r.index = {position}
        match result {{ .Ok(s) => .Ok(s), .Err(e) => .Err(e.value) }}
    }}""")
                tests.append(f"""
priv struct Owned{reader} {{ priv data: Vec<u8>, priv index: u64 }}
impl BaTrait_read_private_Sealed for Owned{reader} {{}}
impl BaTrait_read_Read for Owned{reader} {{
    fn should_early_return_if_failed() -> bool {{ false }}
    fn byte_offset(r: Self) -> u64 {{ assert false }}
    fn ignore_str(mut r: Self) -> std.Result<(), Error> {{ assert false }}
    fn peek_position(r: Self) -> Position {{ assert false }}
    fn position(r: Self) -> Position {{ read__{reader}__a__position({view}) }}
    fn set_failed(mut r: Self, mut failed: bool) {{ assert false }}
    fn discard(mut r: Self) {{
        let view = {view}
        read__{reader}__a__discard(mut view)
        r.index = {position}
    }}
    {"".join(delegates)}
}}
""")
            for i, (reader, method, data, prefix) in enumerate(READS):
                status, message, buffer, content = next(results).split("|")
                tag, index = status.split()
                expected = json.loads(buffer)
                text = json.loads(content)
                initial = f"SliceRead {{ baFull_slice: {list(data)}, baLen_slice: {len(data)}, index: 0 }}"
                cursor = "r.index"
                if reader == "StrRead":
                    initial = f"StrRead {{ delegate: {initial} }}"
                    cursor = "r.delegate.index"
                calls = [(f"read__{reader}__a__{method}", initial, cursor, ""),
                         (f"_mut_R_{method}<Owned{reader}>",
                          f"Owned{reader} {{ data: {list(data)}, index: 0 }}", "r.index", "")]
                if reader == "SliceRead":
                    if method == "parse_str":
                        ty = "str"
                        callback = """true, { (reader: SliceRead, bytes: [u8]) -> std.Result<str, Error> =>
                            match (try as_str__read__SliceRead____(reader, bytes)) {
                                .Ok(s) => std.Result<str, Error>.Ok(s),
                                .Err(e) => std.Result<str, Error>.Err(e.value)
                            } }"""
                    else:
                        ty = "Vec<u8>"
                        callback = """false, { (reader: SliceRead, bytes: [u8]) -> std.Result<Vec<u8>, Error> =>
                            std.Result<Vec<u8>, Error>.Ok(bytes.to_vec()) }"""
                    calls.append((f"read__SliceRead__a__parse_str_bytes<{ty}>", initial, cursor, ", " + callback))
                for call, initial, cursor, extra in calls:
                    tests.append(f"""
test "{call} {i}" {{
    let r = {initial}
    let scratch: Vec<u8> = {prefix}
    let result = try {call}(mut r, mut scratch{extra})
    let tag: u32 = match result {{
        .Ok(.Borrowed {{ field0: s }}) => {{ checkText(s, {text}); 0 }},
        .Ok(.Copied {{ field0: s }}) => {{ checkText(s, {text}); 1 }},
        .Err(e) => {{ assert error__Error_fmt(e.value) == {json.dumps(message)}; 2 }}
    }}
    assert tag == {tag}
    assert {cursor} == {index}
    assert scratch.len() == {len(expected)}
    {"".join(f"assert scratch[{j}] == {byte}; " for j, byte in enumerate(expected))}
}}
""")
            tests.append("""
priv fn checkText(actual: [u8], expected: [u8]) {
    assert actual.len() == expected.len()
    for i in 0u64..expected.len() { assert actual[i] == expected[i] }
}
""")
            for i, (method, data, validate) in enumerate(HELPERS):
                index, message, scratch = next(results).split("|")
                start = len(data) if method in ("as_str", "error") else 0
                args = {
                    "error": "r, move ErrorCode.InvalidNumber",
                    "as_str": f"r, {list(data)}",
                    "peek_or_eof": "mut r",
                }.get(method, f"mut r, {str(validate).lower()}, mut scratch")
                success = {
                    "peek_or_eof": "scratch.push(v)",
                    "as_str": "let bytes: [u8] = v; for byte in bytes { scratch.push(byte) }",
                }.get(method, "()")
                for generic in (False, True):
                    if generic:
                        reader, length = "OwnedSliceRead { data", ""
                        call = "error<OwnedSliceRead, u8>" if method == "error" else f"{method}<OwnedSliceRead>"
                    else:
                        reader, length = "SliceRead { baFull_slice", f", baLen_slice: {len(data)}"
                        call = "error__read__SliceRead_____T<u8>" if method == "error" else f"{method}__read__SliceRead____"
                    tests.append(f"""
test "helper {call} {i}" {{
    let r = {reader}: {list(data)}{length}, index: {start} }}
    let scratch: Vec<u8> = [17]
    let result = try {call}({args})
    match result {{
        .Ok(v) => {{ assert {str(not message).lower()}; {success} }},
        .Err(e) => {{ assert error__Error_fmt(e.value) == {json.dumps(message)} }}
    }}
    assert r.index == {index}
    checkText(scratch, {scratch})
}}
""")
            for i, (data, start, control) in enumerate(SKIPS):
                tests.append(f"""
test "scan {i}" {{
    let r = SliceRead {{ baFull_slice: {list(data)}, baLen_slice: {len(data)}, index: {start} }}
    read__SliceRead__a__skip_to_escape(mut r, {str(control).lower()})
    assert r.index == {next(results)}
}}
""")
            for reader in ("SliceRead", "StrRead"):
                for method, inputs in (("ignore_str", STRINGS), ("decode_hex_escape", HEX)):
                    for i, data in enumerate(inputs):
                        expected, position = next(results).split()
                        value = f"SliceRead {{ baFull_slice: {list(data)}, baLen_slice: {len(data)}, index: 0 }}"
                        field = "r.index"
                        if reader == "StrRead":
                            value = f"StrRead {{ delegate: {value} }}"
                            field = "r.delegate.index"
                        if method == "ignore_str":
                            ty, arms = "bool", ".Ok(_) => true, .Err(_) => false"
                        else:
                            ty, arms = "u32", ".Ok(v) => v.to_u32(), .Err(_) => 65536"
                        tests.append(f"""
test "{reader} {method} {i}" {{
    let r = {value}
    let value: {ty} = match (try read__{reader}__a__{method}(mut r)) {{ {arms} }}
    assert value == {expected}
    assert {field} == {position}
}}
""")
            (port / "reader_test.blood").write_text("\n".join(tests))
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"], cwd=port, env=env,
                text=True, capture_output=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertTrue(json.loads(check.stdout)["ok"])
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db"], cwd=port, env=env,
                text=True, capture_output=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output)
            count = len(lines) + len(READS) + len(HELPERS) + sum(r == "SliceRead" for r, *_ in READS)
            self.assertIn(f"picked={count} executed={count} passed={count} failed=0 skipped=0 refused=0", output)
