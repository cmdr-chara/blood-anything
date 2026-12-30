"""Check live field reborrows against image's pinned GenericReader."""
import json
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

from test_image_resize_dimensions import CLI, IMAGE, TOOLCHAIN, installed

METHODS = {
    "read": (0, "0", "mut buf"),
    "read_exact": (1, "0", "mut buf"),
    "read_to_end": (2, "0", "mut buf"),
    "read_until": (3, "arg0.to_i64()", "offset.to_u8(), mut buf"),
    "read_line": (4, "0", "mut buf"),
    "read_to_string": (5, "0", "mut buf"),
    "seek": (6, "distance", "pos"),
    "seek_relative": (9, "arg0", "offset"),
    "stream_position": (10, "0", ""),
    "rewind": (11, "0", ""),
}
HOST = """
namespace baport
extern service ReaderHost {
    fn project(token: u64) -> u64 = "project_reader"
    fn invoke(token: u64, op: u8, offset: i64) -> i64 = "invoke_reader"
    fn byte_at(token: u64, index: u64) -> u64 = "read_output"
    fn check(token: u64, data: [u8]) = "check_output"
}
fn failure(status: i64) -> BaIoError {
    let kind: BaIoErrorKind = match status {
        -1 => .UnexpectedEof, -2 => .InvalidInput, -3 => .InvalidData,
        _ => { assert false; .Other }
    }
    BaIoError { kind: kind, message: "io" }
}
fn value(result: std.Result<u64, BaIoError>) -> i64 {
    match result {
        .Ok(n) => n.to_i64(),
        .Err(e) => match e.kind {
            .UnexpectedEof => -1, .InvalidInput => -2, .InvalidData => -3,
            _ => { assert false; 0 }
        }
    }
}
fn unit(move result: std.Result<(), BaIoError>) -> i64 {
    match move result { .Ok(_) => 0, .Err(e) => value(.Err(move e)) }
}
"""
SEEK = """
let (kind, distance) = match arg0 {
    .Start(n) => (6u8, n.to_i64()), .Current(n) => (7u8, n), .End(n) => (8u8, n)
}
"""
POSITION = """
let pos: Ext_std__io__SeekFrom = match op {
    6 => .Start { field0: offset.to_u64() },
    7 => .Current { field0: offset },
    _ => .End { field0: offset }
}
"""


def bridge(code):
    pieces = [HOST]
    layers = {}
    arms = []
    for name, (op, offset, args) in METHODS.items():
        fn = "hooks__GenericReader_____" + name
        signature = re.search(rf"pub fn {fn}\(mut this: (\w+).*?needs \{{ (.*?) \}}", code)
        holder, needs = signature.groups()
        project, dispatch = sorted(needs.split(", "), key=lambda x: "Method" in x)
        decl = re.search(rf"pub service {dispatch} \{{\n    // Invoke .*::{name} .*\n    (fn invoke\(move loan: (\w+).*?);", code)
        method, loan = decl.groups()
        if project not in layers:
            layers[project] = f"Borrow{op}"
            pieces.append(f"""
layer Borrow{op}: {project} needs {{ ReaderHost }} {{
    fn borrow(token: u64) -> {loan} {{
        {loan} {{ ticket: ReaderHost.project(token) }}
    }}
}}""")
        layers[dispatch] = f"Call{op}"
        unit = op in (1, 9, 11)
        pieces.append(f"""
layer Call{op}: {dispatch} needs {{ ReaderHost }} {{
    {method} {{
        let {loan} {{ ticket: token }} = move loan
        {SEEK if op == 6 else ""}
        let status = ReaderHost.invoke(token, {"kind" if op == 6 else op}, {offset})""")
        setup = POSITION if op == 6 else ""
        check = ""
        if op <= 5:
            arg = "arg1" if op == 3 else "arg0"
            pieces.append(f'        assert {arg}.len() == 3')
            if op <= 1:
                setup = "let bytes: Vec<u8> = [42u8, 42u8, 42u8]\nlet buf = bytes.slice_mut(0, 3)"
                pieces.append("        for i in 0u64..3u64 { arg0[i] = ReaderHost.byte_at(token, i).to_u8() }")
            else:
                setup = 'let buf: Vec<u8> = [42u8, 42u8, 42u8]' if op < 4 else 'let buf: str = "***".clone()'
                pieces.append("""
        let extra: Vec<u8> = []
        loop {
            let b = ReaderHost.byte_at(token, 3 + extra.len())
            if b == 256 { break }
            extra.push(b.to_u8())
        }""")
                if op < 4:
                    pieces.append(f"        for i in 0u64..extra.len() {{ {arg}.push(extra[i]) }}")
                else:
                    pieces.append("        arg0.push(std.text.from_utf8_lossy(extra[..]))")
            check = "ReaderHost.check(token, buf)" if op < 2 else "ReaderHost.check(token, buf[..])" if op < 4 else "ReaderHost.check(token, buf)"
        pieces.append(f"""
        if status < 0 {{ .Err(failure(status)) }} else {{ .Ok({"()" if unit else "status.to_u64()"}) }}
    }}
}}""")
        pattern = "6 | 7 | 8" if op == 6 else str(op)
        call = f"{fn}(mut reader{', ' + args if args else ''})"
        arms.append(f"""{pattern} => {{
            {setup}
            let status = {"unit" if unit else "value"}({call})
            {check}
            status
        }}""")
    pieces.append(f"""
@export("run_reader")
pub fn run_reader(token: u64, op: u8, offset: i64) -> i64 {{
    provide {{ ReaderHost }} {{
        provide {{ {", ".join(layers.values())} }} {{
            let reader = {holder} {{ token: token }}
            match op {{ {", ".join(arms)}, _ => {{ assert false; 0 }} }}
        }}
    }}
}}
""")
    return "\n".join(pieces)


