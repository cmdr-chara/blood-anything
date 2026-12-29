"""Hash iteration order through the host provider, increment 1: a map that
already exists in Rust is borrowed by token — no write replication. The
blood side scans it through the extern service and must observe the exact
std iteration order of the real collection, with sequential indexes and
no drift. This is the ordering mechanism the translated iteration
lowering will target; mutation support and the real-body connection are
later increments per the continuity notes."""
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

BRIDGE = """
namespace baport
extern service Host {
    fn map_len(token: u64) -> u64 = "map_len"
    fn map_key_at(token: u64, at: u64) -> u64 = "map_key_at"
    fn record(step: i32, key: u64) -> i32 = "host_record"
}
@export("scan_map")
pub fn scan_map(token: u64) -> i32 {
    provide { Host } {
        let len = Host.map_len(token)
        let at = 0u64
        while at < len {
            let key = Host.map_key_at(token, at)
            assert Host.record(at.to_i32(), key) == 0
            at = at + 1u64
        }
        len.to_i32()
    }
}
"""

HOST = '''
use std::cell::RefCell;
use std::collections::HashMap;

thread_local! {
    static EVENTS: RefCell<Vec<(i32, u64)>> = RefCell::new(Vec::new());
    static ORDER: RefCell<Vec<u64>> = RefCell::new(Vec::new());
}

#[unsafe(no_mangle)]
extern "C" fn host_record(step: i32, key: u64) -> i32 {
    EVENTS.with(|e| e.borrow_mut().push((step, key)));
    0
}

#[unsafe(no_mangle)]
extern "C" fn map_len(token: u64) -> u64 {
    let _ = token;
    ORDER.with(|o| o.borrow().len() as u64)
}

#[unsafe(no_mangle)]
extern "C" fn map_key_at(token: u64, at: u64) -> u64 {
    let _ = token;
    ORDER.with(|o| o.borrow()[at as usize])
}

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn scan_map(token: u64) -> i32;
}

fn main() {
    let mut map = HashMap::new();
    for k in [37u64, 5, 91, 12, 68, 23, 50, 84, 1, 77] {
        map.insert(k, k * 10);
    }
    let true_order: Vec<u64> = map.keys().copied().collect();
    ORDER.with(|o| *o.borrow_mut() = true_order.clone());

    unsafe {
        assert_eq!(blood_thread_enter(), 0);
        let n = scan_map(1);
        blood_thread_leave();
        assert_eq!(n as usize, true_order.len());
    }
    let events = EVENTS.with(|e| e.borrow().clone());
    let scanned: Vec<u64> = events.iter().map(|(_, k)| *k).collect();
    assert_eq!(scanned, true_order, "blood must observe the exact rust iteration order");
    let indexes: Vec<i32> = events.iter().map(|(i, _)| *i).collect();
    assert_eq!(indexes, (0..true_order.len() as i32).collect::<Vec<_>>());
    println!("HASH-ORDER-ABI-OK");
}
'''


MUTATION_HOST = '''
use std::cell::RefCell;
use std::collections::HashMap;

thread_local! {
    static EVENTS: RefCell<Vec<(i32, u64)>> = RefCell::new(Vec::new());
    static MAP: RefCell<HashMap<u64, u64>> = RefCell::new(HashMap::new());
}

fn snapshot() -> Vec<u64> {
    MAP.with(|m| m.borrow().keys().copied().collect())
}

#[unsafe(no_mangle)]
extern "C" fn host_record(step: i32, key: u64) -> i32 {
    EVENTS.with(|e| e.borrow_mut().push((step, key)));
    0
}

#[unsafe(no_mangle)]
extern "C" fn map_len(token: u64) -> u64 {
    let _ = token;
    MAP.with(|m| m.borrow().len() as u64)
}

#[unsafe(no_mangle)]
extern "C" fn map_key_at(token: u64, at: u64) -> u64 {
    let _ = token;
    MAP.with(|m| m.borrow().keys().copied().nth(at as usize).unwrap())
}

#[unsafe(no_mangle)]
extern "C" fn map_insert(token: u64, key: u64, value: u64) -> i32 {
    let _ = token;
    MAP.with(|m| { m.borrow_mut().insert(key, value); });
    0
}

#[unsafe(no_mangle)]
extern "C" fn map_remove(token: u64, key: u64) -> i32 {
    let _ = token;
    MAP.with(|m| { m.borrow_mut().remove(&key); });
    0
}

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn mutate_scan(token: u64) -> i32;
}

fn main() {
    for k in [37u64, 5, 91, 12, 68, 23, 50, 84, 1, 77] {
        MAP.with(|m| { m.borrow_mut().insert(k, k * 10); });
    }
    // ground truth is THIS collection's own order — RandomState keys are
    // per-instance, so an independent replay can never replicate the order
    let order_before = snapshot();

    unsafe {
        assert_eq!(blood_thread_enter(), 0);
        assert_eq!(mutate_scan(1), 1);
        blood_thread_leave();
    }
    let order_after = snapshot();

    let events = EVENTS.with(|e| e.borrow().clone());
    let scan1: Vec<u64> = events.iter().filter(|(s, _)| *s < 100).map(|(_, k)| *k).collect();
    let scan2: Vec<u64> = events.iter().filter(|(s, _)| *s >= 100).map(|(_, k)| *k).collect();
    assert_eq!(scan1, order_before, "pre-mutation order must match exactly");
    assert_eq!(scan2, order_after, "post-mutation order must match exactly");
    assert!(!scan2.contains(&12), "removed key must vanish");
    assert!(scan2.contains(&200), "inserted key must appear");
    assert_eq!(snapshot(), order_after, "iteration order is stable for an unchanged map");
    println!("HASH-MUTATION-ABI-OK");
}
'''


