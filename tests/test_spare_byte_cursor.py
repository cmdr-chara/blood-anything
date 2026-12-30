"""Compare proven spare-capacity appends and the pinned JSON escape readers."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_typed import CLI, ROOT, TOOLCHAIN, installed

JSON = Path(os.environ.get("BLOOD_ANYTHING_SERDE_JSON", ROOT.parent / "clones/json"))

EMIT = """
pub fn emit(dst: &mut Vec<u8>, wide: bool, data: u8) {
    dst.reserve_exact(2);
    unsafe {
        let p = dst.as_mut_ptr().add(dst.len());
        let count = match wide {
            false => 1,
            true => { p.write(90); 2 }
        };
        p.add(count - 1).write(data);
        dst.set_len(dst.len() + count);
    }
}
pub fn called(dst: &mut [Vec<u8>], seq: &mut u8) {
    emit(&mut dst[{ *seq += 1; *seq as usize - 1 }],
         { *seq += 1; *seq == 2 }, { *seq += 2; *seq });
}
"""

# Each modification breaks a distinct proof. Only translate these bodies.
REJECT = {
    "gap": ("count - 1", "count"),
    "overwrite": ("count - 1", "0"),
    "short": ("reserve_exact(2)", "reserve_exact(1)"),
    "mismatch": ("dst.len() + count", "dst.len() + 2"),
    "escaped": ("p.add(count", "let saved = p; saved.add(count"),
    "reallocated": ("p.add(count", "dst.reserve(200); p.add(count"),
    "effect": ("write(data)", "write({ dst.clear(); data })"),
    "unknown": ("count - 1", "data as usize"),
    "different": ("dst.set_len", "other.set_len"),
    "wrong_origin": ("add(dst.len())", "add(other.len())"),
    "wrong_reserve": ("dst.reserve_exact", "other.reserve_exact"),
    "custom_len": ("dst.reserve_exact", """
        trait Length { fn len(&self) -> usize; }
        impl Length for &mut Vec<u8> {
            fn len(&self) -> usize { 0 }
        }
        dst.reserve_exact"""),
}

# A concrete caller in a temporary copy forces rustc to instantiate both
# generic decoders. No changes to the original reader code or the benchmark.
CALLER = """
#[allow(dead_code)]
pub fn decode(r: &mut SliceRead, unicode: bool, validate: bool, scratch: &mut Vec<u8>) -> Result<()> {
    if unicode {
        parse_unicode_escape(r, validate, scratch)
    } else {
        parse_escape(r, validate, scratch)
    }
}
"""

# The generic mut argument must be owned in Blood. Use the real translated
# hex reader and copy its offset back on both success and failure.
WITNESS = """
namespace baport
struct Input { bytes: Vec<u8>, index: u64 }
impl BaTrait_read_Read for Input {
    fn should_early_return_if_failed() -> bool { false }
    fn parse_str_raw(mut r: Input, mut scratch: Vec<u8>) -> std.Result<Reference<Vec<u8>>, Error> { assert false }
    fn position(r: Input) -> Position {
        read__SliceRead__a__position(SliceRead { baFull_slice: r.bytes, baLen_slice: r.bytes.len(), index: r.index })
    }
    fn peek_position(r: Input) -> Position { assert false }
    fn byte_offset(r: Input) -> u64 { r.index }
    fn discard(mut r: Input) -> () { r.index += 1 }
    fn next(mut r: Input) -> std.Result<Option<u8>, Error> {
        if r.index >= r.bytes.len() { return .Ok(.None) }
        let ch = r.bytes[r.index]
        r.index += 1
        .Ok(.Some(ch))
    }
    fn peek(mut r: Input) -> std.Result<Option<u8>, Error> {
        if r.index >= r.bytes.len() { return .Ok(.None) }
        .Ok(.Some(r.bytes[r.index]))
    }
    fn decode_hex_escape(mut r: Input) -> std.Result<u16, Error> {
        let s = SliceRead { baFull_slice: r.bytes, baLen_slice: r.bytes.len(), index: r.index }
        let result = try read__SliceRead__a__decode_hex_escape(mut s)
        r.index = s.index
        match result { .Ok(v) => .Ok(v), .Err(e) => .Err(e.value) }
    }
    fn ignore_str(mut r: Input) -> std.Result<(), Error> { assert false }
    fn parse_str(mut r: Input, mut scratch: Vec<u8>) -> std.Result<Reference<str>, Error> { assert false }
    fn set_failed(mut r: Input, mut failed: bool) { assert false }
}
"""

POINTS = [0, 127, 128, 2047, 2048, 0xD800, 0xDFFF, 65535, 65536, 0x10FFFF]
ESCAPES = [b"", b"n", b"\\", b"q", b"u0041", b"u0x00", b"uD800\\uDFFF", b"uD800\\q"]
UNICODE = [
    b"0000", b"07ff", b"0800", b"FFff", b"ffff", b"abcd", b"0\n00", b"123",
    b"DC00", b"D800", b"D800!", b"D800\\", b"D800\\n", b"D800\\q",
    b"D800\\u12", b"D800\\uFFFF", b"DBFF\\uDFFF", b"D800\\uD800\\uDC00",
]
CASES = [(unicode, validate, data) for unicode, samples in ((False, ESCAPES), (True, UNICODE))
         for validate in (True, False) for data in samples]


def oracle(root):
    with (root / "src/lib.rs").open("a") as lib:
        lib.write("\n#[doc(hidden)] pub use read::probe;\n")
    with (root / "src/read.rs").open("a") as read:
        read.write(r"""