def run(root, port):
    code = (port / "port.blood").read_text()
    (port / "reader.blood").write_text(bridge(code))
    package = port / "package.blood"
    symbols = ["run_reader", "project_reader", "invoke_reader", "read_output", "check_output"]
    package.write_text(package.read_text().replace("symbols: [", "symbols: [" + json.dumps(symbols)[1:-1] + ", "))
    subprocess.run(["blood", "build", "baport", "--db", root / "ffi.db", "--release",
                    "--emit", "staticlib", "-o", root / "libreader.a"], cwd=port, check=True)
    hooks = (IMAGE / "src/hooks.rs").read_text()
    source = "use std::io::{BufRead, BufReader, Read, Seek};\n"
    source += hooks[hooks.index("trait ReadSeek"):hooks.index("/// Stores ascii")]
    source += hooks[hooks.index("pub struct GenericReader"):hooks.index("/// A function to produce")]
    host = root / "host.rs"
    host.write_text(source + Path(__file__).with_name("image_reader_host.rs").read_text())
    exe = root / "host"
    subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", host,
                    "-L", root, "-o", exe], check=True)
    subprocess.run([exe], check=True)


@unittest.skipUnless(installed(), "requires pinned image and Blood")
class Reader(unittest.TestCase):
    def test_reader(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            port = root / "port"
            subprocess.run([*CLI, IMAGE / "Cargo.toml", port], check=True, stdout=subprocess.DEVNULL)
            run(root, port)

    def test_exclusive_buffer_must_reach_the_resolved_method(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "input.rs"
            source.write_text("""
use std::io::{Read, BufReader, Result};
pub struct State(BufReader<Box<dyn Read>>);
pub fn relay(p: &mut State, out: &mut [u8]) -> Result<usize> { p.0.read(out) }
pub fn effect(p: &mut State, out: &mut [u8]) -> Result<usize> {
    out[0] = 0;
    p.0.read(out)
}
pub fn replaced(p: &mut State, out: &mut [u8]) -> Result<usize> { p.0.read(&mut out[1..]) }
pub fn altered(p: &mut State, out: &mut [u8]) -> Result<usize> { p.0.read(out).map(|n| n+1) }
pub fn unused(p: &mut State, out: &mut [u8], _: &mut [u8]) -> Result<usize> { p.0.read(out) }
pub fn write_back(p: &mut State, out: &mut [u8]) -> Result<usize> {
    let result = p.0.read(out);
    out.reverse();
    result
}
pub struct Proxy(BufReader<Box<dyn Read>>);
impl std::ops::Deref for Proxy {
    type Target = BufReader<Box<dyn Read>>;
    fn deref(&self) -> &Self::Target { &self.0 }
}
impl std::ops::DerefMut for Proxy {
    fn deref_mut(&mut self) -> &mut Self::Target { panic!() }
}
pub struct Nested(Proxy);
pub fn indirect(p: &mut Nested, out: &mut [u8]) -> Result<usize> { p.0.read(out) }
""")
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            todos = {f["name"]: f["todo"] for f in report["functions"]}
            self.assertIsNone(todos["relay"])
            for name in ("effect", "replaced", "altered", "unused", "write_back", "indirect"):
                self.assertTrue(todos[name], name)
            subprocess.run(["blood", "check", "--db", root / "check.db"], cwd=port, check=True)
