import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "/tmp/ba-clones/Rust"))

EXTRA = r'''
pub fn print_edges() {
    println!("{}|{}|{}|{}", 1.0f64, -0.0f64, f64::INFINITY, f64::NAN);
}
pub fn call_simple() -> (f64, f64) {
    simple_interest(385.65, 0.03, 5.0)
}
'''

ORACLE_MAIN = r'''
fn main() {
    let simple = simple_interest(385.65, 0.03, 5.0);
    eprintln!("simple {:x} {:x}", simple.0.to_bits(), simple.1.to_bits());
    let continuous = compound_interest(385.65, 0.03, 5.0, None);
    eprintln!("continuous {:x}", continuous.to_bits());
    let periodic = compound_interest(385.65, 0.03, 5.0, Some(5.0));
    eprintln!("periodic {:x}", periodic.to_bits());
    let zero = compound_interest(385.65, 0.03, 5.0, Some(0.0));
    eprintln!("zero {}", zero.is_nan());
    let negative = compound_interest(385.65, 0.03, 5.0, Some(-5.0));
    eprintln!("negative {}", negative.is_nan());
    let caller = call_simple();
    eprintln!("caller {:x} {:x}", caller.0.to_bits(), caller.1.to_bits());
    print_edges();
}
'''


def capture_stdout(expected):
    text = json.dumps(expected, ensure_ascii=False)
    return f'''
service InspectStdout {{ fn verify(); }}
layer RecordStdout: BaStdout, InspectStdout {{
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


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class FloatPrintDisplay(unittest.TestCase):
    def test_real_interest_prints_float_display_exactly(self):
        real = CHECKOUT / "src/math/interest.rs"
        if not real.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rust_source = real.read_text()
            oracle = root / "oracle.rs"
            oracle.write_text(rust_source + EXTRA + ORACLE_MAIN)
            binary = root / "oracle-bin"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            ran = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)
            rows = {}
            for line in ran.stderr.splitlines():
                parts = line.split()
                rows[parts[0]] = parts[1:]

            source = root / "interest.rs"
            source.write_text(rust_source + EXTRA)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["simple_interest", "compound_interest", "print_edges", "call_simple"]:
                self.assertIsNone(items[name]["todo"], items[name])

            simple_a, simple_b = (int(x, 16) for x in rows["simple"])
            continuous = int(rows["continuous"][0], 16)
            periodic = int(rows["periodic"][0], 16)
            caller_a, caller_b = (int(x, 16) for x in rows["caller"])
            test = port / "float_print_test.blood"
            test.write_text("namespace baport\n" + capture_stdout(ran.stdout) + f'''
test "real float display printing" {{
    provide {{ RecordStdout }} {{
        let simple = simple_interest(385.65f64, 0.03f64, 5.0f64)
        assert simple.0.to_bits() == {simple_a}u64
        assert simple.1.to_bits() == {simple_b}u64
        assert compound_interest(385.65f64, 0.03f64, 5.0f64, Option<f64>.None).to_bits() == {continuous}u64
        assert compound_interest(385.65f64, 0.03f64, 5.0f64, Option<f64>.Some(5.0f64)).to_bits() == {periodic}u64
        assert compound_interest(385.65f64, 0.03f64, 5.0f64, Option<f64>.Some(0.0f64)).is_nan() == {rows["zero"][0]}
        assert compound_interest(385.65f64, 0.03f64, 5.0f64, Option<f64>.Some(-5.0f64)).is_nan() == {rows["negative"][0]}
        let caller = call_simple()
        assert caller.0.to_bits() == {caller_a}u64
        assert caller.1.to_bits() == {caller_b}u64
        print_edges()
        InspectStdout.verify()
    }}
}}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check.db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
            native = subprocess.run(
                ["blood", "--db", str(root / "native.db"), "test", "--engine", "native", test.name],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            output = native.stdout + native.stderr
            self.assertIn("executed=1 passed=1 failed=0", output)
            self.assertIn("refused=0", output)


if __name__ == "__main__":
    unittest.main()
