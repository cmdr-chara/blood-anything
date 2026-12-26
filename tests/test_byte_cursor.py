import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ByteCursorWriters(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def translate(self, source, *flags):
        path = self.root / "input.rs"
        path.write_text(source)
        port = self.root / "port"
        subprocess.run([*CLI, path, port, "--edition", "2021", *flags], check=True)
        return port, json.loads((port / "translation.json").read_text())

    def native(self, port, db_name="native.db", *, expected_trap=None):
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", self.root / ("check-" + db_name)],
            cwd=port,
            check=True,
            capture_output=True,
        )
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.root / db_name],
            cwd=port,
            env=env,
            check=False,
            capture_output=True,
            text=True,
        )
        output = result.stdout + result.stderr
        if expected_trap:
            self.assertNotEqual(result.returncode, 0, output)
            self.assertIn("blood trap: " + expected_trap, output)
            self.assertIn("executed=1 passed=0 failed=1 skipped=0 refused=0", output)
        else:
            self.assertEqual(result.returncode, 0, output)
        return output

    def test_write_read_overlap_and_copy_argument_order(self):
        source = r"""
use core::ptr;
static T: [u8; 4] = [1, 2, 3, 4];
fn bump(state: &mut u64, label: u64, value: isize) -> isize {
    *state = *state * 10 + label;
    value
}
fn bump_len(state: &mut u64, label: u64, value: usize) -> usize {
    *state = *state * 10 + label;
    value
}
pub unsafe fn ordered_write(state: &mut u64, result: *mut u8) -> u64 {
    ptr::write(result.add(bump_len(state, 1, 0)), bump_len(state, 2, 65) as u8);
    *state
}
pub unsafe fn ordered_nonoverlap(state: &mut u64, result: *mut u8) -> u64 {
    ptr::copy_nonoverlapping(
        T.as_ptr().offset(bump(state, 1, 0)),
        result.add(bump_len(state, 2, 0)),
        bump_len(state, 3, 0),
    );
    *state
}
pub unsafe fn ordered_overlap(state: &mut u64, result: *mut u8) -> u64 {
    ptr::copy(
        result.offset(bump(state, 1, 0)),
        result.offset(bump(state, 2, 0)),
        bump_len(state, 3, 0),
    );
    *state
}
pub unsafe fn overlap(result: *mut u8) {
    ptr::write(result, 65);
    ptr::write(result.add(1), 66);
    ptr::write(result.add(2), 67);
    ptr::write(result.add(3), 68);
    ptr::copy(result.add(1), result, 3);
    ptr::copy(result, result.add(1), 3);
}
pub unsafe fn write_read_roundtrip(result: *mut u8) -> u8 {
    ptr::write(result.add(1), 66);
    ptr::read(result.add(1))
}
pub unsafe fn method_roundtrip(result: *mut u8) -> u8 {
    result.add(1).write(67);
    result.add(1).read()
}
pub unsafe fn copy_disjoint(result: *mut u8) {
    ptr::write(result, 65);
    ptr::write(result.add(1), 66);
    ptr::copy_nonoverlapping(result, result.add(4), 2);
}
pub unsafe fn alias(result: *mut u8) {
    let q = result;
    ptr::write(q, 1);
}
pub unsafe fn not_last(result: *mut u8, value: u8) {
    ptr::write(result, value);
}
pub unsafe fn two(first: *mut u8, second: *mut u8) {
    ptr::write(first, 1);
    ptr::write(second, 2);
}
"""
        oracle = self.root / "oracle.rs"
        oracle.write_text(source + r"""
fn main() {
    let mut state = 0;
    let mut bytes = [0u8; 8];
    println!("write-order {}", unsafe { ordered_write(&mut state, bytes.as_mut_ptr()) });
    let mut state = 0;
    println!("copy-order {}", unsafe { ordered_nonoverlap(&mut state, bytes.as_mut_ptr()) });
    let mut state = 0;
    println!("overlap-order {}", unsafe { ordered_overlap(&mut state, bytes.as_mut_ptr()) });
    unsafe { overlap(bytes.as_mut_ptr()) };
    println!("overlap {:?}", bytes);
    println!("read {}", unsafe { write_read_roundtrip(bytes.as_mut_ptr()) });
    println!("method {}", unsafe { method_roundtrip(bytes.as_mut_ptr()) });
    let mut disjoint = [0u8; 8];
    unsafe { copy_disjoint(disjoint.as_mut_ptr()) };
    println!("disjoint {:?}", disjoint);
}
""")
        binary = self.root / "oracle"
        compile_result = subprocess.run(
            ["rustc", f"+{TOOLCHAIN}", "--edition", "2021", oracle, "-o", binary],
            capture_output=True,
            text=True,
        )
        self.assertEqual(compile_result.returncode, 0, compile_result.stderr)
        lines = subprocess.check_output([binary], text=True).splitlines()
        values = {line.split()[0]: line.split(None, 1)[1] for line in lines}
        self.assertEqual(values["write-order"], "12")
        self.assertEqual(values["copy-order"], "123")
        self.assertEqual(values["overlap-order"], "123")
        self.assertEqual(values["overlap"], "[66, 66, 67, 68, 0, 0, 0, 0]")
        self.assertEqual(values["read"], "66")
        self.assertEqual(values["method"], "67")
        self.assertEqual(values["disjoint"], "[65, 66, 0, 0, 65, 66, 0, 0]")

        port, report = self.translate(source)
        items = {item["name"]: item for item in report["functions"]}
        for name in [
            "ordered_write",
            "ordered_nonoverlap",
            "ordered_overlap",
            "overlap",
            "write_read_roundtrip",
            "method_roundtrip",
            "copy_disjoint",
        ]:
            self.assertIsNone(items[name]["todo"], name)
        self.assertEqual(items["alias"]["todo"], "raw byte cursor value")
        self.assertEqual(items["not_last"]["todo"], "unsafe or variadic function")
        self.assertEqual(items["two"]["todo"], "unsafe or variadic function")
        (port / "cursor_test.blood").write_text("""
namespace baport
test "byte cursor operations and evaluation order" {
    let state: u64 = 0
    let init: Option<u8> = Option<u8>.None
    let out: [Option<u8>; 8] = [init; 8]
    assert ordered_write(mut state, mut out, 0) == 12
    assert state == 12
    assert out[0] == Option<u8>.Some(65)

    let state2: u64 = 0
    assert ordered_nonoverlap(mut state2, mut out, 0) == 123
    assert state2 == 123
    let state3: u64 = 0
    assert ordered_overlap(mut state3, mut out, 0) == 123
    assert state3 == 123

    overlap(mut out, 0)
    assert out[0] == Option<u8>.Some(66)
    assert out[1] == Option<u8>.Some(66)
    assert out[2] == Option<u8>.Some(67)
    assert out[3] == Option<u8>.Some(68)
    assert write_read_roundtrip(mut out, 0) == 66
    assert method_roundtrip(mut out, 0) == 67
    copy_disjoint(mut out, 0)
    assert out[4] == Option<u8>.Some(65)
    assert out[5] == Option<u8>.Some(66)
}
""")
        output = self.native(port)
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

    def test_uninitialized_byte_reads_and_copy_sources_trap(self):
        source = r"""
use core::ptr;
pub unsafe fn premature_read(result: *mut u8) -> u8 {
    ptr::read(result)
}
pub unsafe fn premature_copy(result: *mut u8) {
    ptr::copy(result.add(1), result, 1);
}
pub unsafe fn copy_overlapping_misuse(result: *mut u8) {
    ptr::write(result, 65);
    ptr::copy_nonoverlapping(result, result.add(1), 2);
}
"""
        port, report = self.translate(source)
        items = {item["name"]: item for item in report["functions"]}
        self.assertIsNone(items["premature_read"]["todo"])
        self.assertIsNone(items["premature_copy"]["todo"])
        self.assertIsNone(items["copy_overlapping_misuse"]["todo"])
        (port / "read_test.blood").write_text("""
namespace baport
test "uninitialized byte read traps" {
    let init: Option<u8> = Option<u8>.None
    let out: [Option<u8>; 2] = [init; 2]
    let byte: u8 = premature_read(mut out, 0)
    assert byte == 0
}
""")
        self.native(port, "read-native.db", expected_trap="assertion_failed")
        (port / "read_test.blood").unlink()
        (port / "copy_test.blood").write_text("""
namespace baport
test "uninitialized overlapping copy source traps" {
    let init: Option<u8> = Option<u8>.None
    let out: [Option<u8>; 2] = [init; 2]
    premature_copy(mut out, 0)
}
""")
        self.native(port, "copy-native.db", expected_trap="assertion_failed")
        (port / "copy_test.blood").unlink()
        (port / "copy_bad_test.blood").write_text("""
namespace baport
test "overlapping copy_nonoverlapping traps" {
    let init: Option<u8> = Option<u8>.None
    let out: [Option<u8>; 4] = [init; 4]
    copy_overlapping_misuse(mut out, 0)
}
""")
        self.native(port, "copy-bad-native.db", expected_trap="assertion_failed")

    @unittest.skipUnless(
        Path(os.environ.get("BLOOD_ANYTHING_RYU", "/tmp/baclones/ryu/Cargo.toml")).exists(),
        "requires the pinned ryu checkout",
    )
    def test_pinned_ryu_exponent_and_mantissa_writers_differential(self):
        manifest = Path(os.environ.get("BLOOD_ANYTHING_RYU", "/tmp/baclones/ryu/Cargo.toml"))
        root = manifest.parent / "src"

        def inc(name):
            return json.dumps(str(root / name))

        oracle = self.root / "writer_oracle.rs"
        mantissas32 = [0, 1, 9, 10, 99, 100, 9999, 10000, 123456789, 4294967295]
        mantissas64 = [0, 1, 9, 10, 99, 100, 9999, 10000, 1234567890123456, 18446744073709551615]
        oracle.write_text(f"""
mod digit_table {{ include!({inc("digit_table.rs")}); }}
mod exponent {{ include!({inc("pretty/exponent.rs")}); }}
mod mantissa {{ include!({inc("pretty/mantissa.rs")}); }}
use exponent::{{write_exponent2, write_exponent3}};
use mantissa::{{write_mantissa, write_mantissa_long}};
fn printbuf(tag: &str, input: i128, n: usize, buf: &[u8]) {{
    print!("{{}} {{}} {{}}", tag, input, n);
    for byte in buf {{ print!(" {{}}", byte); }}
    println!();
}}
fn main() {{
    for k in -99..=99 {{
        let mut buf = [255u8; 4];
        let n = unsafe {{ write_exponent2(k, buf.as_mut_ptr()) }};
        printbuf("e2", k as i128, n, &buf);
    }}
    for k in -999..=999 {{
        let mut buf = [255u8; 5];
        let n = unsafe {{ write_exponent3(k, buf.as_mut_ptr()) }};
        printbuf("e3", k as i128, n, &buf);
    }}
""")
        for value in mantissas32:
            oracle.write_text(oracle.read_text() + f"""
    {{
        let mut buf = [255u8; 12];
        unsafe {{ write_mantissa({value}u32, buf.as_mut_ptr().add(10)) }};
        printbuf("m", {value}, 0, &buf);
    }}
""")
        for value in mantissas64:
            oracle.write_text(oracle.read_text() + f"""
    {{
        let mut buf = [255u8; 24];
        unsafe {{ write_mantissa_long({value}u64, buf.as_mut_ptr().add(20)) }};
        printbuf("ml", {value}, 0, &buf);
    }}
""")
        oracle.write_text(oracle.read_text() + "}\n")
        binary = self.root / "writer_oracle"
        compile_result = subprocess.run(
            ["rustc", f"+{TOOLCHAIN}", "--edition", "2021", oracle, "-o", binary],
            capture_output=True,
            text=True,
        )
        self.assertEqual(compile_result.returncode, 0, compile_result.stderr)
        rows = []
        for line in subprocess.check_output([binary], text=True).splitlines():
            fields = line.split()
            rows.append((fields[0], int(fields[1]), int(fields[2]), list(map(int, fields[3:]))))
        self.assertEqual(len(rows), 199 + 1999 + len(mantissas32) + len(mantissas64))

        port = self.root / "ryu-port"
        subprocess.run([*CLI, manifest, port], check=True)
        report = json.loads((port / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        for name in ["write_exponent2", "write_exponent3", "write_mantissa", "write_mantissa_long"]:
            self.assertIsNone(items[name]["todo"], name)
        tests = ["namespace baport"]
        batch = 100
        for start in range(0, len(rows), batch):
            tests.append(f'test "ryu byte writers {start}" {{')
            for index, (tag, value, expected_len, buf) in enumerate(rows[start:start + batch]):
                size = {"e2": 4, "e3": 5, "m": 12, "ml": 24}[tag]
                cursor = {"e2": 0, "e3": 0, "m": 10, "ml": 20}[tag]
                function = {"e2": "write_exponent2", "e3": "write_exponent3", "m": "write_mantissa", "ml": "write_mantissa_long"}[tag]
                tests.append(f"""
    let init{index}: Option<u8> = Option<u8>.None
    let out{index}: [Option<u8>; {size}] = [init{index}; {size}]
""")
                if tag.startswith("e"):
                    tests.append(f"    let n{index}: u64 = {function}({value}, mut out{index}, {cursor})\n")
                    tests.append(f"    assert n{index} == {expected_len}\n")
                else:
                    tests.append(f"    {function}({value}, mut out{index}, {cursor})\n")
                for byte_index, byte in enumerate(buf):
                    expected = "Option<u8>.None" if byte == 255 else f"Option<u8>.Some({byte})"
                    tests.append(f"    assert out{index}[{byte_index}] == {expected}\n")
            tests.append("}")
        (port / "writer_test.blood").write_text("\n".join(tests) + "\n")
        output = self.native(port, "writer-native.db")
        expected_tests = (len(rows) + batch - 1) // batch
        self.assertIn(f"executed={expected_tests} passed={expected_tests} failed=0 skipped=0 refused=0", output)

    @unittest.skipUnless(
        Path(os.environ.get("BLOOD_ANYTHING_RYU", "/tmp/baclones/ryu/Cargo.toml")).exists(),
        "requires the pinned ryu checkout",
    )
    def test_pinned_ryu_format_and_raw_wrappers_differential(self):
        manifest = Path(os.environ.get("BLOOD_ANYTHING_RYU", "/tmp/baclones/ryu/Cargo.toml"))
        crate_dir = manifest.parent
        oracle_project = self.root / "oracle-project"
        (oracle_project / "src").mkdir(parents=True)
        (oracle_project / "Cargo.toml").write_text(f"""
[package]
name = "ryu-format-oracle"
version = "0.0.0"
edition = "2021"
[dependencies]
ryu = {{ path = {json.dumps(str(crate_dir))} }}
""")
        (oracle_project / "src/main.rs").write_text(r"""
use std::mem::MaybeUninit;
fn printone64(x: f64) {
    let mut buf = [255u8; 24];
    let n = unsafe { ryu::raw::format64(x, buf.as_mut_ptr()) };
    print!("f64 {} {}", x.to_bits(), n);
    for byte in buf { print!(" {}", byte); }
    println!();
}
fn printone32(x: f32) {
    let mut buf = [255u8; 16];
    let n = unsafe { ryu::raw::format32(x, buf.as_mut_ptr()) };
    print!("f32 {} {}", x.to_bits(), n);
    for byte in buf { print!(" {}", byte); }
    println!();
}
fn main() {
    let mut seed = 0x9e3779b97f4a7c15u64;
    for _ in 0..32 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let x = f64::from_bits(seed);
        if x.is_finite() { printone64(x); }
    }
    for x in [0.0f64, -0.0, 1.0, -1.0, 1.234, 1e-6, 1e-5, 1e16, 1e17, 1e20, 1e-300, 1e300, f64::MIN_POSITIVE, f64::from_bits(1), f64::MAX] {
        printone64(x);
    }
    let mut seed32 = 0x9e3779b9u32;
    for _ in 0..32 {
        seed32 = seed32.wrapping_mul(1664525).wrapping_add(1013904223);
        let x = f32::from_bits(seed32);
        if x.is_finite() { printone32(x); }
    }
    for x in [0.0f32, -0.0, 1.0, -1.0, 1.234, 1e-6, 1e-5, 1e16, 1e17, 1e20, 1e-38, 1e38, f32::MIN_POSITIVE, f32::from_bits(1), f32::MAX] {
        printone32(x);
    }
}
""")
        compile_result = subprocess.run(
            ["cargo", f"+{TOOLCHAIN}", "run", "--release", "--offline"],
            cwd=oracle_project,
            capture_output=True,
            text=True,
        )
        self.assertEqual(compile_result.returncode, 0, compile_result.stderr)
        rows = []
        for line in compile_result.stdout.splitlines():
            fields = line.split()
            rows.append((fields[0], int(fields[1]), int(fields[2]), list(map(int, fields[3:]))))
        self.assertGreaterEqual(len(rows), 60)

        port = self.root / "ryu-format-port"
        subprocess.run([*CLI, manifest, port], check=True)
        report = json.loads((port / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        for name in ["format32", "format64", "f32_write_to_ryu_buffer", "f64_write_to_ryu_buffer"]:
            self.assertIsNone(items[name]["todo"], name)
        tests = ["namespace baport"]
        batch = 25
        for start in range(0, len(rows), batch):
            tests.append(f'test "ryu finite formatting {start}" {{')
            for index, (tag, bits, expected_len, buf) in enumerate(rows[start:start + batch]):
                size = 24 if tag == "f64" else 16
                suffix = "u64" if tag == "f64" else "u32"
                function = "format64" if tag == "f64" else "format32"
                wrapper = "f64_write_to_ryu_buffer" if tag == "f64" else "f32_write_to_ryu_buffer"
                tests.append(f"""
    let init{index}: Option<u8> = Option<u8>.None
    let out{index}: [Option<u8>; {size}] = [init{index}; {size}]
    let input{index}: {tag} = {tag}.from_bits({bits}{suffix})
    let n{index}: u64 = {function}(input{index}, mut out{index}, 0)
    assert n{index} == {expected_len}
""")
                for byte_index, byte in enumerate(buf):
                    expected = "Option<u8>.None" if byte == 255 else f"Option<u8>.Some({byte})"
                    tests.append(f"    assert out{index}[{byte_index}] == {expected}\n")
                if index % 5 == 0:
                    tests.append(f"""
    let initw{index}: Option<u8> = Option<u8>.None
    let outw{index}: [Option<u8>; {size}] = [initw{index}; {size}]
    let nw{index}: u64 = {wrapper}(input{index}, mut outw{index}, 0)
    assert nw{index} == {expected_len}
""")
                    for byte_index, byte in enumerate(buf):
                        expected = "Option<u8>.None" if byte == 255 else f"Option<u8>.Some({byte})"
                        tests.append(f"    assert outw{index}[{byte_index}] == {expected}\n")
            tests.append("}")
        (port / "format_test.blood").write_text("\n".join(tests) + "\n")
        output = self.native(port, "format-native.db")
        expected_tests = (len(rows) + batch - 1) // batch
        self.assertIn(f"executed={expected_tests} passed={expected_tests} failed=0 skipped=0 refused=0", output)


if __name__ == "__main__":
    unittest.main()