EXTRAS_HOST = '''
use std::cell::RefCell;
use std::collections::HashMap;

thread_local! {
    static EVENTS: RefCell<Vec<(i32, u64)>> = RefCell::new(Vec::new());
    static MAP: RefCell<HashMap<u64, u64>> = RefCell::new(HashMap::new());
}

#[unsafe(no_mangle)]
extern "C" fn host_record(step: i32, key: u64) -> i32 {
    EVENTS.with(|e| e.borrow_mut().push((step, key)));
    0
}

#[unsafe(no_mangle)]
extern "C" fn map_len(token: u64) -> u64 {
    let _ = token;
    MAP.with(|m| m.borrow().len() as u64)
}

#[unsafe(no_mangle)]
extern "C" fn map_key_at(token: u64, at: u64) -> u64 {
    let _ = token;
    MAP.with(|m| m.borrow().keys().copied().nth(at as usize).unwrap())
}

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn early_exit(token: u64, stop: u64) -> i32;
    fn panic_scan(token: u64) -> i32;
}

fn main() {
    for k in [37u64, 5, 91, 12, 68, 23, 50, 84, 1, 77] {
        MAP.with(|m| { m.borrow_mut().insert(k, k * 10); });
    }
    let order: Vec<u64> = MAP.with(|m| m.borrow().keys().copied().collect());

    let target = order[4];
    unsafe {
        assert_eq!(blood_thread_enter(), 0);
        let pos = early_exit(1, target);
        blood_thread_leave();
        assert_eq!(pos, 4, "exit position must match the true iteration position");
    }
    let events = EVENTS.with(|e| e.borrow().clone());
    let scanned: Vec<u64> = events.iter().map(|(_, k)| *k).collect();
    assert_eq!(scanned, order[..4], "only keys before the exit key are visited, in exact order");

    EVENTS.with(|e| e.borrow_mut().clear());
    let code = unsafe {
        assert_eq!(blood_thread_enter(), 0);
        panic_scan(1);
        let c = blood_last_trap_code();
        blood_thread_leave();
        c
    };
    assert!(code != 0, "the mid-scan assert must trap");
    let after: Vec<u64> = MAP.with(|m| m.borrow().keys().copied().collect());
    assert_eq!(after, order, "panic during scan leaves the real collection intact");
    let events2 = EVENTS.with(|e| e.borrow().clone());
    assert_eq!(events2.len(), 3, "exactly the keys before the panic index were recorded");
    println!("HASH-EXTRAS-ABI-OK");
}
'''

EXTRAS_BRIDGE = '''
namespace baport
extern service Host {
    fn map_len(token: u64) -> u64 = "map_len"
    fn map_key_at(token: u64, at: u64) -> u64 = "map_key_at"
    fn record(step: i32, key: u64) -> i32 = "host_record"
}
@export("early_exit")
pub fn early_exit(token: u64, stop: u64) -> i32 {
    provide { Host } {
        let len = Host.map_len(token)
        let at = 0u64
        while at < len {
            let key = Host.map_key_at(token, at)
            if key == stop {
                return at.to_i32()
            }
            assert Host.record(at.to_i32(), key) == 0
            at = at + 1u64
        }
        -1i32
    }
}
@export("panic_scan")
pub fn panic_scan(token: u64) -> i32 {
    provide { Host } {
        let len = Host.map_len(token)
        let at = 0u64
        while at < len {
            let key = Host.map_key_at(token, at)
            assert Host.record(at.to_i32(), key) == 0
            if at == 2u64 {
                assert key > 1000000u64
            }
            at = at + 1u64
        }
        0
    }
}
'''


