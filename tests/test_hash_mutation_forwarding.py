"""Mutation-forwarding: locally built HashMap<u64,u64> mint a host token at
the constructor, inserts forward in order, iteration and get read the real
host collection. Two-level composition passes the minted token through a
borrowed-param callee. Verified bit-exact against Rust oracles reading the
same host collection."""
import json
import pathlib
import shutil
import subprocess
import tempfile
import unittest

PROBE = 'use std::collections::HashMap;\n\npub fn build_and_scan() -> u64 {\n    let mut map: HashMap<u64, u64> = HashMap::new();\n    map.insert(10, 100);\n    map.insert(20, 200);\n    map.insert(30, 300);\n    let mut total = 0u64;\n    for key in map.keys() {\n        total += key;\n    }\n    let v = map.get(&20).copied().unwrap_or(0u64);\n    total + v\n}\n'

HOST_ONE = '\nuse std::cell::RefCell;\nuse std::collections::HashMap;\n\nthread_local! {\n    static MAPS: RefCell<HashMap<u64, HashMap<u64, u64>>> = RefCell::new(HashMap::new());\n    static NEXT_TOKEN: RefCell<u64> = RefCell::new(1000);\n}\n\nfn with_map<R>(token: u64, f: impl FnOnce(&HashMap<u64, u64>) -> R) -> R {\n    MAPS.with(|maps| f(&maps.borrow()[&token]))\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_new(tag: u64) -> u64 {\n    let _ = tag;\n    NEXT_TOKEN.with(|n| {\n        let mut n = n.borrow_mut();\n        *n += 1;\n        let token = *n;\n        MAPS.with(|maps| { maps.borrow_mut().insert(token, HashMap::new()); });\n        token\n    })\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_insert(token: u64, key: u64, value: u64) -> u64 {\n    MAPS.with(|maps| {\n        maps.borrow_mut().get_mut(&token).unwrap().insert(key, value);\n    });\n    0\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_len(token: u64) -> u64 {\n    with_map(token, |m| m.len() as u64)\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_key_at(token: u64, at: u64) -> u64 {\n    with_map(token, |m| m.keys().copied().nth(at as usize).unwrap())\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_value_at(token: u64, at: u64) -> u64 {\n    with_map(token, |m| m.values().copied().nth(at as usize).unwrap())\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_has(token: u64, key: u64) -> u64 {\n    with_map(token, |m| if m.contains_key(&key) { 1 } else { 0 })\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_value_for(token: u64, key: u64) -> u64 {\n    with_map(token, |m| m[&key])\n}\n\n#[link(name = "owner", kind = "static")]\nunsafe extern "C" {\n    fn blood_thread_enter() -> i32;\n    fn blood_thread_leave();\n    fn build_x() -> u64;\n}\n\nfn oracle(map: &HashMap<u64, u64>) -> u64 {\n    let mut total = 0u64;\n    for key in map.keys() {\n        total += key;\n    }\n    let v = map.get(&20).copied().unwrap_or(0u64);\n    total + v\n}\n\nfn main() {\n    unsafe {\n        assert_eq!(blood_thread_enter(), 0);\n        let blood = build_x();\n        blood_thread_leave();\n        // the blood run minted exactly one token and inserted 10/20/30\n        let tokens: Vec<u64> = MAPS.with(|maps| maps.borrow().keys().copied().collect());\n        assert_eq!(tokens.len(), 1, "exactly one map minted");\n        let rust = MAPS.with(|maps| oracle(&maps.borrow()[&tokens[0]]));\n        assert_eq!(blood, rust, "blood={} rust={}", blood, rust);\n        println!("mutation-forwarding blood={} rust={}", blood, rust);\n    }\n    println!("MUT-FWD-ABI-OK");\n}\n'

HOST_TWO = '\nuse std::cell::RefCell;\nuse std::collections::HashMap;\n\nthread_local! {\n    static MAPS: RefCell<HashMap<u64, HashMap<u64, u64>>> = RefCell::new(HashMap::new());\n    static NEXT_TOKEN: RefCell<u64> = RefCell::new(1000);\n}\n\nfn with_map<R>(token: u64, f: impl FnOnce(&HashMap<u64, u64>) -> R) -> R {\n    MAPS.with(|maps| f(&maps.borrow()[&token]))\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_new(tag: u64) -> u64 {\n    let _ = tag;\n    NEXT_TOKEN.with(|n| {\n        let mut n = n.borrow_mut();\n        *n += 1;\n        let token = *n;\n        MAPS.with(|maps| { maps.borrow_mut().insert(token, HashMap::new()); });\n        token\n    })\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_insert(token: u64, key: u64, value: u64) -> u64 {\n    MAPS.with(|maps| {\n        maps.borrow_mut().get_mut(&token).unwrap().insert(key, value);\n    });\n    0\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_len(token: u64) -> u64 {\n    with_map(token, |m| m.len() as u64)\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_key_at(token: u64, at: u64) -> u64 {\n    with_map(token, |m| m.keys().copied().nth(at as usize).unwrap())\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_value_at(token: u64, at: u64) -> u64 {\n    with_map(token, |m| m.values().copied().nth(at as usize).unwrap())\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_has(token: u64, key: u64) -> u64 {\n    with_map(token, |m| if m.contains_key(&key) { 1 } else { 0 })\n}\n\n#[unsafe(no_mangle)]\nextern "C" fn map_value_for(token: u64, key: u64) -> u64 {\n    with_map(token, |m| m[&key])\n}\n\n#[link(name = "owner", kind = "static")]\nunsafe extern "C" {\n    fn blood_thread_enter() -> i32;\n    fn blood_thread_leave();\n    fn outer_x() -> u64;\n}\n\nfn oracle(map: &HashMap<u64, u64>) -> u64 {\n    let mut total = 0u64;\n    for key in map.keys() {\n        total += key;\n    }\n    total\n}\n\nfn main() {\n    unsafe {\n        assert_eq!(blood_thread_enter(), 0);\n        let blood = outer_x();\n        blood_thread_leave();\n        // the blood run minted exactly one token and inserted 10/20/30\n        let tokens: Vec<u64> = MAPS.with(|maps| maps.borrow().keys().copied().collect());\n        assert_eq!(tokens.len(), 1, "exactly one map minted");\n        let rust = MAPS.with(|maps| oracle(&maps.borrow()[&tokens[0]])) + 1;\n        assert_eq!(blood, rust, "blood={} rust={}", blood, rust);\n        println!("two-level mutation-forwarding blood={} rust={}", blood, rust);\n    }\n    println!("MUT2-ABI-OK");\n}\n'