/// Run the original private functions for differential testing.
pub fn probe() {
    use std::{println, string::ToString};
    fn one(data: &[u8], unicode: bool, validate: bool) {
        let mut reader = SliceRead::new(data);
        reader.index = 1;
        let mut scratch = std::vec![42];
        let result = decode(&mut reader, unicode, validate, &mut scratch);
        let msg = result.err().map(|e| e.to_string()).unwrap_or_default();
        println!("{:?}\t{}\t{}", scratch, reader.index, msg);
    }
""")
        read.write(f"""
    for n in {POINTS} {{
        let mut scratch = std::vec![42];
        push_wtf8_codepoint(n, &mut scratch);
        println!("{{:?}}", scratch);
    }}
    assert!(std::panic::catch_unwind(|| push_wtf8_codepoint(0x110000, &mut Vec::new())).is_err());
""")
        for unicode, validate, data in CASES:
            read.write(f"    one(&{[10, *data]}, {str(unicode).lower()}, {str(validate).lower()});\n")
        read.write("}\n")
    (root / "src/main.rs").write_text("fn main() { serde_json::probe(); }\n")
    result = subprocess.run(["cargo", f"+{TOOLCHAIN}", "run", "--quiet", "--bin", "serde_json"],
                            cwd=root, text=True, capture_output=True)
    if result.returncode:
        raise AssertionError(result.stderr)
    return result.stdout.splitlines()


def check_bytes(expected):
    values = json.loads(expected)
    checks = [f"assert v.len() == {len(values)}"]
    checks.extend(f"assert v[{i}] == {byte}" for i, byte in enumerate(values))
    return "\n    ".join(checks)


@unittest.skipUnless(installed(), "requires native Blood and pinned nightly")
class SpareBytes(unittest.TestCase):
    def run_blood(self, port, source, count, trap=False):
        with tempfile.TemporaryDirectory() as db:
            (port / "bytes_test.blood").write_text(source)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(["blood", "check", "--json", "--all-errors", "--db", Path(db) / "check"],
                                   cwd=port, env=env, text=True, capture_output=True)
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(["blood", "test", "--engine", "native", "--db", Path(db) / "native"],
                                    cwd=port, env=env, text=True, capture_output=True)
            output = native.stdout + native.stderr
            if trap:
                self.assertNotEqual(native.returncode, 0, output)
                self.assertIn("blood trap: assertion_failed", output)
                self.assertIn("push_wtf8_codepoint", output)
            else:
                self.assertEqual(native.returncode, 0, output)
            self.assertIn(f"listed=0 picked={count} executed={count} passed={count-int(trap)} "
                          f"failed={int(trap)} skipped=0 refused=0", output)

    def test_append_and_rejections(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            bad = EMIT.split("pub fn called")[0]
            negative = [bad.replace("emit(", f"{name}(other: &mut Vec<u8>, ").replace(old, new)
                        for name, (old, new) in REJECT.items()]
            source = root / "source.rs"
            source.write_text("#![allow(unused)]\n" + EMIT + "".join(negative))
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.PIPE)
            report = json.loads((port / "translation.json").read_text())
            self.assertEqual({f["name"] for f in report["functions"] if f["todo"]}, set(REJECT))
            source.write_text(EMIT + """
fn main() {
    let mut outputs = [vec![]];
    let mut step = 0;
    called(&mut outputs, &mut step);
    emit(&mut outputs[0], false, 45);
    println!("{:?} {}", outputs[0], step);
}
""")
            subprocess.run(["rustc", f"+{TOOLCHAIN}", source, "-o", root / "oracle"], check=True)
            expected = subprocess.check_output([root / "oracle"], text=True)
            values, step = expected.strip().rsplit(" ", 1)
            self.run_blood(port, f"""
namespace baport
test "arguments and append with a prefix" {{
    let a: [Vec<u8>; 1] = [Vec.new()]
    let step = 0u8
    called(mut a, mut step)
    emit(mut a[0], false, 45)
    assert step == {step}
    let v = a[0].clone()
    {check_bytes(values)}
}}
""", 1)

    @unittest.skipUnless((JSON / "Cargo.toml").is_file(), "requires pinned serde_json")
    def test_escape_decoders(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            shutil.copytree(JSON / "src", root / "src")
            for name in ("Cargo.toml", "Cargo.lock", "build.rs"):
                if (JSON / name).is_file():
                    shutil.copy2(JSON / name, root / name)
            with (root / "src/read.rs").open("a") as read:
                read.write(CALLER)
            subprocess.run([*CLI, root / "Cargo.toml", port], check=True, stdout=subprocess.PIPE)
            lines = oracle(root)
            self.assertEqual(len(lines), len(POINTS) + len(CASES))
            tests = [WITNESS]
            for point, expected in zip(POINTS, lines[:len(POINTS)], strict=True):
                tests.append(f"""
test "code point {point}" {{
    let v: Vec<u8> = Vec.new()
    v.push(42)
    push_wtf8_codepoint({point}, mut v)
    {check_bytes(expected)}
}}
""")
            for i, ((unicode, validate, data), line) in enumerate(zip(CASES, lines[len(POINTS):], strict=True)):
                values, index, msg = line.split("\t")
                name = "parse_unicode_escape" if unicode else "parse_escape"
                args = f"{str(validate).lower()}, mut v"
                for path, call in (
                    ("generic", f"{name}<Input>(mut r, {args})"),
                    ("specialized", f"{name}__read__SliceRead____(mut r, {args})"),
                    ("caller", f"decode(mut r, {str(unicode).lower()}, {args})"),
                ):
                    reader = ("Input { bytes: bytes.to_vec(), index: 1 }" if path == "generic"
                              else "SliceRead { baFull_slice: bytes, baLen_slice: bytes.len(), index: 1 }")
                    tests.append(f"""
test "{path} escape {i}" {{
    let bytes: [u8] = {[10, *data]}
    let r = {reader}
    let v: Vec<u8> = Vec.new()
    v.push(42)
    let msg: str = match (try {call}) {{ .Ok(_) => "", .Err(e) => error__Error_fmt(e.value) }}
    assert msg == {json.dumps(msg)}
    assert r.index == {index}
    {check_bytes(values)}
}}
""")
            self.run_blood(port, "\n".join(tests), len(POINTS) + 3 * len(CASES))
            self.run_blood(port, """
namespace baport
test "out of range" {
    let v: Vec<u8> = Vec.new()
    push_wtf8_codepoint(1114112, mut v)
}
""", 1, trap=True)
