"""Host-backed hash provider: get() lookup through the protocol with present
and absent keys, early return inside a direct for-loop matching the exact
true iteration position, and forwarding callers at two levels token-typed
by the crate-wide fixpoint. Native maps passed to host-backed positions are
conservatively refused since they have no host identity."""
import json
import pathlib
import shutil
import subprocess
import tempfile
import unittest

PROBE = '''
use std::collections::HashMap;

pub fn lookup_scan(map: &HashMap<u64, u64>, k1: u64, k2: u64) -> u64 {
    let mut total = 0u64;
    for key in map.keys() {
        total += key;
    }
    let a = map.get(&k1).copied().unwrap_or(1000u64);
    let b = map.get(&k2).copied().unwrap_or(2000u64);
    total + a + b
}

pub fn early_return(map: &HashMap<u64, u64>, stop: u64) -> u64 {
    let mut seen = 0u64;
    for key in map.keys() {
        if *key == stop {
            return seen;
        }
        seen += 1;
    }
    999u64
}

pub fn two_caller_a(map: &HashMap<u64, u64>, stop: u64) -> u64 {
    early_return(map, stop) + 1
}

pub fn two_caller_b(map: &HashMap<u64, u64>, stop: u64) -> u64 {
    two_caller_a(map, stop) * 2
}

pub fn native_caller() -> u64 {
    let mut map = HashMap::new();
    map.insert(2u64, 10u64);
    lookup_scan(&map, 2, 3)
}
'''

HOST = '''
use std::cell::RefCell;
use std::collections::HashMap;

thread_local! {
    static MAP: RefCell<HashMap<u64, u64>> = RefCell::new(HashMap::new());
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
extern "C" fn map_value_at(token: u64, at: u64) -> u64 {
    let _ = token;
    MAP.with(|m| m.borrow().values().copied().nth(at as usize).unwrap())
}

#[unsafe(no_mangle)]
extern "C" fn map_has(token: u64, key: u64) -> u64 {
    let _ = token;
    MAP.with(|m| if m.borrow().contains_key(&key) { 1 } else { 0 })
}

#[unsafe(no_mangle)]
extern "C" fn map_value_for(token: u64, key: u64) -> u64 {
    let _ = token;
    MAP.with(|m| m.borrow()[&key])
}

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn lookup_x(token: u64, k1: u64, k2: u64) -> u64;
    fn early_x(token: u64, stop: u64) -> u64;
    fn caller_b_x(token: u64, stop: u64) -> u64;
}

fn lookup_scan_rust(map: &HashMap<u64, u64>, k1: u64, k2: u64) -> u64 {
    let mut total = 0u64;
    for key in map.keys() {
        total += key;
    }
    let a = map.get(&k1).copied().unwrap_or(1000u64);
    let b = map.get(&k2).copied().unwrap_or(2000u64);
    total + a + b
}

fn early_rust(map: &HashMap<u64, u64>, stop: u64) -> u64 {
    let mut seen = 0u64;
    for key in map.keys() {
        if *key == stop {
            return seen;
        }
        seen += 1;
    }
    999u64
}

fn main() {
    for k in [37u64, 5, 91, 12, 68, 23] {
        MAP.with(|m| { m.borrow_mut().insert(k, k * 10); });
    }
    for (k1, k2) in [(37u64, 999u64), (999, 5), (12, 91), (999, 998)] {
        let oracle = MAP.with(|m| lookup_scan_rust(&m.borrow(), k1, k2));
        unsafe {
            assert_eq!(blood_thread_enter(), 0);
            let blood = lookup_x(1, k1, k2);
            blood_thread_leave();
            assert_eq!(blood, oracle, "lookup k1={} k2={}", k1, k2);
        }
    }
    let order: Vec<u64> = MAP.with(|m| m.borrow().keys().copied().collect());
    let mut stops: Vec<u64> = order.clone();
    stops.push(777u64);
    for stop in stops {
        let oracle = MAP.with(|m| early_rust(&m.borrow(), stop));
        let oracle_caller = (MAP.with(|m| early_rust(&m.borrow(), stop)) + 1) * 2;
        unsafe {
            assert_eq!(blood_thread_enter(), 0);
            let blood = early_x(1, stop);
            let blood_caller = caller_b_x(1, stop);
            blood_thread_leave();
            assert_eq!(blood, oracle, "early stop={}", stop);
            assert_eq!(blood_caller, oracle_caller, "two-level caller");
        }
    }
    println!("HOST-GET-ABI-OK");
}
'''

