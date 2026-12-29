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


if __name__ == "__main__":
    unittest.main()
