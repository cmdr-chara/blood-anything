"""Run the translated command line, including file errors and both streams."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_branch_insert import native
from test_huffman_compression import SOURCE, vector
from test_typed import CLI, TOOLCHAIN, installed


def compile_rust(root, source):
    exe = root / "oracle"
    subprocess.run(
        ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", "-Awarnings", "-", "-o", exe],
        input=source, text=True, check=True,
    )
    return exe


def translate(root, source):
    rust = root / "input.rs"
    rust.write_text(source)
    port = root / "port"
    subprocess.run([*CLI, "--edition", "2021", rust, port], check=True, stdout=subprocess.DEVNULL)
    report = json.loads((port / "translation.json").read_text())
    return port, {item["rust"]: item for item in report["functions"]}


# The producer inserts codes by a depth-first traversal, left before
# right. Prefix-free code strings in lexical order recover those slots.
TRACE = """
    let mut dense: Vec<_> = codes.iter().collect();
    dense.sort_by_key(|(_, v)| *v);
    eprintln!("{:?}", codes.keys().map(|k| *k as u32).collect::<Vec<_>>());
    eprintln!("{:?}", codes.iter().map(|(k, _)| dense.iter().position(|(key, _)| *key == k).unwrap()).collect::<Vec<_>>());
"""


def run(exe, args):
    return subprocess.run(["huffman", *args], executable=exe, capture_output=True, cwd=exe.parent)


def host(files, visits, error):
    reads, orders, slots = [], [], []
    for path, data in files.items():
        name = json.dumps(path, ensure_ascii=False)
        text = json.dumps(data, ensure_ascii=False)
        reads.append(f"if file == {name} {{ return .Ok({text}) }}")
        if data:
            frequencies, codes, indices = visits[path]
            orders.append(f"""
        if file == {name} {{
            assert members.len() == {len(codes)}u64
            return if parameter == 0 {{ {vector(frequencies)} }} else {{ {vector(codes)} }}
        }}""")
            slots.append(f"if file == {name} {{ assert size == {len(codes)}u64; return {indices} }}")
    return f"""
namespace baport

layer Read: BaFileRead {{
    fn read(path: [u8]) -> std.Result<Vec<u8>, BaIoError> {{ assert false }}
    fn read_to_string(path: [u8]) -> std.Result<str, BaIoError> {{
        let file = match (try path.to_str()) {{ .Ok(t) => t, .Err(_) => {{ assert false }} }}
        {chr(10).join(reads)}
        assert file == "missing"
        .Err(BaIoError {{ kind: .NotFound, message: {json.dumps(error)} }})
    }}
}}

layer Stdout: BaStdout needs {{ std.sys.Stdio }} {{
    fn write(text: str) {{
        let ok = try {{ std.sys.Stdio.write_out(text)?; true }} catch {{ std.sys.IoError {{ .. }} => false }}
        assert ok
    }}
}}

layer Stderr: BaStderr needs {{ std.sys.Stdio }} {{
    fn write(text: str) {{
        let ok = try {{ std.sys.Stdio.write_err_bytes(text)?; true }} catch {{ std.sys.IoError {{ .. }} => false }}
        assert ok
    }}
}}

service Stage {{ fn visit(at: u64); fn count() -> u64; }}
layer Trace: Stage {{
    let next: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn visit(at: u64) {{ assert next.fetch_add(1u64, std.sync.Ordering.AcqRel) == at }}
    fn count() -> u64 {{ next.load(std.sync.Ordering.Acquire) }}
}}

layer Order: BaMapOrder_u32 needs {{ Stage, std.sys.Env }} {{
    fn snapshot(parameter: u64, members: [u32]) -> Vec<u32> {{
        assert parameter <= 1
        Stage.visit(parameter * 2)
        let file = std.sys.Env.arg(0) ?? ""
        {chr(10).join(orders)}
        assert false
    }}
}}

layer Visit: BaHashVisit needs {{ Stage, std.sys.Env }} {{
    fn snapshot(size: u64) -> Vec<u64> {{
        Stage.visit(1)
        let file = std.sys.Env.arg(0) ?? ""
        let invalid = std.sys.Env.arg(1) ?? ""
        if invalid == "duplicate" {{ return [0, 0] }}
        if invalid == "short" {{ return [0] }}
        if invalid == "range" {{ return [0, 2] }}
        {chr(10).join(slots)}
        assert false
    }}
}}

