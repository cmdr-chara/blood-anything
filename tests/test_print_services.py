"""Compare print macro output byte-for-byte on separate services."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = r'''
fn tick(n: &mut i32) -> i32 { *n += 1; *n }
pub fn emit<T: Copy>(_marker: T, text: &str) -> i32 {
    let mut n = 0;
    print!("{1}/{0}/{1} ", tick(&mut n), tick(&mut n));
    println!("{}={}", text, -7);
    eprint!("error: ");
    eprintln!("{text} {}", n);
    n
}
pub fn run() -> i32 { emit(3u8, "café 水") }
pub fn floats(a: f32, b: f64) {
    println!("f32 {a} {a:?} {a:e}");
    eprintln!("f64 {b} {b:?} {b:E}");
}
pub fn output() { println!("done"); }
pub fn error() { eprintln!("oops"); }
pub fn main() { output(); }
pub fn entry() { main(); }
struct Loud;
impl std::fmt::Display for Loud {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        print!("inner");
        f.write_str("outer")
    }
}
pub fn nested() { println!("prefix {Loud}"); }
pub fn indirect(args: std::fmt::Arguments<'_>) { print!("{args}"); }
'''

ORACLE = '''
use translated::{entry, error, floats, run};
fn main() {
    entry();
    error();
    floats(-0.0, 512697.125);
    floats(f32::from_bits(1), f64::INFINITY);
    floats(2097152.25, f64::NAN);
    for _ in 0..3 { assert_eq!(run(), 2); }
}
'''


def capture(stream, expected):
    text = json.dumps(expected.decode("utf-8"), ensure_ascii=False)
    return f'''
service Inspect{stream} {{ fn verify(); }}
layer Record{stream}: Ba{stream}, Inspect{stream} {{
    let state: std.sync.Mutex<Vec<str>> = std.sync.Mutex.new<Vec<str>>([])
    fn write(text: str) {{ state.with(|mut parts| parts.push(text.clone())) }}
    fn verify() {{
        state.with(|mut parts| {{
            let buf = "".clone()
            for i in 0u64..parts.len() {{ buf.push(parts[i]) }}
            assert buf == {text}
        }})
    }}
}}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class PrintServices(unittest.TestCase):
    def test_real_interest_values_and_stdout(self):
        checkout = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "/tmp/ba-clones/Rust"))
        source = checkout / "src/math/interest.rs"
        if not source.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port = root / "port"
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            for fn in report["functions"]:
                self.assertFalse(fn["todo"])
                self.assertEqual(fn["needs"], ["BaStdout"])

            oracle = root / "oracle.rs"
            oracle.write_text(source.read_text() + """
fn main() {
    let (interest, value) = simple_interest(385.65, 0.03, 5.0);
    eprintln!("{} {}", interest.to_bits(), value.to_bits());
    for period in [None, Some(2.0), Some(0.0)] {
        let result = compound_interest(100.0, 0.125, 2.0, period);
        eprintln!("{}", result.to_bits());
    }
}
""")
            exe = root / "oracle"
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle,
                            "-o", exe], check=True)
            expected = subprocess.run([exe], capture_output=True, check=True)
            interest, value, continuous, periodic, invalid = map(int, expected.stderr.split())
            layers = capture("Stdout", expected.stdout)
            (port / "interest_test.blood").write_text(f"""namespace baport
{layers}
test "interest values and formatted output" {{
    provide {{ RecordStdout }} {{
        let pair = simple_interest(385.65f64, 0.03f64, 5.0f64)
        assert pair.0.to_bits() == {interest}u64
        assert pair.1.to_bits() == {value}u64
        assert compound_interest(100.0f64, 0.125f64, 2.0f64, .None).to_bits() == {continuous}u64
        assert compound_interest(100.0f64, 0.125f64, 2.0f64, .Some(2.0f64)).to_bits() == {periodic}u64
        assert compound_interest(100.0f64, 0.125f64, 2.0f64, .Some(0.0f64)).to_bits() == {invalid}u64
        InspectStdout.verify()
    }}
}}
""")
            self.check_and_run(root, port)

    def test_output_streams_and_argument_order(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "input.rs"
            port = root / "port"
            source.write_text(SOURCE)
            subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
            report = json.loads((port / "translation.json").read_text())
            items = {f["name"]: f for f in report["functions"] + report["instances"]}
            for name in ["emit", "emit__u8", "run", "floats"]:
                self.assertCountEqual(items[name]["needs"], ["BaStderr", "BaStdout"])
            self.assertEqual(items["output"]["needs"], ["BaStdout"])
            self.assertEqual(items["error"]["needs"], ["BaStderr"])
            for name in ["indirect", "nested"]:
                self.assertTrue(items[name]["todo"])

            oracle = root / "oracle.rs"
            oracle.write_text("mod translated {\n" + SOURCE + "}\n" + ORACLE)
            exe = root / "oracle"
            subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle,
                            "-o", exe], check=True)
            expected = subprocess.run([exe], capture_output=True, check=True)
            layers = capture("Stdout", expected.stdout) + capture("Stderr", expected.stderr)
            (port / "streams_test.blood").write_text("namespace baport\n" + layers + '''
test "output with repeated and reordered arguments" {
    provide { RecordStdout, RecordStderr } {
        entry()
        error()
        floats(-0.0f32, 512697.125f64)
        floats(f32.from_bits(1u32), f64.from_bits(9218868437227405312u64))
        floats(2097152.25f32, f64.from_bits(9221120237041090560u64))
        assert emit<u8>(3u8, "café 水") == 2
        assert emit__u8(3u8, "café 水") == 2
        assert run() == 2
        InspectStdout.verify()
        InspectStderr.verify()
    }
}
''')
            self.check_and_run(root, port)

    def check_and_run(self, root, port):
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.check_output(
            ["blood", "check", "--json", "--all-errors", "--db", root / "check"],
            cwd=port, env=env, text=True)
        report = json.loads(check)
        self.assertTrue(report["ok"])
        self.assertEqual(report["diagnostics"], [])
        out = subprocess.check_output(["blood", "test", "--engine", "native", "--db",
                                       root / "native"], cwd=port, env=env, text=True)
        self.assertIn("picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", out)