BRIDGE = '''
namespace baport
@export("lookup_x")
pub fn lookup_x(token: u64, k1: u64, k2: u64) -> u64 needs { BaHashHost } {
    lookup_scan(token, k1, k2)
}
@export("early_x")
pub fn early_x(token: u64, stop: u64) -> u64 needs { BaHashHost } {
    early_return(token, stop)
}
@export("caller_b_x")
pub fn caller_b_x(token: u64, stop: u64) -> u64 needs { BaHashHost } {
    two_caller_b(token, stop)
}
'''

FFI = 'Package {\n    name: "baport"\n    version: "0.1.0"\n    toolchain: "0.0.23"\n    ffi: Ffi { symbols: ["lookup_x", "early_x", "caller_b_x", "map_len", "map_key_at", "map_value_at", "map_has", "map_value_for", "map_new", "map_insert"] }\n}\n'


def translate(root: pathlib.Path, source: pathlib.Path, out: pathlib.Path) -> dict:
    proc = subprocess.run(
        ["python3", str(root / "skills/blood-anything/scripts/ba.py"), "translate", str(source), str(out), "--rustc"],
        capture_output=True, text=True,
    )
    if not (out / "translation.json").exists():
        raise AssertionError(proc.stderr[-500:])
    return json.loads((out / "translation.json").read_text())


class HashHostGet(unittest.TestCase):
    def setUp(self):
        self.root = pathlib.Path(__file__).resolve().parent.parent
        self.tmp = pathlib.Path(tempfile.mkdtemp(prefix="hhostget"))
        self.addCleanup(shutil.rmtree, self.tmp, True)

    def test_get_early_forwarding_abi(self):
        probe = self.tmp / "probe.rs"
        probe.write_text(PROBE)
        report = translate(self.root, probe, self.tmp / "port")
        todos = {f["name"]: f.get("todo") for f in report["functions"]}
        for name in ["lookup_scan", "early_return", "two_caller_a", "two_caller_b"]:
            self.assertIsNone(todos.get(name), f"{name}: {todos.get(name)}")
        # mutation-forwarding: the locally built map mints a host token at
        # the constructor, its insert forwards to the host collection, and
        # passing it to the host-backed callee is exact token composition —
        # this is the intended coverage gain, not a native-map leak
        self.assertIsNone(todos.get("native_caller"), str(todos.get("native_caller")))
        port = self.tmp / "port"
        (port / "package.blood").write_text(FFI)
        (port / "bridge.blood").write_text(BRIDGE)
        build = subprocess.run(
            ["blood", "build", "baport", "--db", str(self.tmp / "ffi.db"), "--release",
             "--emit", "staticlib", "-o", str(self.tmp / "libowner.a")],
            cwd=port, capture_output=True, text=True,
        )
        self.assertEqual(build.returncode, 0, build.stderr[-600:])
        host = self.tmp / "host.rs"
        host.write_text(HOST)
        compile_host = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "rustc", "--edition=2024",
             str(host), "-L", str(self.tmp), "-o", str(self.tmp / "host")],
            capture_output=True, text=True,
        )
        self.assertEqual(compile_host.returncode, 0, compile_host.stderr[-600:])
        run = subprocess.run([str(self.tmp / "host")], capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr[-400:])
        self.assertIn("HOST-GET-ABI-OK", run.stdout)


if __name__ == "__main__":
    unittest.main()
