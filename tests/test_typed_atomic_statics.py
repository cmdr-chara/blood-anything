import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]

SOURCE = r'''
use std::sync::atomic::{AtomicUsize, Ordering};
static A: AtomicUsize = AtomicUsize::new(0);
static B: AtomicUsize = AtomicUsize::new(7);
#[repr(usize)] pub enum Level { Off = 0, Low = 1, High = 5 }
pub fn level_code(level: Level) -> u64 { level as u64 }
pub fn store_a(level: Level) { A.store(level as usize, Ordering::Release) }
pub unsafe fn store_racy(level: Level) { A.store(level as usize, Ordering::Relaxed) }
pub fn read_a() -> Level { unsafe { core::mem::transmute(A.load(Ordering::Acquire)) } }
pub fn load_with<T: Copy>(x: T) -> (Level, T) { (read_a(), x) }
pub fn load_with_u32(x: u32) -> (Level, u32) { load_with(x) }
pub fn cas_a(expected: usize, desired: usize) -> Result<usize, usize> { A.compare_exchange(expected, desired, Ordering::AcqRel, Ordering::Acquire) }
pub fn weak_a(expected: usize, desired: usize) -> Result<usize, usize> { A.compare_exchange_weak(expected, desired, Ordering::AcqRel, Ordering::Acquire) }
pub fn read_b() -> usize { B.load(Ordering::Relaxed) }
pub fn separate() -> (usize, usize) { A.store(1, Ordering::Relaxed); B.store(2, Ordering::Relaxed); (A.load(Ordering::Relaxed), B.load(Ordering::Relaxed)) }
pub fn cas_seen(expected: usize, desired: usize) -> (u64, bool) {
    match A.compare_exchange(expected, desired, Ordering::AcqRel, Ordering::Acquire) {
        Ok(previous) => (previous as u64, true),
        Err(actual) => (actual as u64, false),
    }
}
pub fn cas_question(expected: usize, desired: usize) -> Result<u64, usize> {
    let previous = A.compare_exchange(expected, desired, Ordering::AcqRel, Ordering::Acquire)?;
    Ok(previous as u64)
}
pub fn seqcst_a() -> usize { A.store(6, Ordering::SeqCst); A.load(Ordering::SeqCst) }
pub fn spin_once() { std::hint::spin_loop() }
'''

ORACLE = r'''
fn main() {
    println!("    assert level_code(read_a()) == {}u64", level_code(read_a()));
    println!("    assert read_b() == {}u64", read_b() as u64);
    let g = load_with::<u32>(7);
    println!("    let g = load_with<u32>(7u32)");
    println!("    assert level_code(g.0) == {}u64", level_code(g.0));
    println!("    assert g.1 == {}u32", g.1);
    let c = load_with_u32(8);
    println!("    let c = load_with_u32(8u32)");
    println!("    assert level_code(c.0) == {}u64", level_code(c.0));
    println!("    assert c.1 == {}u32", c.1);
    store_a(Level::High);
    println!("    store_a(Level.High)");
    println!("    assert level_code(read_a()) == {}u64", level_code(read_a()));
    println!("    assert read_b() == {}u64", read_b() as u64);
    unsafe { store_racy(Level::Low) };
    println!("    provide {{ std.Unsafe }} {{ store_racy(Level.Low) }}");
    println!("    assert level_code(read_a()) == {}u64", level_code(read_a()));
    println!("    assert read_b() == {}u64", read_b() as u64);
    let sep = separate();
    println!("    let sep = separate()");
    println!("    assert sep.0 == {}u64", sep.0 as u64);
    println!("    assert sep.1 == {}u64", sep.1 as u64);
    println!("    assert match (try cas_a(1, 4)) {{ .Ok(v) => v == {}, .Err(_) => false }}", cas_a(1, 4).unwrap());
    match weak_a(1, 5) {
        Ok(_) => panic!("mismatched weak CAS succeeded"),
        Err(actual) => println!("    assert match (try weak_a(1, 5)) {{ .Ok(_) => false, .Err(e) => e.value == {} }}", actual),
    }
    let miss = cas_seen(1, 5);
    println!("    let miss = cas_seen(1, 5)");
    println!("    assert miss.0 == {}u64", miss.0);
    println!("    assert miss.1 == {}", miss.1);
    let hit = cas_seen(4, 2);
    println!("    let hit = cas_seen(4, 2)");
    println!("    assert hit.0 == {}u64", hit.0);
    println!("    assert hit.1 == {}", hit.1);
    println!("    assert match (try cas_question(2, 3)) {{ .Ok(v) => v == {}, .Err(_) => false }}", cas_question(2, 3).unwrap());
    match cas_question(2, 9) {
        Ok(_) => panic!("mismatched question CAS succeeded"),
        Err(actual) => println!("    assert match (try cas_question(2, 9)) {{ .Ok(_) => false, .Err(e) => e.value == {} }}", actual),
    }
    println!("    assert seqcst_a() == {}u64", seqcst_a() as u64);
    spin_once();
    println!("    spin_once()");
}
'''


