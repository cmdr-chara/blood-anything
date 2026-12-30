import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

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
pub fn initial_b() -> usize { B.load(Ordering::Relaxed) }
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
pub fn last() -> usize { A.store(6, Ordering::SeqCst); A.load(Ordering::SeqCst) }
pub fn spin_once() { std::hint::spin_loop() }
'''

ORACLE = r'''
fn main() {
    println!("    assert level_code(read_a()) == {}u64", level_code(read_a()));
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
    unsafe { store_racy(Level::Low) };
    println!("    provide {{ std.Unsafe }} {{ store_racy(Level.Low) }}");
    println!("    assert level_code(read_a()) == {}u64", level_code(read_a()));
    println!("    assert initial_b() == {}u64", initial_b());
    let sep = separate();
    println!("    let sep = separate()");
    println!("    assert sep.0 == {}u64", sep.0 as u64);
    println!("    assert sep.1 == {}u64", sep.1 as u64);
    println!("    assert match (try cas_a(1, 4)) {{ .Ok(v) => v == {}, .Err(_) => false }}", cas_a(1, 4).unwrap());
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
    println!("    assert last() == {}u64", last());
    spin_once();
    println!("    spin_once()");
}
'''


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

    def test_oracle_layers_static_identity_and_ordering(self):
        root, port, report = self.translate()
        host = subprocess.check_output(["rustup", "run", TOOLCHAIN, "rustc", "-vV"], text=True)
        supported = re.search(r"host: (x86_64|i686|aarch64)-", host)
        blocked = {x["name"]: x["todo"] for x in report["functions"] if x["todo"]}
        if not supported:
            blocked.pop("spin_once", None)
        self.assertFalse(blocked)
        code = (port / "port.blood").read_text()
        service_a = re.search(r"Host cell for rustc static A\npub service (\w+)", code)[1]
        service_b = re.search(r"Host cell for rustc static B\npub service (\w+)", code)[1]
        self.assertNotEqual(service_a, service_b)
        oracle = root / "oracle.rs"
        oracle.write_text(SOURCE + ORACLE)
        exe = root / "oracle"
        subprocess.run(["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle, "-o", exe], check=True)
        checks = subprocess.check_output([exe], text=True)
        if not supported:
            checks = checks.replace("    spin_once()\n", "")
        order_match = "match order { .Relaxed => 0u64, .Acquire => 1u64, .Release => 2u64, .AcqRel => 3u64, .SeqCst => 4u64 }"
        test = f'''
namespace baport

layer AImpl: {service_a} {{
    let state: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>({service_a}Initial())
    fn load(order: std.sync.Ordering) -> u64 {{
        let code = {order_match}
        let value = state.load(order)
        if value == 6u64 {{ assert code == 4u64 }} else if value == 1u64 {{ assert code == 0u64 || code == 1u64 }} else {{ assert code == 1u64 }}
        value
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

test "atomic statics oracle" {{
    provide {{ AImpl, {service_b}Cell }} {{
{checks}
    }}
}}

test "generated atomic layers" {{
    provide {{ {service_a}Cell, {service_b}Cell }} {{
{checks}
    }}
}}
'''
        (port / "atomic_test.blood").write_text(test)
        check_db = root / "check.db"
        test_db = root / "test.db"
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", str(check_db)],
            cwd=port, text=True, capture_output=True, env=env,
        )
        self.assertEqual(check.returncode, 0, check.stderr + check.stdout)
        parsed = json.loads(check.stdout)
        self.assertTrue(parsed["ok"], parsed["diagnostics"])
        result = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", str(test_db)], cwd=port, text=True, capture_output=True, env=env
        )
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        self.assertIn("executed=2 passed=2 failed=0 skipped=0 refused=0", result.stdout + result.stderr)