@unittest.skipUnless(shutil.which("blood"), "blood required")
class HashOrderAbi(unittest.TestCase):
    def test_token_borrowed_order_exact(self):
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        port = tmp / "port"
        port.mkdir()
        (port / "package.blood").write_text(
            'Package {\n    name: "baport"\n    version: "0.1.0"\n'
            '    toolchain: "0.0.23"\n'
            '    ffi: Ffi { symbols: ["scan_map", "map_len", "map_key_at", "host_record"] }\n}\n'
        )
        (port / "port.blood").write_text("namespace baport\n")
        (port / "bridge.blood").write_text(BRIDGE)
        build = subprocess.run(
            ["blood", "build", "baport", "--db", str(tmp / "ffi.db"), "--release",
             "--emit", "staticlib", "-o", str(tmp / "libowner.a")],
            cwd=port, capture_output=True, text=True,
        )
        self.assertEqual(build.returncode, 0, (build.stderr or build.stdout)[-400:])
        host = tmp / "host.rs"
        host.write_text(HOST)
        compile = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "rustc", "--edition=2024",
             str(host), "-L", str(tmp), "-o", str(tmp / "host")],
            capture_output=True, text=True,
        )
        self.assertEqual(compile.returncode, 0, compile.stderr[-300:])
        run = subprocess.run([str(tmp / "host")], capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr[-300:] + run.stdout[-200:])
        self.assertIn("HASH-ORDER-ABI-OK", run.stdout)


    def test_early_exit_and_panic_dimensions(self):
        # early exit stops at exactly the true iteration position and visits
        # only the keys before it in exact order; a mid-scan panic is
        # reported through the trap channel with exactly the keys before the
        # panic index recorded, and the real collection is left intact.
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        port = tmp / "port"
        port.mkdir()
        (port / "package.blood").write_text(
            'Package {\n    name: "baport"\n    version: "0.1.0"\n'
            '    toolchain: "0.0.23"\n'
            '    ffi: Ffi { symbols: ["early_exit", "panic_scan", "map_len", "map_key_at", "host_record"] }\n}\n'
        )
        (port / "port.blood").write_text("namespace baport\n")
        (port / "bridge.blood").write_text(EXTRAS_BRIDGE)
        build = subprocess.run(
            ["blood", "build", "baport", "--db", str(tmp / "ffi.db"), "--release",
             "--emit", "staticlib", "-o", str(tmp / "libowner.a")],
            cwd=port, capture_output=True, text=True,
        )
        self.assertEqual(build.returncode, 0, (build.stderr or build.stdout)[-400:])
        host = tmp / "host.rs"
        host.write_text(EXTRAS_HOST)
        compile = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "rustc", "--edition=2024",
             str(host), "-L", str(tmp), "-o", str(tmp / "host")],
            capture_output=True, text=True,
        )
        self.assertEqual(compile.returncode, 0, compile.stderr[-300:])
        run = subprocess.run([str(tmp / "host")], capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr[-300:] + run.stdout[-200:])
        self.assertIn("HASH-EXTRAS-ABI-OK", run.stdout)


    def test_mutations_through_token_exact_order(self):
        # mutations forwarded through the token hit the real collection;
        # ordering after mutation is observed exactly. NOTE: std RandomState
        # keys are per-instance — an independent replay can never replicate
        # the order, so the host's own collection is the only ground truth.
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        port = tmp / "port"
        port.mkdir()
        (port / "package.blood").write_text(
            'Package {\n    name: "baport"\n    version: "0.1.0"\n'
            '    toolchain: "0.0.23"\n'
            '    ffi: Ffi { symbols: ["mutate_scan", "map_len", "map_key_at", "map_insert", "map_remove", "host_record"] }\n}\n'
        )
        (port / "port.blood").write_text("namespace baport\n")
        (port / "bridge.blood").write_text(
            """
namespace baport
extern service Host {
    fn map_len(token: u64) -> u64 = "map_len"
    fn map_key_at(token: u64, at: u64) -> u64 = "map_key_at"
    fn map_insert(token: u64, key: u64, value: u64) -> i32 = "map_insert"
    fn map_remove(token: u64, key: u64) -> i32 = "map_remove"
    fn record(step: i32, key: u64) -> i32 = "host_record"
}
pub fn scan(token: u64, base: i32) -> i32 needs { baport.Host } {
    let len = Host.map_len(token)
    let at = 0u64
    while at < len {
        let key = Host.map_key_at(token, at)
        assert Host.record(base + at.to_i32(), key) == 0
        at = at + 1u64
    }
    0
}
@export("mutate_scan")
pub fn mutate_scan(token: u64) -> i32 {
    provide { Host } {
        assert scan(token, 0) == 0
        assert Host.map_insert(token, 200u64, 2000u64) == 0
        assert Host.map_remove(token, 12u64) == 0
        assert scan(token, 100) == 0
        1
    }
}
"""
        )
        build = subprocess.run(
            ["blood", "build", "baport", "--db", str(tmp / "ffi.db"), "--release",
             "--emit", "staticlib", "-o", str(tmp / "libowner.a")],
            cwd=port, capture_output=True, text=True,
        )
        self.assertEqual(build.returncode, 0, (build.stderr or build.stdout)[-400:])
        host = tmp / "host.rs"
        host.write_text(MUTATION_HOST)
        compile = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "rustc", "--edition=2024",
             str(host), "-L", str(tmp), "-o", str(tmp / "host")],
            capture_output=True, text=True,
        )
        self.assertEqual(compile.returncode, 0, compile.stderr[-300:])
        run = subprocess.run([str(tmp / "host")], capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr[-300:] + run.stdout[-200:])
        self.assertIn("HASH-MUTATION-ABI-OK", run.stdout)


if __name__ == "__main__":
    unittest.main()
