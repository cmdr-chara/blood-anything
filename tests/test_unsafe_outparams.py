import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class UnsafeOutparams(unittest.TestCase):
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
            cwd=port, check=True, capture_output=True,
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

    def test_write_only_private_outparams_are_differential(self):
        source = """
use std::mem::MaybeUninit;
fn bump(state: &mut u64, amount: u64) -> u64 {
    *state += amount;
    *state
}
unsafe fn write_pair(x: *mut u64, y: *mut u64, state: &mut u64, base: u64) -> u64 {
    unsafe { core::ptr::write(x, bump(state, base + 1)) };
    unsafe { core::ptr::write(y, bump(state, base + 2)) };
    bump(state, base + 3)
}
pub fn caller() -> (u64, u64, u64, u64) {
    let mut x = MaybeUninit::<u64>::uninit();
    let mut y = MaybeUninit::<u64>::uninit();
    let mut state = 7;
    let center = unsafe { write_pair(x.as_mut_ptr(), y.as_mut_ptr(), &mut state, 5) };
    unsafe { (x.assume_init(), y.assume_init(), center, state) }
}
"""
        oracle = self.root / "oracle.rs"
        oracle.write_text(source + """
fn main() {
    let (x, y, center, state) = caller();
    println!("{x} {y} {center} {state}");
}
""")
        binary = self.root / "oracle"
        subprocess.run(
            ["rustc", f"+{TOOLCHAIN}", "--edition", "2021", oracle, "-o", binary],
            check=True,
            capture_output=True,
        )
        values = subprocess.check_output([binary], text=True).split()
        self.assertEqual(len(values), 4)
        port, report = self.translate(source)
        items = {item["name"]: item for item in report["functions"]}
        self.assertIsNone(items["write_pair"]["todo"])
        self.assertIsNone(items["caller"]["todo"])
        x, y, center, state = values
        (port / "outparams_test.blood").write_text(f"""
namespace baport
test "raw outparams write back in argument order" {{
    let x: u64 = 0
    let y: u64 = 0
    let state: u64 = 7
    let center = write_pair(mut x, mut y, mut state, 5)
    assert x == {x}
    assert y == {y}
    assert center == {center}
    assert state == {state}
    assert caller() == ({x}, {y}, {center}, {state})
}}
""")
        output = self.native(port)
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

    def test_unproven_raw_pointer_uses_and_callsites_stay_blocked(self):
        _, report = self.translate("""
use std::mem::MaybeUninit;

unsafe fn alias_target(x: *mut u64, y: *mut u64) {
    unsafe { core::ptr::write(x, 1) };
    unsafe { core::ptr::write(y, 2) };
}
pub fn alias_call() {
    let mut x = MaybeUninit::<u64>::uninit();
    unsafe { alias_target(x.as_mut_ptr(), x.as_mut_ptr()) };
}

unsafe fn indirect_target(x: *mut u64, y: *mut u64) {
    unsafe { core::ptr::write(x, 1) };
    unsafe { core::ptr::write(y, 2) };
}
pub fn indirect_call() {
    let mut x = MaybeUninit::<u64>::uninit();
    let mut y = MaybeUninit::<u64>::uninit();
    let px = x.as_mut_ptr();
    unsafe { indirect_target(px, y.as_mut_ptr()) };
}

pub unsafe fn exported_target(x: *mut u64) {
    unsafe { core::ptr::write(x, 1) };
}

#[unsafe(no_mangle)]
unsafe fn unmangled_target(x: *mut u64) {
    unsafe { core::ptr::write(x, 1) };
}

unsafe fn escaped_target(x: *mut u64) {
    unsafe { core::ptr::write(x, 1) };
}
static CALLBACK: unsafe fn(*mut u64) = escaped_target;

unsafe fn repeated_target(x: *mut u64) {
    unsafe { core::ptr::write(x, 1) };
    unsafe { core::ptr::write(x, 2) };
}

unsafe fn conditional_target(x: *mut u64, opt: Option<u64>) {
    let Some(value) = opt else { return };
    unsafe { core::ptr::write(x, value) };
}

unsafe fn fake_target(x: *mut u64) {
    mod core {
        pub mod ptr { pub fn write(_: *mut u64, _: u64) {} }
    }
    core::ptr::write(x, 1);
}

unsafe fn read_target(x: *mut u64, y: *mut u64) -> u64 {
    let old = unsafe { core::ptr::read(x) };
    unsafe { core::ptr::write(y, old) };
    old
}

unsafe fn early_return_target(x: *mut u64, fail: bool) -> u64 {
    if fail { return 9; }
    unsafe { core::ptr::write(x, 1) };
    1
}
pub fn valid_caller() {
    let mut x = MaybeUninit::new(0);
    let mut y = MaybeUninit::uninit();
    unsafe {
        exported_target(x.as_mut_ptr());
        unmangled_target(x.as_mut_ptr());
        escaped_target(x.as_mut_ptr());
        repeated_target(x.as_mut_ptr());
        conditional_target(x.as_mut_ptr(), None);
        fake_target(x.as_mut_ptr());
        read_target(x.as_mut_ptr(), y.as_mut_ptr());
        early_return_target(x.as_mut_ptr(), false);
    }
}
""")
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        for name in [
            "alias_target",
            "indirect_target",
            "exported_target",
            "unmangled_target",
            "escaped_target",
            "repeated_target",
            "conditional_target",
            "read_target",
            "early_return_target",
        ]:
            self.assertEqual(todos[name], "unsafe or variadic function", name)
        self.assertEqual(todos["fake_target"], "unsupported type *mut u64")

    def test_maybeuninit_stays_option_and_premature_read_traps(self):
        port, report = self.translate("""
use std::mem::MaybeUninit;
pub struct Holder { cell: MaybeUninit<u64> }
pub fn roundtrip(input: MaybeUninit<u64>) -> MaybeUninit<u64> { input }
pub fn premature() -> u64 {
    let mut x = MaybeUninit::<u64>::uninit();
    unsafe { x.assume_init() }
}
""")
        items = {item["name"]: item for item in report["functions"]}
        self.assertIsNone(items["roundtrip"]["todo"])
        self.assertIsNone(items["premature"]["todo"])
        text = (port / "port.blood").read_text()
        self.assertIn("pub struct Holder { cell: Option<u64> }", text)
        self.assertIn("pub fn roundtrip(input: Option<u64>) -> Option<u64>", text)
        self.assertIn("let x: Option<u64> = Option<u64>.None", text)
        self.assertIn(".None => { assert false }", text)
        self.assertNotIn("let x: u64 = 0", text)
        # Run only the Blood guard. Executing this read in Rust would be UB.
        (port / "premature_test.blood").write_text("""
namespace baport
test "guard an uninitialized read" {
    let value = premature()
}
""")
        self.native(port, expected_trap="assertion_failed")

    def test_destination_reads_are_checked_and_stored_pointers_stay_blocked(self):
        source = """
use std::mem::MaybeUninit;
unsafe fn write_read(x: *mut u64, value: u64) {
    unsafe { core::ptr::write(x, value) };
}
pub fn read_destination() {
    let mut x = MaybeUninit::<u64>::uninit();
    unsafe { write_read(x.as_mut_ptr(), x.assume_init()) };
}
pub fn unrelated_closure() {
    let mut x = MaybeUninit::<u64>::uninit();
    let other = 2;
    unsafe { write_read(x.as_mut_ptr(), (|| other + 1)()) };
}
pub fn initialized_read() -> u64 {
    let mut x = MaybeUninit::<u64>::uninit();
    unsafe { write_read(x.as_mut_ptr(), 1) };
    unsafe { write_read(x.as_mut_ptr(), x.assume_init() + 1) };
    unsafe { x.assume_init() }
}
unsafe fn write_stored(x: *mut u64, value: u64) {
    unsafe { core::ptr::write(x, value) };
}
fn read_raw(x: *mut u64) -> u64 { unsafe { *x } }
pub fn stored_pointer() -> u64 {
    let mut x = MaybeUninit::<u64>::uninit();
    unsafe { write_stored(x.as_mut_ptr(), 1) };
    let px = x.as_mut_ptr();
    unsafe { write_stored(x.as_mut_ptr(), read_raw(px)) };
    unsafe { x.assume_init() }
}
unsafe fn write_closure(x: *mut u64, value: u64) {
    unsafe { core::ptr::write(x, value) };
}
pub fn closure_capture() {
    let mut x = MaybeUninit::<u64>::uninit();
    unsafe { write_closure(x.as_mut_ptr(), (|| unsafe { x.assume_init() })()) };
}
unsafe fn write_captured(x: *mut u64) {
    unsafe { core::ptr::write(x, 1) };
}
pub fn call_in_closure() {
    let mut x = MaybeUninit::<u64>::uninit();
    let mut apply = || unsafe { write_captured(x.as_mut_ptr()) };
    apply();
}
unsafe fn write_byte(x: *mut u8) {
    unsafe { core::ptr::write(x, 1) };
}
pub fn byte_caller() -> u8 {
    let mut x = MaybeUninit::<u8>::uninit();
    unsafe { write_byte(x.as_mut_ptr()) };
    unsafe { x.assume_init() }
}
"""
        oracle = self.root / "initialized_read_oracle.rs"
        oracle.write_text(source + """
fn main() {
    println!("{}", initialized_read());
}
""")
        binary = self.root / "initialized_read_oracle"
        compile_result = subprocess.run(
            ["rustc", f"+{TOOLCHAIN}", "--edition", "2021", oracle, "-o", binary],
            capture_output=True,
            text=True,
        )
        self.assertEqual(compile_result.returncode, 0, compile_result.stderr)
        expected = subprocess.check_output([binary], text=True).strip()
        port, report = self.translate(source)
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        self.assertIsNone(todos["write_read"])
        self.assertIsNone(todos["initialized_read"])
        self.assertIsNone(todos["byte_caller"])
        for name in ["write_stored", "write_closure", "write_captured"]:
            self.assertEqual(todos[name], "unsafe or variadic function", name)
        (port / "initialized_read_test.blood").write_text(f"""
namespace baport
test "initialized destination reads happen before the next write" {{
    assert byte_caller() == 1
    assert initialized_read() == {expected}
}}
""")
        output = self.native(port, "initialized-read-native.db")
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)
        (port / "initialized_read_test.blood").write_text("""
namespace baport
test "guard reads during argument evaluation" {
    read_destination()
}
""")
        self.native(port, "before-write.db", expected_trap="assertion_failed")

    def test_effectful_arguments_keep_rust_evaluation_order(self):
        source = """
use std::mem::MaybeUninit;
fn bump(state: &mut u64, amount: u64) -> u64 {
    *state += amount;
    *state
}
unsafe fn write_order(x: *mut u64, before: u64, after: u64, state: &mut u64) -> u64 {
    unsafe { core::ptr::write(x, before) };
    bump(state, after)
}
pub fn caller() -> (u64, u64, u64) {
    let mut x = MaybeUninit::<u64>::uninit();
    let mut state = 10;
    let center = unsafe {
        write_order(
            x.as_mut_ptr(),
            bump(&mut state, 1),
            bump(&mut state, 2),
            &mut state,
        )
    };
    unsafe { (x.assume_init(), center, state) }
}
"""
        oracle = self.root / "order_oracle.rs"
        oracle.write_text(source + """
fn main() {
    let (x, center, state) = caller();
    println!("{x} {center} {state}");
}
""")
        binary = self.root / "order_oracle"
        compile_result = subprocess.run(
            ["rustc", f"+{TOOLCHAIN}", "--edition", "2021", oracle, "-o", binary],
            capture_output=True,
            text=True,
        )
        self.assertEqual(compile_result.returncode, 0, compile_result.stderr)
        values = subprocess.check_output([binary], text=True).split()
        self.assertEqual(values, ["11", "26", "26"])
        port, report = self.translate(source)
        items = {item["name"]: item for item in report["functions"]}
        self.assertIsNone(items["write_order"]["todo"])
        self.assertIsNone(items["caller"]["todo"])
        x, center, state = values
        (port / "order_test.blood").write_text(f"""
namespace baport
test "outparams preserve argument evaluation order" {{
    assert caller() == ({x}, {center}, {state})
}}
""")
        output = self.native(port, "order-native.db")
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

    @unittest.skipUnless(
        Path(os.environ.get("BLOOD_ANYTHING_RYU", "/tmp/baclones/ryu/Cargo.toml")).exists(),
        "requires the pinned ryu checkout",
    )
    def test_pinned_ryu_mul_shift_all_64_differential(self):
        manifest = Path(os.environ.get("BLOOD_ANYTHING_RYU", "/tmp/baclones/ryu/Cargo.toml"))
        source = manifest.parent / "src/d2s_intrinsics.rs"
        oracle = self.root / "ryu_oracle.rs"
        include_path = json.dumps(str(source))
        oracle.write_text(f"""
include!({include_path});
use std::mem::MaybeUninit;
fn probe(m: u64, mul: (u64, u64), j: u32, shift: u32) {{
    let mut vp = MaybeUninit::<u64>::uninit();
    let mut vm = MaybeUninit::<u64>::uninit();
    let center = unsafe {{ mul_shift_all_64(m, &mul, j, vp.as_mut_ptr(), vm.as_mut_ptr(), shift) }};
    println!("{{}} {{}} {{}}", unsafe {{ vp.assume_init() }}, unsafe {{ vm.assume_init() }}, center);
}}
fn main() {{
    probe(3, (5, 7), 68, 1);
    probe(123456789, (0x9e3779b97f4a7c15, 0xc2b2ae3d27d4eb4f), 97, 0);
    probe((1u64 << 61) + 77, (u64::MAX / 3, u64::MAX / 5), 126, 1);
}}
""")
        binary = self.root / "ryu_oracle"
        compile_result = subprocess.run(
            ["rustc", f"+{TOOLCHAIN}", "--edition", "2021", oracle, "-o", binary],
            capture_output=True,
            text=True,
        )
        self.assertEqual(compile_result.returncode, 0, compile_result.stderr)
        rows = [list(map(int, line.split())) for line in subprocess.check_output([binary], text=True).splitlines()]
        self.assertEqual(len(rows), 3)

        port = self.root / "ryu-port"
        subprocess.run([*CLI, manifest, port], check=True)
        report = json.loads((port / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        self.assertIsNone(items["mul_shift_all_64"]["todo"])
        cases = [
            (3, "(5, 7)", 68, 1),
            (123456789, "(0x9e3779b97f4a7c15, 0xc2b2ae3d27d4eb4f)", 97, 0),
            ((1 << 61) + 77, "(u64::MAX / 3, u64::MAX / 5)", 126, 1),
        ]
        assertions = []
        for index, ((m, mul, j, shift), (vp, vm, center)) in enumerate(zip(cases, rows)):
            # Blood has no u64::MAX constant expressions in tuple text here;
            # Use the concrete Rust-computed operands for the large case.
            if index == 2:
                mul = "(6148914691236517205, 3689348814741910323)"
            assertions.append(f"""
    let vp{index}: u64 = 0
    let vm{index}: u64 = 0
    let center{index} = mul_shift_all_64({m}, {mul}, {j}, mut vp{index}, mut vm{index}, {shift})
    assert vp{index} == {vp}
    assert vm{index} == {vm}
    assert center{index} == {center}
""")
        (port / "ryu_outparams_test.blood").write_text(
            "namespace baport\ntest \"mul shift all writes both outputs\" {" + "".join(assertions) + "}\n"
        )
        output = self.native(port, "ryu-native.db")
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)

    @unittest.skipUnless(
        Path(os.environ.get("BLOOD_ANYTHING_RYU", "/tmp/baclones/ryu/Cargo.toml")).exists(),
        "requires the pinned ryu checkout",
    )
    def test_pinned_ryu_d2d_differential(self):
        manifest = Path(os.environ.get("BLOOD_ANYTHING_RYU", "/tmp/baclones/ryu/Cargo.toml"))
        root = manifest.parent / "src"
        oracle = self.root / "d2d_oracle.rs"
        cases = [
            (1, 0),
            (4503599627370495, 0),
            (0, 1),
            (0, 1023),
            (2251799813685248, 1023),
            (123456789, 997),
            (4503599627370495, 2046),
        ]
        state = 0x9E3779B97F4A7C15
        while len(cases) < 32:
            state = (state * 6364136223846793005 + 1442695040888963407) & ((1 << 64) - 1)
            mantissa = state & ((1 << 52) - 1)
            exponent = (state >> 52) & 0x7FF
            if exponent == 0x7FF or (mantissa == 0 and exponent == 0):
                continue
            cases.append((mantissa, exponent))

        def inc(name):
            return json.dumps(str(root / name))
        probes = "\n".join(f"    probe({mantissa}, {exponent});" for mantissa, exponent in cases)
        oracle.write_text(f"""
mod common {{ include!({inc("common.rs")}); }}
mod d2s_intrinsics {{ include!({inc("d2s_intrinsics.rs")}); }}
mod d2s_full_table {{ include!({inc("d2s_full_table.rs")}); }}
mod d2s {{ include!({inc("d2s.rs")}); }}
fn probe(m: u64, e: u32) {{
    let v = d2s::d2d(m, e);
    println!("{{}} {{}} {{}} {{}}", m, e, v.mantissa, v.exponent);
}}
fn main() {{
{probes}
    for exponent in 0..=2046 {{
        probe(1, exponent);
        probe((1u64 << 52) - 1, exponent);
    }}
}}
""")
        binary = self.root / "d2d_oracle"
        compile_result = subprocess.run(
            ["rustc", f"+{TOOLCHAIN}", "--edition", "2021", oracle, "-o", binary],
            capture_output=True,
            text=True,
        )
        self.assertEqual(compile_result.returncode, 0, compile_result.stderr)
        rows = [list(map(int, line.split())) for line in subprocess.check_output([binary], text=True).splitlines()]
        self.assertEqual(len(rows), len(cases) + 2 * 2047)

        port = self.root / "ryu-d2d-port"
        subprocess.run([*CLI, manifest, port], check=True)
        report = json.loads((port / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        self.assertIsNone(items["d2d"]["todo"])
        # Bound the size of each native test while covering every finite exponent.
        tests = ["namespace baport"]
        for start in range(0, len(rows), 100):
            tests.append(f'test "d2d decimal conversion {start}" {{')
            for index, (mantissa, exponent, out_mantissa, out_exponent) in enumerate(rows[start:start + 100]):
                tests.append(f"""
    let v{index} = d2d({mantissa}, {exponent})
    assert v{index}.mantissa == {out_mantissa}
    assert v{index}.exponent == {out_exponent}
""")
            tests.append("}")
        (port / "d2d_test.blood").write_text("\n".join(tests) + "\n")
        output = self.native(port, "d2d-native.db")
        self.assertIn("executed=42 passed=42 failed=0 skipped=0 refused=0", output)