pub fn main() needs {{ std.sys.Env, std.sys.Process, std.sys.Stdio }} {{
    provide {{ Trace }} {{
        provide {{ Read, Stdout, Stderr, Order, Visit }} {{ rust_main() }}
        let file = std.sys.Env.arg(0) ?? ""
        assert Stage.count() == (if file == "empty" {{ 0u64 }} else {{ 3u64 }})
    }}
}}
"""


@unittest.skipUnless(installed() and SOURCE.is_file() and os.name == "posix",
                     "requires Blood and pinned TheAlgorithms on Unix")
class HuffmanCommand(unittest.TestCase):
    def test_command(self):
        source = SOURCE.read_text()
        # Instrument the oracle alone, leaving both algorithms and output intact.
        oracle = source.replace("let tree = build_huffman_tree", """
    eprintln!("{:?}", frequencies.keys().map(|k| *k as u32).collect::<Vec<_>>());
    let tree = build_huffman_tree""").replace("let mut sorted_codes:", TRACE + "let mut sorted_codes:")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port, items = translate(root, source)
            services = {"BaFileRead", "BaStdout", "BaMapOrder_u32", "BaHashVisit"}
            for symbol in ("demonstrate_huffman_from_file", "main"):
                self.assertIsNone(items[symbol]["todo"], items[symbol])
                if symbol == "main":
                    services |= {"BaStderr", "std.sys.Env", "std.sys.Process"}
                self.assertEqual(set(items[symbol]["needs"]), services)
            rust = compile_rust(root, oracle)
            files = {"empty": "", "two": "ab", "猫": "Hi 🌍\t\n\r\u00a0\u2003",
                     "limit": "a" * 500, "long": "ab" * 251}
            visits, expected = {}, {}
            for name in [None, "missing", *files]:
                if name in files:
                    (root / name).write_text(files[name])
                args = (name,) if name else ()
                result = run(rust, args)
                if files.get(name):
                    visits[name] = list(map(json.loads, result.stderr.splitlines()))
                    result.stderr = b""
                if name == "missing":
                    error = result.stderr.decode().rstrip().split("': ", 1)[1]
                expected[args] = result.returncode, result.stdout, result.stderr
            (port / "cli.blood").write_text(host(files, visits, error))
            blood = root / "translated"
            subprocess.run(["blood", "check", "--db", root / "check"], cwd=port, check=True)
            subprocess.run(["blood", "build", "baport.main", "--db", root / "build", "-o", blood],
                           cwd=port, check=True)
            for args, answer in expected.items():
                with self.subTest(args=args):
                    result = run(blood, args)
                    self.assertEqual((result.returncode, result.stdout, result.stderr), answer)
            for invalid in ("duplicate", "short", "range"):
                result = run(blood, ("two", invalid))
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(b"blood trap:", result.stderr)


SCALARS = r"""
use std::collections::HashMap;
pub fn fixed(x: f64) -> String { format!("{x:.0}/{x:.2}/{x:.12}") }
pub fn dynamic(x: f64, n: usize) -> String { format!("{x:.n$}") }
pub fn padded(x: f64) -> String { format!("{x:6.2}") }
pub fn custom(x: &str) -> String { format!("{x:.2}") }
pub fn noisy(mut rows: Vec<(&char, &String)>) {
    rows.sort_by_key(|(ch, _)| { println!("key"); *ch });
}
pub fn escape(c: char) -> String { format!("<{}>", c.escape_default()) }
pub fn order(input: HashMap<char, String>) -> String {
    let owned = input;
    let rows: Vec<_> = owned.iter().collect();
    let mut s = String::new();
    for (ch, code) in rows {
        s.push(*ch);
        s.push_str(code);
    }
    s
}
pub fn borrowed(input: &HashMap<char, String>) -> usize {
    let rows: Vec<_> = input.iter().collect();
    rows.len()
}
pub fn mutable(input: &mut HashMap<char, String>) -> usize {
    let rows: Vec<_> = input.iter().collect();
    rows.len()
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ScalarDisplay(unittest.TestCase):
    def test_rounding_escape_and_order(self):
        driver = r"""
fn main() {
    for x in [0.0, -0.0, 0.125, -0.375, 0.5, 1.5, 2.5, 2.675, 9.9999,
              f64::MAX, f64::from_bits(1), f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        println!("{} {:?}", x.to_bits(), fixed(x));
    }
    for ch in ['\0', '\n', '\r', '\t', '\'', '"', '\\', ' ', '~', '\u{7f}', 'ß', '猫', '🌍'] {
        println!("{} {:?}", ch as u32, escape(ch));
    }
    let input = HashMap::from([('a', "123".into()), ('b', "ß".into())]);
    println!("{:?}", input.keys().map(|k| *k as u32).collect::<Vec<_>>());
    println!("{:?}", order(input));
}
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port, items = translate(root, SCALARS)
            for name in ("dynamic", "padded", "custom", "borrowed", "mutable", "noisy"):
                self.assertIsNotNone(items[name]["todo"], name)
            for name in ("fixed", "escape", "order"):
                self.assertIsNone(items[name]["todo"], items[name])
            exe = compile_rust(root, SCALARS + driver)
            rows = subprocess.check_output([exe], text=True).splitlines()
            checks = []
            for row in rows[:-2]:
                value, expected = row.split(" ", 1)
                call = f"escape({value}u32)" if expected.startswith('"<') else f"fixed(f64.from_bits({value}u64))"
                checks.append(f"assert {call} == {expected}")
            # Reverse insertion relative to the real Rust traversal so an
            # accidental use of the Blood map order always fails.
            first, last = json.loads(rows[-2])
            text = {97: "123", 98: "ß"}
            native(root, port, [f"""
layer Reverse: BaHashVisit {{
    fn snapshot(size: u64) -> Vec<u64> {{ assert size == 2; [1, 0] }}
}}
test "fixed precision, character escapes and observable order" {{
    {chr(10).join(checks)}
    let table = Map.new<u32, str>()
    table.insert({last}u32, "{text[last]}")
    table.insert({first}u32, "{text[first]}")
    provide {{ Reverse }} {{ assert order(move table) == {rows[-1]} }}
}}
"""])
