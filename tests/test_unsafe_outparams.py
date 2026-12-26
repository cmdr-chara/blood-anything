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

    def native(self, port, db_name="native.db"):
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", self.root / db_name],
            cwd=port,
            env=env,
            check=True,
            capture_output=True,
            text=True,
        )
        return result.stdout + result.stderr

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
    let mut x = MaybeUninit::<u64>::uninit();
    unsafe { early_return_target(x.as_mut_ptr(), false) };
}
""")
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        for name in [
            "alias_target",
            "indirect_target",
            "exported_target",
            "read_target",
            "early_return_target",
        ]:
            self.assertEqual(todos[name], "unsafe or variadic function", name)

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
            if mantissa == 0 and exponent == 0:
                mantissa = 1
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
    println!("{{}} {{}}", v.mantissa, v.exponent);
}}
fn main() {{
{probes}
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
        self.assertEqual(len(rows), len(cases))

        port = self.root / "ryu-d2d-port"
        subprocess.run([*CLI, manifest, port], check=True)
        report = json.loads((port / "translation.json").read_text())
        items = {item["name"]: item for item in report["functions"]}
        self.assertIsNone(items["d2d"]["todo"])
        assertions = []
        for index, ((mantissa, exponent), (out_mantissa, out_exponent)) in enumerate(zip(cases, rows)):
            assertions.append(f"""
    let v{index} = d2d({mantissa}, {exponent})
    assert v{index}.mantissa == {out_mantissa}
    assert v{index}.exponent == {out_exponent}
""")
        (port / "d2d_test.blood").write_text(
            "namespace baport\ntest \"d2d decimal conversion\" {"
            + "".join(assertions)
            + "}\n"
        )
        output = self.native(port, "d2d-native.db")
        self.assertIn("executed=1 passed=1 failed=0 skipped=0 refused=0", output)