def installed():
    return shutil.which("blood") and shutil.which("rustup") and TOOLCHAIN in subprocess.check_output(
        ["rustup", "toolchain", "list"], text=True
    )


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class AtomicStatics(unittest.TestCase):
    def translate(self, code=SOURCE):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        port = root / "port"
        source = root / "sample.rs"
        source.write_text(code)
        subprocess.run([*CLI, source, port], check=True, stdout=subprocess.DEVNULL)
        return root, port, json.loads((port / "translation.json").read_text())

    def test_oracle_layers_static_identity_ordering_and_unsafe_effect(self):
        root, port, report = self.translate()
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        unsupported = {name: todo for name, todo in todos.items() if todo is not None and name != "spin_once"}
        self.assertEqual(unsupported, {}, unsupported)
        host = subprocess.check_output(["rustup", "run", TOOLCHAIN, "rustc", "-vV"], text=True)
        arch = re.search(r"host: ([^-\\s]+)", host)
        # The pinned standard library lowers spin_loop to LLVM pause/isb on
        # these targets. On another target it may remain a legitimate TODO.
        spin_expected = arch and arch[1] in {"x86", "x86_64", "aarch64"}
        spin_translated = todos["spin_once"] is None
        if spin_expected:
            self.assertTrue(spin_translated, todos["spin_once"])
        code = (port / "port.blood").read_text()
        service_a = re.search(r"Host cell for rustc static A\npub service (\w+)", code)[1]
        service_b = re.search(r"Host cell for rustc static B\npub service (\w+)", code)[1]
        self.assertNotEqual(service_a, service_b)
        if spin_translated:
            self.assertIn("pub service BaAtomicHint", code)
            self.assertIn("needs { BaAtomicHint }", code)
        self.assertRegex(code, rf"fn store_racy\(move level: Level\) needs \{{ {service_a}, std\.Unsafe \}}")
        self.assertIn("ffi: Ffi {}", (port / "package.blood").read_text())

        oracle = root / "oracle.rs"
        oracle.write_text(SOURCE + ORACLE)
        exe = root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle, "-o", exe], check=True)
        checks = subprocess.check_output([exe], text=True)
        if not spin_translated:
            checks = checks.replace("    spin_once()\\n", "")
        order_match = "match order { .Relaxed => 0u64, .Acquire => 1u64, .Release => 2u64, .AcqRel => 3u64, .SeqCst => 4u64 }"
        test = f'''
namespace baport

fn filter_code(x: Level) -> u64 {{
    match x {{ .Off => 0u64, .Low => 1u64, .High => 5u64 }}
}}

layer AImpl: {service_a} {{
    let state: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0)
    let load_calls: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0)
    fn load(order: std.sync.Ordering) -> u64 {{
        let call = load_calls.fetch_add(1u64, std.sync.Ordering.Relaxed)
        let code = match order {{ .Relaxed => 0u64, .Acquire => 1u64, .Release => 2u64, .AcqRel => 3u64, .SeqCst => 4u64 }}
        if call <= 4u64 {{ assert code == 1u64 }} else if call == 5u64 {{ assert code == 0u64 }} else {{ assert code == 4u64 }}
        state.load(order)
    }}
    fn store(value: u64, order: std.sync.Ordering) {{
        let code = {order_match}
        if value == 5u64 {{ assert code == 2u64 }} else if value == 6u64 {{ assert code == 4u64 }} else {{ assert code == 0u64 }}
        state.store(value, order)
    }}
    fn compare_exchange(expected: u64, desired: u64, ok: std.sync.Ordering, fail_order: std.sync.Ordering) -> (u64, bool) {{
        let ok_code = match ok {{ .Relaxed => 0u64, .Acquire => 1u64, .Release => 2u64, .AcqRel => 3u64, .SeqCst => 4u64 }}
        let fail_code = match fail_order {{ .Relaxed => 0u64, .Acquire => 1u64, .Release => 2u64, .AcqRel => 3u64, .SeqCst => 4u64 }}
        assert ok_code == 3u64
        assert fail_code == 1u64
        state.compare_exchange(expected, desired, ok, fail_order)
    }}
}}

layer BImpl: {service_b} {{
    let state: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(7)
    fn load(order: std.sync.Ordering) -> u64 {{ state.load(order) }}
    fn store(value: u64, order: std.sync.Ordering) {{ state.store(value, order) }}
    fn compare_exchange(expected: u64, desired: u64, ok: std.sync.Ordering, fail_order: std.sync.Ordering) -> (u64, bool) {{
        state.compare_exchange(expected, desired, ok, fail_order)
    }}
}}

layer HintImpl: BaAtomicHint {{
    fn spin_loop() {{}}
}}

test "atomic statics oracle" {{
    provide {{ AImpl }} {{
        provide {{ BImpl }} {{
            provide {{ HintImpl }} {{
{checks}
            }}
        }}
    }}
}}

test "default layers use rust initializers" {{
    provide {{ {service_a}Default }} {{
        provide {{ {service_b}Default }} {{
            assert filter_code(read_a()) == 0u64
            assert read_b() == 7u64
        }}
    }}
}}
'''
        (port / "atomic_test.blood").write_text(test)
        check_db = root / "check.db"
        test_db = root / "test.db"
        env = dict(**__import__("os").environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", str(check_db)],
            cwd=port, text=True, capture_output=True, env=env,
        )
        self.assertEqual(check.returncode, 0, check.stderr + check.stdout)
        parsed = json.loads(check.stdout)
        self.assertTrue(parsed["ok"], parsed["diagnostics"])
        result = subprocess.run(
            ["blood", "test", "--db", str(test_db)], cwd=port, text=True, capture_output=True, env=env
        )
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        self.assertIn("executed=2 passed=2", result.stdout + result.stderr)

        negative = root / "negative-port"
        shutil.copytree(port, negative)
        bad_source = """
namespace baport
test \"missing unsafe capability\" {
    provide { AImpl } {
        store_racy(Level.Low)
    }
}
"""
        (negative / "bad_unsafe_test.blood").write_text(bad_source)
        bad_db = root / "bad-check.db"
        bad = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", str(bad_db)],
            cwd=negative, text=True, capture_output=True, env=env,
        )
        self.assertNotEqual(bad.returncode, 0)
        bad_out = json.loads(bad.stdout)
        self.assertTrue(
            any("std.Unsafe" in diagnostic or "cannot provide" in diagnostic for diagnostic in bad_out["diagnostics"]),
            bad_out["diagnostics"],
        )

    def test_negative_shapes_are_rejected(self):
        source = r'''
use std::sync::atomic::{AtomicUsize, AtomicU64, Ordering};
static A: AtomicUsize = AtomicUsize::new(0);
static WIDE: AtomicU64 = AtomicU64::new(0);
pub fn indirect(level: usize) { let cell = &A; cell.store(level, Ordering::Relaxed) }
pub fn local(level: usize) { let cell = AtomicUsize::new(0); cell.store(level, Ordering::Relaxed) }
pub fn wide(level: u64) { WIDE.store(level, Ordering::Relaxed) }
#[repr(u8)] pub enum Small { A, B }
pub fn small_transmute(x: u8) -> Small { unsafe { core::mem::transmute(x) } }
#[repr(usize)] pub enum Data { A, B(u64) }
pub fn data_transmute(x: u128) -> Data { unsafe { core::mem::transmute(x) } }
fn empty() {}
pub fn call_empty() { empty() }
'''
        root, port, report = self.translate(source)
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        for name in ["indirect", "local", "wide", "small_transmute", "data_transmute"]:
            self.assertIsNotNone(todos[name], (name, todos[name]))
        self.assertTrue("atomic receiver is not a direct static" in todos["indirect"] or "constant type" in todos["indirect"], todos["indirect"])
        self.assertTrue("atomic receiver is not a direct static" in todos["local"] or "Atomic::<usize>::new" in todos["local"], todos["local"])
        self.assertIn("atomic payload width", todos["wide"])
        self.assertIn("enum transmute repr", todos["small_transmute"])
        self.assertTrue("enum transmute target" in todos["data_transmute"] or "intrinsics::transmute" in todos["data_transmute"], todos["data_transmute"])
        self.assertIsNone(todos["call_empty"])
        self.assertNotIn("pub service BaAtomicHint", (port / "port.blood").read_text())
        check = subprocess.run(["blood", "check"], cwd=port, text=True, capture_output=True)
        self.assertEqual(check.returncode, 0, check.stderr + check.stdout)