PROBE_TWO = 'use std::collections::HashMap;\n\npub fn scan_borrowed(map: &HashMap<u64, u64>) -> u64 {\n    let mut total = 0u64;\n    for key in map.keys() {\n        total += key;\n    }\n    total\n}\n\npub fn build_and_forward() -> u64 {\n    let mut map: HashMap<u64, u64> = HashMap::new();\n    map.insert(10, 100);\n    map.insert(20, 200);\n    scan_borrowed(&map)\n}\n\npub fn outermost() -> u64 {\n    build_and_forward() + 1\n}\n\npub fn mixed_bad() -> u64 {\n    let mut map: HashMap<u64, u64> = HashMap::new();\n    map.insert(10, 100);\n    let len = map.len() as u64;\n    let mut total = 0u64;\n    for key in map.keys() {\n        total += key;\n    }\n    total + len + map.iter().count() as u64\n}\n'

FFI_ONE = 'Package {\n    name: "baport"\n    version: "0.1.0"\n    toolchain: "0.0.23"\n    ffi: Ffi { symbols: ["build_x", "map_len", "map_key_at", "map_value_at", "map_has", "map_value_for", "map_new", "map_insert"] }\n}\n'

FFI_TWO = FFI_ONE.replace("build_x", "outer_x")

BRIDGE_ONE = """
namespace baport
@export("build_x")
pub fn build_x() -> u64 needs { BaHashHost } {
    build_and_scan()
}
"""

BRIDGE_TWO = """
namespace baport
@export("outer_x")
pub fn outer_x() -> u64 needs { BaHashHost } {
    outermost()
}
"""


def translate(root, source, out):
    proc = subprocess.run(
        ["python3", str(root / "skills/blood-anything/scripts/ba.py"), "translate", str(source), str(out), "--rustc"],
        capture_output=True, text=True,
    )
    if not (out / "translation.json").exists():
        raise AssertionError(proc.stderr[-500:])
    return json.loads((out / "translation.json").read_text())


class MutationForwarding(unittest.TestCase):
    def setUp(self):
        self.root = pathlib.Path(__file__).resolve().parent.parent
        self.tmp = pathlib.Path(tempfile.mkdtemp(prefix="mutfwd"))
        self.addCleanup(shutil.rmtree, self.tmp, True)

    def run_case(self, probe_src, host_src, ffi, bridge, marker, names):
        probe = self.tmp / "probe.rs"
        probe.write_text(probe_src)
        out = self.tmp / ("port" + marker)
        report = translate(self.root, probe, out)
        todos = {f["name"]: f.get("todo") for f in report["functions"]}
        for name in names:
            self.assertIsNone(todos.get(name), f"{name}: {todos.get(name)}")
        (out / "package.blood").write_text(ffi)
        (out / "bridge.blood").write_text(bridge)
        build = subprocess.run(
            ["blood", "build", "baport", "--db", str(self.tmp / ("ffi" + marker + ".db")), "--release",
             "--emit", "staticlib", "-o", str(self.tmp / "libowner.a")],
            cwd=out, capture_output=True, text=True,
        )
        self.assertEqual(build.returncode, 0, build.stderr[-500:])
        host = self.tmp / ("host" + marker + ".rs")
        host.write_text(host_src)
        compile_host = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "rustc", "--edition=2024",
             str(host), "-L", str(self.tmp), "-o", str(self.tmp / "host")],
            capture_output=True, text=True,
        )
        self.assertEqual(compile_host.returncode, 0, compile_host.stderr[-500:])
        run = subprocess.run([str(self.tmp / "host")], capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr[-300:])
        self.assertIn(marker, run.stdout)

    def test_insert_then_scan_bit_exact(self):
        self.run_case(PROBE, HOST_ONE, FFI_ONE, BRIDGE_ONE, "MUT-FWD-ABI-OK", ["build_and_scan"])

    def test_two_level_composition(self):
        self.run_case(PROBE_TWO, HOST_TWO, FFI_TWO, BRIDGE_TWO, "MUT2-ABI-OK",
                      ["scan_borrowed", "build_and_forward", "outermost"])


if __name__ == "__main__":
    unittest.main()
